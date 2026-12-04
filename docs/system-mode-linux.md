# Whole-system mode on Linux: backend design and leak-lab report

Status: implemented and run in containers, 2026-12-04; hardening items added and re-run the same day, see section 7. Contract: [crates/cirquora-netd/BACKENDS.md](../crates/cirquora-netd/BACKENDS.md).
Threat model: [system-mode-threat-model.md](system-mode-threat-model.md).

Vocabulary used throughout (BACKENDS.md): **verified by running** = executed in the Docker leak lab below with a packet capture on
the far side as the oracle; **verified by reasoning** = argued from the design or from documentation, not executed.

## 1. What the backend does

`crates/cirquora-netd/src/linux.rs` (+ `src/linux/{ruleset,netcfg,measure}.rs`) implements `NetBackend` without touching the trait,
`proto.rs` or `engine.rs`. No shell and no `unsafe`: every effect is an argument-array command through `OpCtx` (`nft -f -` receives
its script on stdin; `ip`, `resolvectl`, `cp`, `tee`, `rm`, `ln`, `install`, `chmod`).

| Operation | Linux implementation |
|---|---|
| `arm_protection` | one `nft -f -` transaction: `add table` + `delete table` + `table inet cirquora { ... }` (atomic replace, never an instant without the deny). Skipped (`changed=false`) only when the kernel read-back equals what the script would create (plan fingerprint, relay set, per-chain rule tags). |
| `update_relay_allowlist` | `flush set` + `add element` on `relays4/relays6` in one transaction |
| `block` / `unblock` | flush / refill the two helper chains `permit_tun_out`, `permit_tun_in` in one transaction (the TUN name comes from the `tun_ifname` set) |
| `prepare` | `ip tuntap add dev N mode tun user 0` (owner uid 0: only root can attach), MTU/up, addresses, policy rules, route table, resolver (sub-step order = BACKENDS.md). Linux `tun_name` must start with `cirquora` |
| `teardown` | resolver back, policy rules (default rule first), route table flush, TUN delete. Never touches nftables |
| `disarm` | `nft delete table inet cirquora` |
| `restore` | finds everything by fixed name, collects errors, tolerates "already gone". Removes only interfaces RECORDED by us (marker in the root-owned state dir, `tun_ifname` set of our own table); never an interface that merely looks like ours |
| `verify` / `status` | measured: `nft -j list table`, `ip -d -j addr/rule/route`, resolver files. Dry-run: unmeasured |

### 1.1 Fixed names (stateless restore)

nft table `inet cirquora`; policy-rule priorities `4700..=4799` (must be below 32766, the priority of the `main` table rule); route table `47471`; interface named in the marker / in the kernel table's `tun_ifname` set (always `cirquora*`);
resolver header line `# Managed by cirquora-netd ...` in `/etc/resolv.conf`; state dir `/var/lib/cirquora-netd` (the `CIRQUORA_NETD_STATE_DIR` override exists in debug builds only since audit 3: a root helper does not take its state directory from the environment) with root-only markers `tun.name`, `dns.mode`, `resolv.conf.orig`, `resolv.link`.

### 1.2 The nftables rule set (hooks output / input / forward, all policy `drop`)

Every rule carries `comment "cirq:<tag>"`; `verify` flags any accept without such a tag as a leak.

```
out : oif lo accept
      meta skuid <engine> ip daddr . tcp dport @relays4 / ip6 ... @relays6 accept     (relay allow-list FIRST)
      meta skuid <engine> accept                       (skgid for gid identity; NOT emitted with engine_egress = relays_only)
      (no identity: relay set accept for everyone)
      DHCPv4 client: ip daddr 255.255.255.255 udp sport 68 udp dport 67  
      (ipv6=route: DHCPv6 ip6 saddr fe80::/10 ip6 daddr ff02::1:2 udp 546 -> 547; ND to link-local)
      oifname != @tun_ifname  tcp/udp dport 53,853 counter drop                        (BEFORE the LAN accept)
      LAN ranges accept (when lan_exempt; with lan_scope = on_link only the connected subnets)
      jump permit_tun_out   (empty = Blocking, `oifname @tun_ifname accept` = Armed)
      udp counter drop (blocked_udp) | (ipv6=block) ip6 counter drop | counter drop
in  : iif lo | ct established,related | DHCPv4 replies | LAN | jump permit_tun_in | drop
fwd : drop   (nothing may be routed through this host: Docker/VM bridges)
```

Design decisions worth knowing:

* **Own egress is process-based** (`skuid`, or `skgid`). The relay allow-list rule of each selector comes BEFORE the
  selector's blanket accept (the order the docs always claimed), and with `engine_egress = relays_only` in `netd.json` the blanket accept
  is not emitted at all: the engine reaches ONLY the plan's relay allow-list (invariant I2 enforced by the kernel; lab LT-L-RELAYSONLY).
  The default stays `any` (the engine may reach any destination, residual V16, section 5) because Arti's bootstrap and directory fetches
  need the daemon's relay-ack flow to have announced every address first. A non-engine process to a relay address is dropped (V27, verified).
* No `established,related` shortcut on output (section 4.1 of the threat model), so a connection opened before arming cannot continue.
  Input has the shortcut (replies to the engine and to the LAN).
* ARP is not seen by an `inet` table and keeps working. IPv6 neighbour discovery is permitted only with `ipv6 = route`.
* LAN ranges that overlap inside one anonymous set are reduced (nft rejects overlaps); IPv6 LAN ranges are dropped with `ipv6 = block`.

### 1.3 Routing: never touch the main table

```
prio 4700   uidrange U-U (or fwmark 0x4352 for gid)   lookup main        engine keeps the physical default route
prio 4701   same selector                             unreachable        engine never falls through into the TUN
prio 471x   to <LAN range>  suppress_prefixlength 0   lookup main        on-link LAN stays on the wire
prio 4790   (everything else)                         lookup 47471       table 47471 = default dev <TUN>  (v6: unreachable default)
```

The machine's own default route is never modified, so deleting the TUN or our rules leaves traffic on routes that the firewall
drops. gid-only identities mark packets in a `route`-type nft chain (`mark_out`) and use the `fwmark` selector.
The TUN is a persistent device **owned by uid 0**: nobody but root attaches with `TUNSETIFF`; the helper attaches and hands the descriptor to the authenticated controller (`tun_handoff`, SCM_RIGHTS). Setting the owner explicitly matters: the kernel's `tun_not_capable()` treats an UNSET owner as "anyone may attach" (the lab caught the first version of this fix, which merely dropped `user <uid>`).

### 1.4 DNS

`/etc/resolv.conf` is replaced with a single `nameserver <dns_server>` (inside the TUN subnet). The original is copied to
`<state>/resolv.conf.orig` first (symlink target in `resolv.link`) and restored by `teardown`/`restore` only if the file is still
ours (a network manager that rewrote it meanwhile is not clobbered). With a systemd-resolved stub and `resolvectl` present the
backend instead sets `resolvectl dns/domain ~./default-route yes/llmnr no/mdns no` on the TUN link (the settings vanish with the link).
Port 53/853 to anything but the TUN is dropped by the firewall regardless.

### 1.5 Boot persistence

The helper persists the secret-free `ProtectionPlan` (`/var/lib/cirquora-netd/protection.json`, written by the engine before arming).
`cirquora-netd --reapply-only` re-arms it in posture `Blocking`. The systemd unit text is in
`tests/system-leak/linux/cirquora-netd-reapply.service` (the packaging step installs it as `/etc/systemd/system/...`):
`Type=oneshot`, `Before=network-pre.target`, `After=nftables.service firewalld.service ufw.service iptables.service` (their `flush ruleset` must not land after our re-arm; the ordering itself is reasoned, not run: containers have no init), `ConditionPathExists=protection.json`, no `ExecStop` (stopping the unit never removes rules). The long-running `cirquora-netd` unit repeats the boot re-arm at its own start before it serves.

## 2. Unit tests (host, any OS)

`cargo test -p cirquora-netd linux::`: golden dry-run output for every operation (`src/linux/golden/*.txt`, regenerate with
`UPDATE_GOLDEN=1`), a fake command runner for measured paths (idempotency, tamper detection, restore discovery, resolver cases),
and parsers pinned on **real outputs captured in the lab** (`src/linux/fixtures/`).

## 3. The leak lab (`tests/system-leak/linux/`)

`./run.sh` (needs Docker; OrbStack/Docker Desktop/Linux). Builds the helper for Linux in a `rust` container from a snapshot of the two
crates, builds one Debian image, and creates containers on `docker network create --internal` networks (nothing reaches the real
internet; the host's routes, firewall and DNS are untouched; containers, networks, volume and image are removed at the end).

```
cirq-lab-sys   machine under test (root, NET_ADMIN, /dev/net/tun): cirquora-netd + engine-uid stand-in for the tun stack
cirq-lab-inet  "the internet": canary services (TCP 80/443/853/8080, UDP 53/123/443/853/3478/5353, v4+v6), fake relay 198.51.100.50:9001,
               tcpdump = ORACLE (filter: frames from the machine's MAC). It is also the machine's default gateway.
cirq-lab-can   LAN canary 192.168.77.10 (+ 100.64.77.10 and 192.0.2.77 on the same L2 segment), own capture
cirq-lab-guest LAN guest using the machine as gateway (forward-chain test)
```

The lab runs with a REAL `netd.json` (`tests/system-leak/linux/netd.json`: `allowed_uids=[4713]`, `engine_uids=[4711]`, audit log):
the controller is the unprivileged account `cirqctl` (uid 4713, owns the socket; the lab client connects with that effective uid, so
`SO_PEERCRED` is what the helper checks), the engine account `cirquora` (4711) is non-root, pinned and distinct from the controller, root
and the probe user `appuser` (4712). Only `cirquora-netd confirm`/`restore`-style steps run as root, as in production.
The helper is driven through its real unix socket with the real JSON protocol (`lib/netdctl.py`), so the whole path
daemon -> engine -> LinuxBackend runs. `lib/tunresp.py` plays the Cirquora tun stack: it asks the helper for the TUN with `tun_handoff`
(as the controller), then drops to the engine uid and answers ICMP echo and DNS, resets TCP. Positive controls (`LT-BASE`, and "control" checks inside each test) prove the oracle sees leaks
when protection is absent.

## 4. Results (verified by running; final run: all 32 result records PASS, the earlier 23 groups on the REAL controller/engine/pin configuration plus 9 hardening groups)

Run: OrbStack Docker 29, Debian 12 containers (the machine under test runs the helper with a real `netd.json`, a non-root controller account and a non-root pinned engine account) (nftables 1.0.6, iproute2 6.1), helper built from the same source (aarch64 Linux).
Every protected-window check also has a positive control (the same probes ARE visible on the wire when nothing is armed).

| Test | Threat-model row | What was run | Result |
|---|---|---|---|
| LT-BASE | oracle validity | unprotected machine: TCP, UDP, DNS, ICMP, IPv6, relay reachable and visible in the capture | pass |
| LT-ORD | V22, I6 | root + appuser + nobody floods (TCP SYN/UDP/ICMP/raw 47,50,132,4/IPv6/DNS, ~1000 pkt/s) while 20 full connect/disconnect cycles ran (arm, prepare, verify, unblock, block, teardown) plus atomic re-arms with changed relay sets/posture; engine uid connecting to the relay every ~100 ms | **zero** non-engine packets from "armed" to "before disarm" (66k packets captured, 736 in the window, all engine->relay); 200/200 engine connects succeeded in every phase; every per-cycle `verify` clean; `prepare` before `arm` refused with `order` |
| LT-ORD-ESTABLISHED | 4.1 step 2 | 6 long-lived TCP flows opened before arming | zero packets of them after arming (also after the TUN is permitted) |
| LT-L-MATRIX x3 (blocking+LAN on, armed+LAN on, armed+LAN off) | V1 V2 V3 V4 V5 V10 V16 V17 V20 V21 V27 | DNS udp/tcp to a canary and 8.8.8.8, `getent`; DoH/DoT ports; IPv6 tcp/udp/ping6; UDP 443/3478/123/5353/53, `nc -u`; ping, raw ICMP, raw proto 47/50/132/4; floods as root/appuser/nobody; relay from root/appuser/engine; LAN canary tcp/udp/multicast; CGNAT and public-looking address on the LAN segment | zero packets on the wire in every protected batch; armed: DNS answered by the stack stand-in through the overridden resolver, TCP/ICMP land in the TUN not on the wire; blocking: nothing connects; LAN exempt on: LAN tcp/udp/mDNS reach only the LAN segment, off: nothing reaches it; CGNAT/public-looking never exempt; non-engine user to a relay address dropped, engine allowed |
| LT-VERIFY x3 | I7 | daemon's `verify` in each state | measured, posture right, rules active, default deny, UDP/IPv6 blocked, tun/routes/dns ok, no leaks; blocked-UDP counter visible and increasing in blocking |
| LT-L-CRASH | V15, I5, I10 | SIGKILL of the helper in steady state (TUN permitted, under flood) and at 18 random points inside operations (prepare, teardown, block, unblock, arm, relay update); then `cirquora-restore` with no daemon, twice | table survived 18/18 and the steady-state kill; zero packets from arming to restore; restore removed table/rules/TUN/resolver override; second restore "already clean" |
| LT-L-RESTORE | V23 | snapshot of ruleset, rule/route tables, links, addresses, resolver before connect == after restore; twice; restore killed after 15 ms then re-run; restore with the state dir deleted | identical snapshot; idempotent; interruption converges; stateless removal works (resolver original is lost without the state dir: reported, fallback below) |
| LT-L-BOOT | V14, V23 | simulated reboot (kernel state wiped, `protection.json` kept), `cirquora-netd --reapply-only`, then `nft flush ruleset` by "another tool" and re-apply | re-arm exits 0 in posture Blocking; zero packets afterwards; the flush by another tool DOES leak until re-applied (T6, root can always remove rules: measured and documented); the unit ordering `Before=network-pre.target` is reasoned only |
| LT-L-BOOTFAIL | V14, V23 | after a simulated reboot the persisted plan is made unusable in five ways (garbage JSON, newer `format`, an OLD copy replayed after the epoch ratchet moved, a broken `/etc/cirquora/netd.json`, an engine uid the install did not pin), then `cirquora-netd --reapply-only` runs under floods from root/appuser/nobody; plus: healthy control, serve mode over corrupt state, fix by arming, `cirquora-restore` | healthy: exit 0, blocking. Every failure: exit 4 (3 for newer/rolled-back), the table is the EMERGENCY default-deny (`cirq:emergency`: loopback + DHCP/ND only, no `skuid`, no relay elements), marker `EMERGENCY-BLOCK.txt`, loopback still works; zero packets on the wire after the failed re-arm (control: the machine leaks before it); `arm` replaces the emergency table atomically and the next boot re-arm exits 0; `cirquora-restore` removes table, marker and state |
| LT-L-FDHAND | contract gap (fd transfer) | real helper, real `/dev/net/tun`: `tun_handoff` before `prepare` (refused `order`), after `prepare`: one descriptor over `SCM_RIGHTS`; the receiver drops to the engine uid; a non-engine process sends UDP to an address routed into the TUN | the packet is READ from the received descriptor (dst 192.0.2.99:9999), a crafted reply WRITTEN to it reaches the application's socket; the helper keeps no copy of the queue (`/proc/<pid>/fd`); a second handoff while the first fd is open fails cleanly (single-queue device), after closing it works |
| LT-L-DOWNGRADE | V25 | `helper.version` above this build, a replayed old `protection.json` after the epoch ratchet moved, `format: 99`; `--check-state`, boot, serve, `--accept-downgrade`, `cirquora-restore` | each refused with exit 3; at boot the machine is left BLOCKED (emergency table); an older binary does not serve (no socket); newer state is never overwritten; `--accept-downgrade` serves again; restore works with such state |
| LT-L-EMERGENCY | server hardening | 60 mutating requests drain both rate-limit buckets; then 10x `block`, `restore`; then 4 held connections + reserve connections | ordinary mutations throttled (control), `block` and `restore` never throttled on a drained connection; the 5th and 6th connection (emergency reserve) may only read, `block`, `restore`; the 7th is refused |
| LT-L-RECONCILE | V13, T6, V12 | helper with `--reconcile-secs 3` (the 1 s fast check runs too); another tool flushes the ruleset AND deletes the TUN under flood; the default policy rule is deleted; the TUN is deleted again | steady state stays `armed` (the loop never demotes a session); the loop re-arms in `blocking` within one period (control: the machine leaks until then) and re-creates the TUN in the same pass; zero packets afterwards; an explicit `reconcile` repairs the removed policy rule (`reprepared`) and a vanished TUN (`tun_recreated`) |
| LT-L-PIN | engine pin | helper started with: no pin, controller uid == engine uid, controller in the pinned engine GROUP, engine uid 0; then with the real config: plans naming the controller's uid, a foreign uid, the controller's group, no identity; prepare with a foreign identity | each bad config exits 1 with the invariant's message and serves nothing; the real config serves (timeout, rc 124); every bad plan is refused and leaves no kill switch behind; the pinned identity from the same controller is accepted (control) |
| LT-L-RESTOREABUSE | restore | root `cirquora-restore` with a user-owned `--state-dir` whose marker names an unrelated interface (`victim0`, a dummy) and whose files point `resolv.conf` at attacker data; `PKEXEC_UID` set; a symlinked state dir; the INSTALLED state dir chowned to the user; an unrecorded `cirquora9` tun next to the recorded `cirquora0` | refused (rc != 0, "not a known state directory" / "pkexec" / "not a plain directory"); `victim0` and `/etc/resolv.conf` untouched every time; with a tampered installed dir restore runs stateless: removes the kill switch and the recorded TUN anyway, reads no marker, reports rc 1; the unrecorded `cirquora9` survives the legit restore; a legit restore (also through pkexec without arguments) succeeds |
| LT-L-DNSLAN | I1/I3 | root and an unprivileged user: UDP/TCP 53 and 853 and `dig` to the LAN canary, armed + LAN exempt (control: the same canary's UDP 5353 and TCP 8080) | zero packets to 53/853 on the LAN capture; the control ports work |
| LT-L-DHCP | DHCP | root and a CAP_NET_BIND_SERVICE user bind source port 68 and send to 8.8.8.8, 198.51.100.7, the default gateway; also broadcast with other ports; control: the DHCP-shaped broadcast 68 -> 255.255.255.255:67 | zero unicast datagrams on the wire, zero broadcasts with other ports; the DHCP broadcast is on the wire; the ruleset contains the bounded rule and no unbound one |
| LT-L-FLUSH | V13, T6 | helper running (fast check 1 s), session armed, flood from root/appuser/nobody; 6 x `nft flush ruleset` at different phases (every 2nd round the TUN is removed first) | all 6 healed in 0.055 s to 0.716 s (heal times 0.436, 0.055, 0.462, 0.333, 0.716, 0.604 s), posture blocking, the same rules as before, 6 audit records with outcome `drift`; with TUN and routing intact: **0** packets reached the wire in the three firewall-only rounds; with the TUN also removed the permit window equalled the heal time (1920 packets in 0.055 s, 11979 in 0.329 s, 19493 in 0.603 s of flood at roughly 30-35k pkt/s); zero packets after each heal |
| LT-L-OFFGATE | off gate | controller `disarm`/`restore` without a token, with a made-up token, controller `issue_off_token`; appuser and engine uid connecting; unprivileged `cirquora-netd confirm`; then root `cirquora-netd confirm` -> token -> controller `restore`; token reuse; fresh token -> `disarm`; root `restore` over the socket; daemonless `cirquora-restore` with the helper dead; audit log | all refusals `unauthorized` and the kill switch stays; the socket refuses appuser and the engine account; `confirm` refuses non-root; a token authorises exactly one off-operation; root needs none; `block` still works for the controller; the audit log shows issuance and refusals and never a token |
| LT-L-TUNOWN | TUN | engine uid, user, controller, nobody run TUNSETIFF on the persistent TUN; root; the controller's `tun_handoff` | all four unprivileged attaches EPERM; `ip -d link` shows owner root; root and the handoff work (first lab run with the "no owner" variant: all four ATTACHED, see section 7) |
| LT-L-RELAYSONLY | I2 | `engine_egress = relays_only`: engine uid to the relay / other hosts / UDP, appuser and root to the relay | engine reaches only the relay (only that flow on the wire), nobody else reaches it, `verify` clean, no blanket engine accept in the table |
| LT-L-ONLINK | LAN scope | a routed 10.99.0.0/16 behind the LAN router; `lan_scope = ranges` then `on_link` | ranges: the routed 10.99.0.7 host is reachable (the on-link LAN scope exposure, control); on_link: it is not, no packet reaches it; the connected LAN, root and unprivileged, still works; CGNAT/public-looking still not; the LAN rule names `192.168.77.0/24` (+ multicast) |
| LT-L-TAMPER | V13 | under flood: delete the default policy rule, delete the TUN, bogus main default gateway, rogue IPv6 default route, flush our route table, delete engine rules | zero packets through all steps (kill switch with TUN removed); `verify` reports tun down / routes not ok while the firewall stays intact |
| LT-L-NETCHG | V12 | upstream address and gateway replaced under flood | zero non-engine packets; engine reaches the relay afterwards |
| LT-L-VERIFYNEG | I7 | delete the udp-drop rule, add a foreign accept | `verify` reports `udp_blocked=false` and a leak; `arm` replaces the tampered table (found and fixed: first version trusted fingerprint+posture); arming twice is a no-op |
| LT-L-IDEMP | BACKENDS rule 2 | every op twice, snapshot equality, prepare after the TUN and a rule were removed behind its back | `changed` false on repeats, identical state, converges |
| LT-L-BRIDGE | V21 | LAN guest uses the machine as gateway, `ip_forward=1`: ping/tcp/udp to the internet | control forwards when unprotected; zero forwarded packets in blocking and armed |
| LT-L-HOTPLUG | V9 | a third NIC attached later with a metric-0 default route | zero packets on it |

Defects the lab found in this implementation (all fixed, regression-tested): policy-rule priorities above `main` (32766) made the whole
tunnel inert while `verify` still said "ok" (now below 32766 and `verify` measures `ip route get` for an ordinary uid, the engine uid
and IPv6); the arm idempotency shortcut trusted a tampered table; a second `teardown` reported `changed`; markers and `resolv.conf` were
created world-writable because the helper runs with umask 0 (now `chmod 0600/0644`); the helper's global rate limit (4 mutating
requests/s, burst 12) makes a client back off (the lab client does).

## 5. Honest limits and what is only reasoned

Verified by running: everything in section 4, in Docker with its own network namespaces. **Not** a claim about real NICs, real Tor,
real desktops.

Reasoned or covered only by golden/unit tests, **not executed live**:

* systemd-resolved mode (`resolvectl ...`), gid-only identity (nft mark chain + `fwmark` rules), `ipv6 = route` (ND/DHCPv6 permits, v6 default into TUN): golden dry-run + fake-OS unit tests only.
* Boot ordering (`Before=network-pre.target`, early boot, initramfs/NIC firmware windows): containers have no boot. `--reapply-only` itself is run.
* Rogue router advertisements: `accept_ra` is **not** changed by the backend (the firewall drops IPv6 anyway with `ipv6 = block`); no RA sender in the lab.
* Sleep/wake (V11), captive portals (V7), other VPNs (V8), telemetry/OS updates (V19), helper update under traffic (V25), fast user switching (V20 beyond uids), avahi/samba/LLMNR daemons (V17 beyond multicast), a full Tor bootstrap/GeoIP cycle (V16), concurrent controllers racing (V22 beyond one client + concurrent re-arms), firewall managers (`firewalld`/`ufw` reload; docker's own iptables-nft rules were not present): not run.
* `capabilities` is unit/golden tested only (the wire protocol has no request for it).
* The Linux TUN is handed over by attaching to the persistent device (`TUNSETIFF`): a single-queue device accepts ONE attached descriptor at a time, so the daemon must close the old one before a re-handoff (LT-L-FDHAND checks the clean `backend` error otherwise). The reconcile loop deliberately does not call `ip link`/netlink events: it polls: the slow loop (`reconcile_secs`: routes/DNS/TUN drift; the lab used 3 s, the installer writes 10) and, since audit 3, the 1 s fast check of the kill switch itself (`reconcile_fast_ms`, default 1000; one `nft list table` per tick).
* Engine egress is process-based and, by default, **not** restricted to the relay list (V16 residual): any destination of the engine uid is permitted and a compromise of that account is a full leak. `engine_egress = "relays_only"` in `netd.json` closes that (lab LT-L-RELAYSONLY) at the price that every address the engine needs must be in the allow-list first (the daemon's relay-ack flow; not exercised with a real Tor here).
* Root can always remove the table (T6). There is no in-kernel tamper protection: `flags owner` was evaluated for the flush case and does NOT work with this design (section 7). A foreign `nft flush ruleset` is healed by the helper's fast check within about one second (measured, section 7), not prevented.
* Without the state dir the saved resolver is lost: `restore` rebuilds `/etc/resolv.conf` from systemd-resolved/NetworkManager runtime files when they exist and otherwise reports an error (it never pretends).
* A systemd-resolved system whose `/etc/resolv.conf` is replaced by the file mode (no `resolvectl`) restores the symlink target from `resolv.link`.

## 6. Notes for integrators

* The systemd unit text lives in `tests/system-leak/linux/cirquora-netd-reapply.service`; the packaging step installs it as
  `/etc/systemd/system/cirquora-netd-reapply.service` and enables it. Stopping it must not remove rules (no `ExecStop`).
* `cirquora-restore` now ALWAYS uses a state dir (an explicit `--state-dir` only if it IS the installed one and never under pkexec/sudo; else `state_dir` of a root-owned `/etc/cirquora/netd.json`, else the default; section 7) for BOTH the backend and the engine's plan store, so the boot unit cannot re-arm a kill switch the user just removed (the Linux backend still removes `<state>/protection.json` itself as belt and braces).
* The helper process runs with a permissive umask; the backend chmods everything it writes (`0600` markers, `0644` resolv.conf).
* `NetdConfig.state_dir` is passed to the backend (`backend_for_state`); `CIRQUORA_NETD_STATE_DIR` only overrides the default in debug builds.
* C1 additions to the helper (all additive on the wire): `tun_handoff` (fd over `SCM_RIGHTS`, dedicated connection, see `src/tunfd.rs`), `reconcile` (+ the `reconcile_secs` loop), fail-closed `--reapply-only` (exit 3/4/5, emergency table, `EMERGENCY-BLOCK.txt`), `--check-state`, `--accept-downgrade`, `protection.json` v2 with epoch ratchet, engine identity pin (`engine_uids`, `engine_gids`), emergency ops (`restore`, `block`) exempt from rate limits plus a 2-slot emergency connection reserve, `op_timeout` (the operation is NOT cancelled; the controller gets `timeout`). Limits NOT lab-tested: `op_timeout` firing (unit-reasoned), a refused-version helper START replaces a good planned table with the emergency one (it cannot trust the plan; documented, by design).
* Lab harness note (C1): `start_netd` now removes the stale socket file a SIGKILLed helper leaves behind; before, "the socket exists" could be true before the NEW helper listened, which made two unrelated tests flaky once the helper's start-up got slightly slower. At C1 time: all 23 result groups passed (the earlier 18 plus LT-L-BOOTFAIL, LT-L-FDHAND, LT-L-DOWNGRADE, LT-L-EMERGENCY, LT-L-RECONCILE); the first full run with these tests passed the 18 old groups too.
* Running the lab: `tests/system-leak/linux/run.sh` (about 30 minutes with a cold build: 32 result records; the capture stop waits 1.3 s because tcpdump's ring retires a block after ~1 s and a younger packet is lost at SIGINT, which the DHCP scope broadcast control exposed), `--only LT-ORD`, `--keep`, `--cleanup`.

## 7. Hardening in the helper and the Linux backend

Proof levels as above:
**RUN** = executed in the Docker lab, **UNIT** = host unit/golden test, **READ** = reasoned.

| Topic | Change | Proof |
|---|---|---|
| Engine identity (helper side) | `NetdConfig::validate()` is an invariant: with `ip_protection` on (default) the helper REFUSES TO START without a pin (`engine_uids`/`engine_gids`; Windows: `engine_app_paths` under a protected directory); `allowed_uids` must be disjoint from `engine_uids`; no controller account may belong to a pinned engine group (checked against `/etc/passwd`+`/etc/group` at start-up); engine uid/gid 0 refused. The plan's identity is checked against the pin on EVERY `arm_protection`, `prepare`, boot re-arm and reconcile; a production engine without a pin refuses identity-bearing plans (`with_require_pin`); the server refuses a plan whose identity is the connecting controller's own uid/gid. | RUN LT-L-PIN, UNIT `config::tests`, `tests/policy_checks.rs`, `tests/off_gate.rs`. The daemon half (FA2) is not part of this lab. |
| Restore as root | `cirquora-restore`: `--state-dir` accepted only if it IS the installed state dir and never under `pkexec`/`sudo` (`PKEXEC_UID`/`SUDO_UID`); the dir must be a plain, root-owned directory not writable by group/other, else restore runs STATELESS (no marker read) and reports it (rc 1) so the emergency exit never depends on an attacker-controlled dir; `netd.json` is read only if root-owned and not group/other-writable; only RECORDED interfaces are deleted (marker, or the `tun_ifname` set of our own table), never a `cirquora*` look-alike; Linux `tun_name` must start with `cirquora`; env state-dir override only in debug builds. The polkit policy file in `deploy/netd` (FA2) should drop argument passing; the binary is safe either way. | RUN LT-L-RESTOREABUSE, UNIT `restore::tests` |
| DNS to LAN | the 53/853 drop (`oifname != @tun_ifname`, tcp+udp) now sits BEFORE the LAN accepts (and the TUN jump). macOS/Windows already had this order; now asserted. | RUN LT-L-DNSLAN (root and unprivileged, udp+tcp+853+dig to a LAN canary: zero packets; the same canary's 5353/8080 reachable), UNIT order test |
| DHCP | v4: `ip daddr 255.255.255.255 udp sport 68 udp dport 67`; v6: `ip6 saddr fe80::/10 ip6 daddr ff02::1:2 udp sport 546 udp dport 547`; same in the emergency table, macOS pf and Windows WFP (remote-address condition). Unicast renewals are no longer permitted (clients rebind by broadcast); the permit is interface-free on purpose (a hot-plugged NIC must still get a lease). | RUN LT-L-DHCP (root and a CAP_NET_BIND_SERVICE user, port 68 to internet / gateway: zero; broadcast control visible), UNIT |
| Firewall flush | **Detection and fast repair, not prevention.** `flags owner` / `owner,persist` were evaluated and rejected (below). The helper runs a fast liveness check every `reconcile_fast_ms` (default 1000): one `nft -j list table`; if the table is gone and a plan is persisted it re-arms (posture Blocking, never Armed), audits the incident as outcome `drift` and counts it. `reapply_persisted` now takes the engine lock before reading the store, so a re-arm cannot resurrect a plan a concurrent `disarm`/`restore` just cleared. The boot unit is ordered `After=nftables/firewalld/ufw/iptables.service`. | RUN LT-L-FLUSH (6 flushes under flood), UNIT `tests/policy_checks.rs` |
| Protection off | Server-side, authenticated: with `require_off_confirmation` (default) a NON-root controller's `disarm`/`restore` is refused (`unauthorized`) unless it carries a fresh one-time token (128 bit, 60 s, single use, constant-time compare, max 8 outstanding). Tokens are minted ONLY for root/SYSTEM peers (`issue_off_token`), i.e. by `cirquora-netd confirm` run through polkit/sudo (the platform authentication is the human-present step). Root over the socket and the daemonless `cirquora-restore` (root) never need a token: that is the emergency exit. `block` and every other controller operation are unaffected. Audit log: issuance and refusals (never the token). | RUN LT-L-OFFGATE, UNIT `tests/off_gate.rs` |
| TUN ownership | `ip tuntap add ... user 0`. Just dropping `user <uid>` is NOT enough: the kernel treats an unset owner as "anyone may attach" (`tun_not_capable`); the lab caught that. Only euid 0 attaches; the controller gets the fd through `tun_handoff`. `/dev/net/tun` itself stays 0666 (it is the system's, shared with VPN clients); the restriction is on OUR persistent device. | RUN LT-L-TUNOWN (engine, user, controller, nobody: EPERM; root and the handoff work) |
| Relay order / I2 | relay allow-list rules precede the blanket engine accept in every backend; `engine_egress = "relays_only"` removes the blanket accept (Linux `meta skuid U ip daddr . tcp dport @relays4 accept`, macOS `... user U`, Windows one app+ip:port filter per relay). Default `any`. | RUN LT-L-RELAYSONLY (Linux); macOS/Windows UNIT/golden only |
| LAN scope | `lan_scope = "on_link"`: the LAN exemption is the set of directly connected subnets (main-table connected routes inside `lan_ranges`, not on the TUN) plus link-scoped multicast/link-local (224.0.0.0/4, ff00::/8, fe80::/10 when configured), measured at arm/prepare time. Each default range, with `lan_scope = ranges`: `10/8`, `172.16/12`, `192.168/16` private (a hotspot or carrier network can route a whole /8 upstream: that is the on-link LAN scope exposure), `169.254/16` link-local (includes cloud metadata on a VM), `224/4` multicast (mDNS/SSDP), `fc00::/7` ULA, `fe80::/10`, `ff00::/8` (IPv6 only with `ipv6 = route`); CGNAT `100.64/10` and public-looking addresses on the segment are never exempt. macOS/Windows return `Unsupported` for `on_link`. | RUN LT-L-ONLINK (a 10.99.0.7 host behind the LAN router: reachable in `ranges` = the exposure, unreachable in `on_link`), UNIT |

**The `owner` flag, evaluated (RUN, scratch containers):** Debian 12 (nftables 1.0.6, kernel 7.x): `table inet t { flags owner; ... }` is deleted the moment the one-shot `nft -f` process exits (the owner is its netlink socket), and `persist` is a syntax error. nftables 1.1.3 (Debian 13): `flags owner,persist` loads, the table survives the process but shows `flags persist` only (the owner is dropped, the table is orphaned), and a foreign `nft flush ruleset` still removes it. A real owner table would need the helper to keep one long-lived netlink socket and route EVERY nft change through it (and a helper restart orphans it again); that is a different architecture and was not built. Feature detection therefore has nothing to enable; the lab keeps the negative result in the test notes.

**What the flush numbers mean (RUN, 1 s fast check):** with the TUN and the policy routing intact, a flushed firewall leaks NOTHING in this lab, because every non-engine packet is still routed into the TUN (the kill switch is the second line, the routing is the first); the window only opens when the TUN is removed together with the firewall. The measured windows are in section 4 (LT-L-FLUSH). The bound is the poll period; it is not zero, and a flush at the instant of boot before the helper starts is covered only by the unit ordering (reasoned).

**Who may turn protection off (state this plainly in user docs):** the interactive user cannot, by themselves or through any process running as them, switch protection off through the helper: they need a root-authenticated token (polkit/sudo password) or must run `cirquora-restore` as root. A process of the controller account can still send `block` (more protection), read status, and tear down its own session. Root can always do everything (T6).

### 7.1 Installer-facing configuration (netd.json)

```json
{
  "allowed_uids": [1000],            // the desktop user (controller); first entry owns the socket
  "engine_uids": [971],              // the dedicated engine account: REQUIRED when ip_protection is on, disjoint from allowed_uids
  "engine_gids": [],                 // optional; no controller may be a member
  "ip_protection": true,             // default; false = no kill-switch sessions (and no pin required)
  "require_off_confirmation": true,  // default; off-confirmation gate
  "reconcile_fast_ms": 1000,         // default; 0 = off
  "reconcile_secs": 10,
  "engine_egress": "any",            // or "relays_only" (I2 enforced by the firewall)
  "lan_scope": "ranges"              // or "on_link"
}
```

`cirquora-netd confirm` (root only; run it through `pkexec`/`sudo`, e.g. a polkit action with `auth_admin` for `/usr/local/bin/cirquora-netd confirm` and NO argument passing) prints one token on stdout; the desktop shell hands it to the daemon, which attaches it to the next `disarm`/`restore` (`NetdClient::set_off_token`). The helper refuses to start with a config that violates the invariants; a broken config at boot still fails closed (emergency default-deny).
