# Whole-system mode on macOS: the `cirquora-netd` macOS backend

Status: **implemented, compiled, tested on fixtures and a fake; NEVER run against a real pf, utun, routing table or resolver
configuration.** macOS is therefore "builds, dry-run, reviewed" (threat model section 8). It must not be called
supported until the acceptance checklist in section 9 has been run on a dedicated machine (a macOS VM).

Code: `crates/cirquora-netd/src/macos.rs` and `src/macos/{parse,pfrules,cmds,state,tun}.rs` (tests: `tests.rs`, `testkit.rs`,
`fixtures/`), templates in `crates/cirquora-netd/macos/`. Contract: `crates/cirquora-netd/BACKENDS.md` (unchanged).
[design-notes.md](design-notes.md#whole-system-mode),
[threat model](system-mode-threat-model.md) (V1-V27). Installation of the helper: [system-mode-install.md](system-mode-install.md).

## 1. What was verified and what was not

Vocabulary as in BACKENDS.md: **RUN** = executed here; **REASONED** = derived from man pages / documentation, review only.

| Claim | Status |
|---|---|
| Whole backend compiles; `cargo test -p cirquora-netd` (54 macOS tests, golden dry-run for every operation) | RUN |
| `clippy -D warnings` clean for the macOS files, `rustfmt` clean | RUN |
| The generated anchors (blocking and armed) and the main ruleset with our anchor line are **accepted by the real macOS 15.7 `pfctl -n -f`** (parse only, no root, nothing loaded; a deliberately broken file is rejected: negative control) | RUN |
| Parsers of `netstat -rn`, `scutil --dns`, `networksetup -listallnetworkservices`, `route -n get default`, `ifconfig` match output captured from macOS 15.7 (private values replaced by documentation addresses) | RUN (formats), fixtures with a tunnel present are CONSTRUCTED from the same format |
| Parsers of `pfctl -si`, `pfctl -sr`, `pfctl -a com.cirquora -sr -vv`, `pfctl -E` token line | REASONED (man pages; `pfctl` needs root and was not run) |
| Operation sequences (arm -> prepare -> verify -> unblock -> block -> teardown -> disarm), idempotence, crash convergence, exact DNS/route/pf restore, tamper detection in `verify` | RUN against a **stateful fake** of the tools (`testkit.rs`). The fake mirrors the fixtures and the man pages; it proves our logic, not the tools |
| `cirquora-restore --dry-run --platform macos` prints the plan | RUN |
| launchd re-arm plist is well-formed | RUN (`plutil -lint`) |
| `utun_sys.rs` (the only `unsafe`) compiles | RUN (scratch crate, `cargo check`); **never executed** |
| pf semantics: our `quick`/stateless egress rules are evaluated first and drop as intended; `user` matching; anchor referenced from the reloaded main ruleset takes effect; `-F rules` on the anchor; counters | UNVERIFIED |
| `pfctl -E`/`-X` token handling, `pfctl -f -` from stdin incl. the `load anchor` line, state flush behaviour | UNVERIFIED |
| utun creation, `ifconfig utunN inet A B netmask M mtu X up`, `route add -net 0.0.0.0/1 <peer>`, `networksetup -setdnsservers`, `scutil --dns` after the change | UNVERIFIED |
| Boot persistence (launchd order versus the system's own pf job), sleep/wake, Wi-Fi/Ethernet change, captive portal, Internet Sharing, VMs/Docker, Time Machine and other system traffic under the block | UNVERIFIED |
| Whether `user <_cirquora>` is sufficient for the relay exemption (open question) | UNVERIFIED; the relay allowlist is generated in addition |

## 2. Design in one page

```
Engine (cirquora-netd, root, launchd)                kernel
  arm_protection  -> pfctl -E (token), anchor com.cirquora loaded atomically, main ruleset + `anchor "com.cirquora"`
  prepare         -> utun (fd held by the helper), ifconfig, exception routes, 0/1 + 128/1 into utun, DNS per service
  verify          -> pfctl -si / -sr / -a com.cirquora -sr -vv, ifconfig, netstat -rn, scutil --dns   (MEASURED)
  unblock / block -> reload the anchor with / without the tunnel permit (stateless rules: effective on the next packet)
  teardown        -> DNS back, routes back, utun down + fd closed   (kill switch untouched)
  disarm          -> main ruleset reloaded from the user's file, anchor flushed, enable token released
  restore         -> all of the above, stateless, errors collected, never stops early
```

Fixed names (stateless `restore`): pf anchor `com.cirquora`; labels `cirquora:*`; interface `utun<N>` named by the plan and
recorded in the marker `<state_dir>/tun.name`; state files below. Default state dir `/Library/Application Support/Cirquora` (since C1: persistent across reboot, shared with `netd.json` and the socket; root-owned, files 0600; a
group/world-writable directory is tightened to 0700 or refused; the old `/var/db/cirquora-netd` is no longer used).

### State files (`<state_dir>`)

| File | Content | Used for |
|---|---|---|
| `macos-plan.json` | the `ProtectionPlan` the anchor was rendered from (no secrets: relay addresses, ranges) | `block`/`unblock`/`update_relay_allowlist` re-render; `verify` compares the measured rules with it |
| `pf.json` | pf enable token, path of the main ruleset source, whether pf was enabled before | release the enable reference; reload the user's main ruleset |
| `net.json` | tun name/addresses/MTU, original gateways, **every route added**, **original DNS of every service** | exact `teardown`/`restore`. Written **before** the first change (write-ahead) |
| `tun.name` | tun name marker | `restore` finds leftovers on the interface even when `net.json` is lost |

The engine's own `protection.json` (plan for boot re-arm) is separate and is not touched.

## 3. The pf kill switch

### 3.1 The anchor `com.cirquora` (generated by `pfrules::render_anchor`; examples in `macos/pf/*.example`, checked against the generator by a test)

All rules are **egress only** (`out`), **`quick`** and **`no state`**:

* `quick`: the first matching rule decides, so the order below is the policy.
* `no state`: nothing is cached. Removing a permit (`block`) takes effect on the next packet; no state flush is needed for our own rules, and
  re-arming never cuts established Tor connections for want of a SYN. (Stateful rules would let existing flows survive a `block`.)
* Inbound is not filtered by this anchor: it is an exfiltration/leak switch, not a host firewall. Replies to the user's own earlier states are unaffected.

Order (top to bottom):

1. `pass on lo0` (loopback)
2. link necessities: DHCPv4 client (68 -> **255.255.255.255:67** only), DHCPv6 client (fe80::/10 546 -> **ff02::1:2** 547 only), NDP (`icmp6-type routersol, routeradv, neighbrsol, neighbradv` to link-local/`ff02::/16`). ARP is not seen by pf. (DHCP: before, `from any port 68 to any port 67` let any process that could bind port 68 send UDP to any host; unicast renewals are no longer permitted, clients rebind by broadcast.)
3. `pass proto tcp ... to <relay> port <p>` for every relay (sorted, de-duplicated, one rule per entry; label `cirquora:relay`). IPv6 relays are permitted even under policy `Block` (they are the engine's own egress). (relays-only egress: the relay rules now come BEFORE the engine rule, as the threat model always claimed.)
4. `pass proto tcp ... user <uid>` / `group <gid>` (the engine process; `uid 0` and `gid 0` are rejected). With `engine_egress = relays_only` in `netd.json` this blanket rule is NOT emitted and each relay rule carries `user <uid>` instead: the engine reaches only the allow-list (invariant I2 enforced by the firewall).
5. `block inet6 all` when the policy is `Block`
6. only when `permit_tunnel`: `pass on <utunN> proto tcp`, `pass on <utunN> proto udp ... port 53` (DNS answered by Cirquora)
7. `block proto {tcp udp} ... port {53, 853}` (DNS and DoT/DoQ to anything but the tunnel; placed BEFORE the LAN permits, so a router resolver on the LAN is not reachable either)
8. LAN permits (all protocols) for `lan_ranges` when `lan_exempt`; IPv6 ranges only under policy `Route`
9. `block proto udp all` (counter `blocked_udp_packets`)
10. `block all` with the label `cirquora:deny:v1:<hash of rules 1-9>`

Every rule has a fixed label. `verify` identifies facts by label and compares the measured label sequence with the sequence rendered from the stored plan:
an unknown permit, a missing deny, a reordered or extra rule, a relay or LAN permit outside the plan, an engine identity different from the plan are leak findings.
Posture: `Armed` iff the `cirquora:tun` rule is present, `Blocking` if our rules exist without it, `Disarmed` if none.

### 3.2 Referencing the anchor from the main ruleset without breaking the user's rules

pf evaluates an anchor only if the main ruleset references it. Procedure of `arm_protection`:

1. Read the user's main ruleset **source** (`/etc/pf.conf`; stock text if absent). Insert exactly one line `anchor "com.cirquora"` before the first filter rule
   (`anchor`/`pass`/`block`/`match`/`antispoof`; options, scrub and nat/rdr stay before it; on stock macOS it lands right before `anchor "com.apple/*"`). Idempotent.
2. **Refuse to arm (nothing changed)** if the *running* main ruleset (`pfctl -sr`) references an anchor that the text to be loaded does not
   (system services such as Internet Sharing insert anchors at run time; `pfctl -f` would drop them). The error names the anchors.
3. Parse-only checks: `pfctl -a com.cirquora -n -f -` and `pfctl -n -f -`.
4. Enable: `pfctl -E` (increments the reference count and prints a token, stored in `pf.json`). pf is released by `pfctl -X <token>`; if the user or another tool also holds a reference pf stays enabled. If no token can be read the arm still proceeds (fail closed) and a note says pf will stay enabled after disarm.
5. `pfctl -a com.cirquora -f -` (atomic anchor replacement), then `pfctl -f -` with the composed main ruleset (only if the reference is missing).
6. On a fresh install `pfctl -F states`: states created before our rules by the user's own pf rules would otherwise bypass them.

Disarm/restore: reload the user's source file **without our line** (`pfctl -f -`), `pfctl -a com.cirquora -F rules`, `pfctl -X <token>`. The result is
the ruleset the OS itself would load at boot. If the user's ruleset had come from some other file, set the source path in `pf.json` (`pf_conf`) or
use `MacosBackend::with_pf_conf`; the snapshot `pfctl -sr` taken before arming is recommended in the checklist.
Known limit: a lost token (state deleted) cannot be released; pf stays enabled with the user's rules until `pfctl -d` or reboot. That is harmless
(the default ruleset passes everything) and is reported by `restore`'s notes.

### 3.3 Idempotence and crash convergence

Arm re-measures: if pf is enabled, the main ruleset references the anchor, the deny hash equals the planned one and a token exists, it does nothing
(`changed = false`, no commands besides probes). A crash between the anchor load and the main reload leaves "rules present, not active"; `verify`
reports it as `rules_active = false` with a finding, and the next `arm_protection` converges (tested).

## 4. utun, addresses, routes, DNS (`prepare`/`teardown`)

Order: TUN, addresses, exception routes, default route, DNS (BACKENDS.md). The plan must name a `utun<N>` (the kernel names these devices; `cirquora0` is rejected with `Invalid`; the bare name `utun` is refused too: in pf it is an interface GROUP that would permit every utun device, other VPNs included). The engine checks it (`validate::validate_tun_name_for`); `validate::sample_plan_for(Platform::MacOs)` is the macOS sample (`utun9`).

* **utun creation** needs a `PF_SYSTEM` control socket (`com.apple.net.utun_control`, `ioctl CTLIOCGINFO`, `connect` with `sockaddr_ctl`), i.e. `unsafe`. Since C1 this is
  `src/macos/utun_sys.rs`, a normal module of the library (`#[allow(unsafe_code)]` on that module only, `libc` as a unix dependency), registered by
  `MacosBackend::with_platform_tun_provider()` (called by `backend_for_state`, i.e. by the helper and `cirquora-restore`). **Compile-verified on macOS only; never run** (running it creates an interface).
  Without a provider (tests, foreign hosts) `prepare` adopts an existing device and otherwise returns `Unsupported` (never a silent success). The helper keeps its descriptor
  (the device lives while any copy is open) and `open_tun` hands a DUPLICATE to the daemon over `SCM_RIGHTS` (`tun_handoff`, `framing: utun`; the daemon wraps it in
  `cirquora-tunstack`'s `FdTun` with `FdFraming::Utun`). The interface disappears when the last copy closes, so the daemon must close its copy before/at `teardown`.
* **Addresses:** the utun is point-to-point: `ifconfig utunN inet <local> <peer> netmask <mask> mtu <mtu> up`; the peer is the DNS server address when it is inside the TUN subnet,
  else the next free address (the userspace stack answers for it). IPv6: `ifconfig utunN inet6 <addr> prefixlen <p> alias`.
* **Routes:** the original gateway is read once (`route -n get default`) and kept in `net.json`. Exception routes via that gateway: one host route per relay (IPv6 relays only under
  policy `Route`), and the RFC 1918 part of `lan_ranges` (connected subnets, link-local and multicast already have more specific on-link routes). Then the default route as two halves,
  `0.0.0.0/1` and `128.0.0.0/1` via the peer (`::/1`, `8000::/1` via the interface for IPv6 `Route`), so the original default route stays and is never touched.
  Each route is recorded in `net.json` before it is added; presence is judged from `netstat -rn -f inet`, so a half-applied `prepare` converges. If the original gateway cannot be determined (no default route, or it already points at the tunnel) `prepare` fails **before** any route is added.
  Cost: one `route` process per relay (the contract allows up to 2048); there is no batch mode in `route(8)`.
* **DNS:** every *enabled* network service (`networksetup -listallnetworkservices`) has its servers saved (`networksetup -getdnsservers`) into `net.json` **before the first change**, then
  `networksetup -setdnsservers <service> <dns_server>`; caches flushed (`dscacheutil -flushcache`, `killall -HUP mDNSResponder`). `teardown`/`restore` set the saved servers back, or `Empty`
  for "automatic". A second `prepare` never overwrites the saved originals. Disabled services are left alone; a service enabled later is covered by the pf DNS block, not by the resolver override.
* **IPv6 `Block`:** nothing is changed on the interfaces (the contract allows "drop"); pf drops all IPv6 (rule `cirquora:v6`). The IPv6 default route that every IPv6 network has is therefore **not** reported as a leak while that rule is verified present.
* `teardown`: DNS, then routes (newest first), then leftover static routes found on our interface, then `ifconfig ... delete`/`down`, then the descriptor is dropped (the kernel destroys the device and its routes), then the records are removed.
  If any step failed the records are kept for a retry.

## 5. `verify` and `status` (measured)

Read-only commands: `pfctl -si`, `pfctl -sr`, `pfctl -a com.cirquora -sr -vv`; with `net.json` present also `ifconfig <tun>`, `netstat -rn -f inet`, `scutil --dns`.

* `rules_active` = pf `Enabled` **and** the main ruleset references the anchor **and** rules exist.
* `tun_up`: UP and RUNNING and the planned addresses present. `routes_ok`: every recorded route is in the table (halves via the tun, exceptions via the original gateway).
  `dns_ok`: the first (system) section of `scutil --dns` has at least one nameserver and **all** are `dns_server`. The "scoped queries" section keeps the DHCP resolver by design (pf blocks port 53 to it) and is not judged.
* `blocked_udp_packets`: `Packets:` of the `cirquora:udp` rule.
* Leaks: unknown permit rules, relay/LAN/identity/tun permits that contradict the plan, label sequence mismatch, missing or non-last default deny, pf disabled or anchor unreferenced, a resolver that is not ours, static gateway routes to public destinations that are not ours (`RouteBypass`).
* Dry-run: the probes are recorded, the report is `unmeasured()`.

## 6. Persistence, sleep/wake, network change (REASONED)

* **Reboot.** pf rules are not persistent. The engine persists the plan (`protection.json`) and the helper's start-up re-arm (`--reapply-only`, launchd `RunAtLoad`) loads the anchor in posture `Blocking`.
  Risk: the system's own pf job loads `/etc/pf.conf` and may run after us, replacing the main ruleset and dropping our reference while the anchor stays loaded. `macos/launchd/dev.cirquora.netd.rearm.plist` (optional) re-runs the idempotent
  re-arm on `/etc/pf.conf` changes; `verify` shows `rules_active = false` in that state. Since C1 the helper has that watchdog: with `reconcile_secs` set (the installer writes 10) it calls `status`/`verify` periodically and re-arms **only** when the kill switch is gone (`reconcile`, never a periodic `--reapply-only`, which would put an active session back into `Blocking`); a pf reload that drops only the anchor REFERENCE is covered by `verify` on the deep ticks (every 6th) and by the explicit `reconcile` request. Reasoned for pf, run only against the mock.
  The launchd daemon starts before any user logs in; packets of the first seconds of a boot can precede it (threat model V14).
* **Sleep/wake.** pf state and rules are kernel state and normally survive sleep; the OS may reset pf during some updates. On wake the orchestrator must call `verify` before reporting `Connected`; `rules_active=false` means re-arm.
  Routes via a utun survive as long as the helper holds the descriptor. Wi-Fi renewals change the DHCP resolver and may re-evaluate the resolver order: `dns_ok` catches a regression.
* **Network change (Wi-Fi <-> Ethernet, new gateway).** The relay exception routes point at the *old* gateway until refreshed. Since C1 there is an operation for it: `reconcile` (wire `reconcile`, `NetdClient::reconcile`, plus the helper's periodic loop) re-measures and, when routes/DNS drifted, re-runs the idempotent `prepare` with the last plan, which re-reads the current default gateway. There is no SCDynamicStore/route-socket hook in the helper (needs framework FFI): the daemon should call `reconcile` after wake and on its own network-change notification; otherwise the 60 s deep tick catches it. Until repaired Tor's own traffic would go into the tunnel and fail closed (no leak, but no connectivity). The pf rules are not interface specific, so they hold.
* **Another tool disabling pf (`pfctl -d`) or flushing the anchor**: detected by `verify`, not prevented.

## 7. Installing the privileged helper (not implemented here)

Packaging owns this ([system-mode-install.md](system-mode-install.md), `deploy/netd/`). What the backend needs from it:

* **Runtime dir:** `/var/run` is rebuilt at every boot. Since C1 the helper creates its socket directory itself (`transport::unix::ensure_runtime_dir`, mode 0755, owned by the helper) and the installer keeps socket and state in `/Library/Application Support/Cirquora`.
* **Production:** the signed app registers a **launchd daemon** with `SMAppService.daemon(plistName:)` (macOS 13+); the plist (`Label` = `dev.cirquora.netd`, `RunAtLoad`, `KeepAlive`, runs as root) is in the app bundle at `Contents/Library/LaunchDaemons/`, the helper at `Contents/MacOS/`.
  The user approves it once in System Settings > Login Items. This **requires an Apple Developer ID Application certificate**, the hardened runtime, notarization, and the helper signed with the same Team ID. Signing is not implemented here.
  `SMJobBless` is deprecated and not used. The helper should verify its peer by code-signing requirement (XPC), not only by uid.
* **Account `_cirquora`** (the engine's identity for `user`/`uid` in the pf rule) must exist before arming; the plan carries its numeric uid.
* **Developer install:** `scripts/system/install-macos.sh` (`dev.cirquora.netd` plist in `/Library/LaunchDaemons`, helper in `/Library/PrivilegedHelperTools`).
* **The helper binary must register a `TunProvider`** (section 4), otherwise `prepare` cannot create the device.

## 8. Contract notes and limits

Contract gaps and their status:

1. **fd transfer** -> DONE: `Request::TunHandoff` / `NetdClient::tun_handoff()` (descriptor as `SCM_RIGHTS` on a dedicated connection; `TunHandoff::into_fd()` gives `(OwnedFd, TunFraming::Utun)`). The SCM_RIGHTS mechanism is RUN on the host (macOS unix socket + socketpair, `tests/hardening.rs`) and in the Linux lab with a real TUN (LT-L-FDHAND); the macOS utun device itself was never created.
2. **Interface name** -> DONE: engine-level `validate_tun_name_for`, `sample_plan_for(Platform::MacOs)`, bare `utun` refused (see section 4).
3. **`unsafe` for utun** -> DONE: `macos::utun_sys` inside the library (compile-verified only).
4. **Watchdog / gateway change** -> DONE as a portable `reconcile` operation + periodic loop (section 6); OS event hooks (SCDynamicStore) not implemented. RUN only against the mock backend and the Linux lab (LT-L-RECONCILE); never against pf.
5. `identity.app_path`/`pid_file` are ignored on macOS (pf matches `user`/`group` only); a plan needs `uid`/`gid` or a non-empty relay allowlist, otherwise `Invalid`. Unchanged. The helper's `netd.json` can now PIN the engine uid (`engine_uids`): plans naming another uid are rejected.
6. `/var/run` wiped at boot -> DONE: the helper creates its runtime directory; state dir moved to `/Library/Application Support/Cirquora`.
7. `--reapply-only` fails closed (emergency pf anchor: loopback + DHCP/ND only; exit 3/4/5). The default `emergency_block` arms a no-exemption synthetic plan through the normal backend path: dry-run tested (`tests/emergency.rs`), pf rules never loaded.

Limits (honest):

* The `user` exemption is broad **unless `engine_egress = relays_only`**: by default **any** process of the engine account may connect anywhere (known risk). The relay permit applies to **every** user on macOS (a non-engine process can talk to a relay address; threat model V27 holds on Linux only).
* **Hardening status, macOS (compile / unit / fixture verified ONLY, never run, no pf was loaded):** the DNS block order (before every LAN permit, TUN permit and TUN DNS first) was already right and is now covered by `tests/policy_checks.rs::macos_and_windows_relays_only_and_dhcp_bound`; DHCP bounds, the relay-before-engine order and `engine_egress = relays_only` are generated and golden-tested (`macos/pf/*.example` regenerated); engine pin invariants (`NetdConfig::validate`: non-empty pin, `allowed_uids` disjoint from `engine_uids`, no controller in an engine group) and the server-side refusal of a controller naming its own uid apply identically; the protection-off token gate is protocol-level (same code, tested on a mock peer and in the Linux lab); restore state-dir check restore hardening applies to the shared `cirquora-restore` (the macOS backend has no unrecorded-interface discovery to remove). `lan_scope = on_link` returns `Unsupported` on macOS (no connected-route measurement written; it refuses instead of silently widening). The polkit/sudo path for `cirquora-netd confirm` on macOS is the installer's job (an `osascript ... with administrator privileges` prompt around the same command): not written, not run.
* pf `user`/`group` matching works for locally originated TCP/UDP sockets only.
* DNS blocking includes the LAN router; apps that insist on it fail by design. mDNS (port 5353), DHCP and NDP work.
* Stateless egress rules assume the user's own ruleset does not block inbound replies to flows of ours (stock macOS does not).
* Docker/VM NAT, bridged VMs, Internet Sharing (refused at arm), Thunderbolt/USB gadgets, `bridge100` subnets: not governed; bridged VMs are unsupported while protected (V21).
* System traffic (OCSP, `apsd`, captive portal probes, NTP, Time Machine) is subject to the block and may fail (V18, V19).
* Per-relay routes make `prepare` slow with large allowlists; `update_relay_allowlist` adds and removes only the difference.

## 9. Acceptance checklist for a real machine (in a macOS VM)

Do **not** run this on the work Mac. Use a VM (UTM or Tart on Apple silicon, or a spare Mac), take a snapshot first, keep a console that does not depend on the network, and arm a dead-man switch.

```text
# 0. Safety
sudo sh -c 'sleep 900; /usr/local/bin/cirquora-restore --yes' &        # restores the network after 15 minutes whatever happens
/usr/local/bin/cirquora-restore --dry-run --platform macos             # read the plan once

# 1. Baseline (save these files; they are the reference for "exactly restored")
sudo pfctl -si            > base-pf-si.txt
sudo pfctl -sr            > base-pf-sr.txt
sudo pfctl -sn            > base-pf-sn.txt
sudo pfctl -s References  > base-pf-refs.txt
netstat -rn               > base-routes.txt
scutil --dns              > base-dns.txt
for s in $(networksetup -listallnetworkservices | tail -n +2 | tr -d '*'); do echo "$s: $(networksetup -getdnsservers "$s")"; done > base-svc-dns.txt
ifconfig -a               > base-if.txt

# 2. Arm only (helper started by the launchd job; drive arm_protection with the orchestrator/CLI of your build)
sudo pfctl -si                                  # expect: Status: Enabled
sudo pfctl -sr | grep cirquora                  # expect: anchor "com.cirquora" ... (before the com.apple anchor)
sudo pfctl -a com.cirquora -sr -vv              # expect labels in the order of section 3.1, deny rule last
curl -m 8 https://example.com                   # expect: fails (blocked)
ping -c 2 <LAN gateway>                         # expect: works when lan_exempt
dig +time=2 +tries=1 @8.8.8.8 example.com       # expect: fails; dig @<LAN router> also fails (DNS block precedes LAN)
nc -u -w1 -z 192.0.2.1 9999                     # then:
sudo pfctl -a com.cirquora -sr -vv | grep -A2 'cirquora:udp'   # expect: Packets increased
curl -m 5 -6 https://example.com                # expect: fails

# 3. Connect (prepare + unblock), then
ifconfig utun9 ; netstat -rn -f inet | head -30 ; scutil --dns | head -20 ; networksetup -getdnsservers Wi-Fi
#    expect: utun9 UP with the planned addresses; 0/1 and 128.0/1 via utun9; one host route per relay via the old gateway; resolver = the dns_server
#    expect: the helper's own `verify` report: measured, no leaks. Compare each fact with the tool output above.
sudo tcpdump -ni <physical interface> 'not host <each relay> and not arp'   # from the VM host / a mirror port: expect no other traffic while Tor is down or up

# 4. Failure modes (each time: verify, then packet capture)
sudo pkill -9 cirquora-netd         # rules must stay (kernel state); the utun disappears with the process; traffic must stay blocked
sudo launchctl kickstart -k system/dev.cirquora.netd
sudo pfctl -d                       # tamper: `verify` must report rules_active=false; re-arm must restore
sudo pfctl -a com.cirquora -F rules # tamper: `verify` must report the missing rules
# stop Tor (engine) while connected                       -> posture Blocking, no direct packet
# sleep/wake (VM suspend/resume or lid close), then verify
# switch Wi-Fi <-> Ethernet or change the VM's network     -> see section 6 (exception routes)
# reboot with protection on                                -> capture the first seconds: is anything direct before the daemon armed?
#                                                             also: is `anchor "com.cirquora"` still referenced after the system's pf job ran?
sudo -u _cirquora curl -m 8 https://example.com   # DOCUMENTS the width of the user exemption (expected to succeed; see section 8)

# 5. Restore
sudo /usr/local/bin/cirquora-restore --yes     # then run section 1 again and diff against the baselines: pf, routes, DNS per service, interfaces must be identical
sudo pfctl -sr ; sudo pfctl -a com.cirquora -sr ; sudo pfctl -s References
sudo /usr/local/bin/cirquora-restore --yes     # second run: "already clean", no error
```

Record, and feed back into `src/macos/fixtures/` and the parsers: the real `pfctl -si`, `-sr`, `-sr -vv` (rule print format: `port = N`, `user = N`, `label`, the `[ Evaluations ... ]` line),
`pfctl -E` (where the token is printed), `pfctl -s References`, `scutil --dns` and `netstat -rn` with the tunnel up. Anything that differs from section 1's REASONED rows is a bug in the parser or the rules.
Open questions to settle there: does the `quick` anchor placed before `anchor "com.apple/*"` take precedence as intended; do `no state` and `user` combine as assumed; is `pfctl -f -` from stdin accepted with the `load anchor` line;
does `Packets:` count dropped UDP; does the engine's relay traffic keep working across `block`/`unblock`.
