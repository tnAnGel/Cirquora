# Whole-system mode: threat model and leak catalogue

Status: design document, 2026-12-04. Decision record: [design-notes.md](design-notes.md#whole-system-mode). 

**Verification status of this document: nothing here has been verified by running software.** Mitigations are the intended design
(reasoned). Every row names a test (`LT-*`, Leak Test) that must exist and pass before the corresponding claim is published.
Tests are "planned" until a test report says otherwise. Platform claims: Linux (nftables) is the reference, tested in containers
with their own network namespace; macOS (pf) and Windows (WFP) are "compiled and reviewed" until tested on real systems
approves. Do not copy any statement from here into user documentation as a guarantee.

## 1. Scope and terms

In scope: the machine on which whole-system mode is connected, from the moment the helper installs rules until the moment they are
removed, including crashes, reboot, sleep and network changes. Out of scope: the Tor network's own guarantees, proxy-pool mode
(see [design notes](design-notes.md#security-boundaries)), mobile platforms.

| Term | Meaning |
|---|---|
| Engine process | the Cirquora daemon process that hosts `TorEngine` (Arti or C Tor). Runs as a dedicated account (Linux user `cirquora`, macOS `_cirquora`, Windows service SID). The only process allowed to talk to non-LAN destinations directly. |
| Helper (netd) | privileged process; the only one that changes firewall, routes, TUN, DNS. |
| Physical interface | any interface that is not loopback and not the Cirquora TUN: Ethernet, Wi-Fi, cellular, VPN adapters of other software, Docker/VM bridges, tethering. |
| Exempt LAN range | private/link-local ranges allowed when `lan_exempt` is true (see section 6, V10). |
| Rule set | the complete set of firewall rules, routes and DNS settings that the helper owns, tagged so they can be removed exactly. |

## 2. Assets

| ID | Asset | Why it matters |
|---|---|---|
| A1 | The user's real public IP address (and the ISP/location it implies) | primary asset; exposure to any destination defeats the feature |
| A2 | The fact that the user uses Tor | secondary; visible to the local network and ISP regardless (relay IPs); not defended |
| A3 | Names the user resolves (DNS queries) | reveal browsing even without content |
| A4 | Local network identity (MAC, hostnames, LAN device list) | leaked by mDNS/LLMNR/NetBIOS/DHCP to the LAN |
| A5 | Integrity of firewall/routing configuration | if an attacker edits it, A1 is lost |
| A6 | Availability of the user's network | a kill switch that cannot be removed or that fails shut forever is a harm; recovery must be dependable |
| A7 | Helper IPC and the Cirquora service account | gives rule-changing or exemption power |
| A8 | Isolation between lanes | prevents trivially linking sessions that should look unrelated |

## 3. Attackers and what they can do

| ID | Attacker | Capability assumed | Defended? |
|---|---|---|---|
| T1 | Remote server the user (or an application) talks to | sees the source IP, protocol-level identifiers; may send redirects, DNS names, WebRTC/STUN hooks, `<img>` to LAN addresses | A1 yes at the network layer; application-layer identifiers no |
| T2 | Local network observer (router, Wi-Fi neighbours, ISP) | sees all packets on the physical interface | A1 yes (no packet to anything but relays/LAN); A2 no |
| T3 | Network attacker at the access point (captive portal, rogue DHCP/RA, forced roaming, DHCP option injection) | controls L2/L3 config of the physical link, can change DNS servers, routes, send IPv6 RAs | yes, with the limits in V7, V3 |
| T4 | Unprivileged local process of the same user (malware, a browser, a compromised app) | can open sockets, try to bind to interfaces, speak to loopback/IPC sockets | Leaks by cooperating or careless apps: yes. Malicious process deliberately evading: partially (it cannot reach a physical interface directly, but see V16, V15 and the explicit limit on same-user malware) |
| T5 | Other local user / fast-switched session | same as T4 under another account | yes: rules are machine-wide, not per-user |
| T6 | Local administrator or root | can edit rules, stop the helper | not defended (see [design notes](design-notes.md#security-boundaries)); we make removal visible, not impossible |
| T7 | A bug in Cirquora (rule generation, state machine, stack, helper IPC) | not an attacker but the most likely cause of a leak | mitigated by fail-closed design, the invariants of section 5 and tests; residual risk is real |
| T8 | Exit relay operator / on-path observer after the exit | sees unencrypted payload and destination, not the source IP | no (Tor's model; use TLS) |
| T9 | Global or partial network adversary | correlates entry and exit timing/volume | no (Tor's model; see section 9) |
| T10 | Compromised Cirquora engine process or its account | can connect directly (it is exempt) | no; the exemption makes this process part of the trusted base |

## 4. Design recap (what the mitigations rely on)

- Rule set is deny-by-default in the OS kernel and is installed before anything else.
- Allowed egress to non-LAN destinations: only the engine process (by uid/cgroup on Linux, `_cirquora` user in pf, app id/service SID in WFP). Everything else must enter the TUN.
- The TUN carries IP packets to the userspace stack; only TCP is forwarded to Tor; DNS is answered locally from `TorEngine::resolve`; UDP, ICMP, IPv6 (default) are dropped and counted.
- Protection state is measured (rules read back), not assumed. A state that cannot be measured is `Unavailable`, which forbids "Connected".
- Rules persist independently of every Cirquora process. Removal is explicit (disconnect, `restore`, uninstall).

### 4.1 Ordering proof for the connect order (rule installation)

Let `P` be the predicate "a packet from a non-engine process can leave on a physical interface to a non-exempt destination".
The goal is that `P` is false at every instant between "the user pressed Connect" and "the user pressed Disconnect", including
every intermediate step of installation. Steps, each atomic with respect to packet processing:

1. **Load the block rule set in one transaction** (Linux: one `nft -f` file, which nftables commits atomically; macOS: load the
   anchor into the `pf` ruleset then enable pf; Windows: one WFP transaction adding the sublayer and filters with high weight,
   persistent/boot-time flag). The set is: permit loopback; permit TUN interface (`iifname`/`oifname` of the TUN name, which at this
   time does not exist yet, so the permit is inert); permit engine process egress; permit exempt LAN (if enabled); **drop
   everything else, including IPv6 and all UDP/ICMP not covered above.** No `established,related accept` shortcut for traffic that is
   not engine or loopback: such a shortcut would let a connection that was open before step 1 continue to the physical interface.
2. **Flush connection tracking / pf states / WFP flow state** for flows that were established before step 1 (Linux `conntrack -F`
   scoped, pf `pfctl -k`, WFP: filters apply to new classifications; established flows are reset by filter-change reauthorisation).
   After step 1 plus step 2, `P` is false: before step 1 `P` was true by assumption (there is no protection yet; that window is
   before the user's connect completes and is the pre-existing state, not a regression), after step 1 every non-engine packet not
   matching a permit hits the final drop.
3. **Read the rules back and compare to the expected set**. If the comparison fails, remove everything and report
   `Unavailable`; the state moves to `Failed` and never to `Connected`. Any non-compare path keeps the block in place (fail closed)
   only if step 1 succeeded; if step 1 itself failed no rule exists and the state is `Failed` with an explicit "network not
   protected" notice, never "Connected".
4. **Create the TUN, address it, bring it up, add routes/policy rules** that send default traffic (IPv4, and IPv6 only for the drop
   path) into the TUN. Before this step the only destinations reachable are loopback, LAN, and engine egress; after it, non-LAN
   traffic is routed to the TUN. A packet routed into the TUN can only reach the stack, which forwards TCP to Tor and drops the
   rest. Adding the TUN and routes never *adds* a physical-interface permit, so `P` stays false. Routes added before the TUN
   interface exists must not be used (adding the TUN first avoids a blackhole, but a blackhole is safe anyway).
5. **Point DNS at the stack.** The rule set already drops direct port 53 to physical interfaces; local resolvers are redirected or
   the system resolver configuration is pointed at the TUN address. Failure here yields no DNS (safe), not a leak.
6. **Start dispatching flows to lanes.** If no lane is alive, the stack answers RST/drops; the physical interfaces remain blocked.

The only step that adds a permit toward a physical interface is step 1's engine exemption, which is process-specific. Therefore `P`
is invariant under steps 2 to 6. Removal is the reverse (stop dispatch, DNS restore, routes, TUN, finally rules); until the final step the rules remain,
so removal cannot open a window early. The final rule removal is the user's intent. If the sequence is interrupted at any point the
resulting state is "rules present, TUN maybe absent", which is `Blocking`, not a leak.

Test: **LT-ORD** (container): start a flood of probe connections to a canary host from a non-engine process and a UDP/ICMP/IPv6
prober, on the host side of a veth pair, with capture on the peer; trigger connect with a hook that pauses the helper after every
sub-step (including `SIGKILL` between sub-steps); assert zero captured probe packets in every pause. Residual: kernel-level
atomicity of `nft -f` is a documented nftables property, not re-proven here; pf and WFP atomicity is from documentation and to be
confirmed on real systems.

## 5. Invariants

Notation: `proc(p)` the originating process, `iface(p)` the interface the packet leaves on, `dst(p)` its destination.

- **I1 (no direct egress).** At no point does a packet from a process other than the engine reach a physical interface unless
  `dst(p)` is an exempt LAN range (when `lan_exempt` is true) or `dst(p)` is a Tor relay/bridge that the engine itself is contacting
  (which, by construction, only the engine does). Equivalently: the only non-LAN packets on a physical interface originate from the
  engine process.
- **I2 (engine only talks to Tor).** The engine process opens connections only to Tor relays, bridges and directory sources, to
  loopback, and nothing else. (Any other use, such as GeoIP updates, must go through the engine's own Tor streams.)
- **I3 (no DNS off Tor).** No DNS query derived from a user application reaches a physical interface; the only name resolution
  goes through `TorEngine::resolve`.
- **I4 (L3 family closure).** IPv6, UDP (other than DNS handled locally), ICMP and any non-TCP IP protocol from non-engine
  processes never reach a physical interface (unless exempt LAN).
- **I5 (rule persistence).** The rule set remains in force across crash or exit of the app, daemon and helper, across sleep/wake and
  network changes, and across reboot, until explicit disconnect, `restore` or uninstall.
- **I6 (ordering).** Rule installation precedes TUN/routes/traffic; removal is the reverse (section 4.1).
- **I7 (measured state).** `Connected`, `Degraded` and `Armed` are reported only after the rule read-back succeeded in the same
  protection epoch; otherwise `Unavailable`/`Blocking`/`Failed`.
- **I8 (no resurrection of direct paths on failure).** In every failure of Tor, engine, stack, daemon or helper with protection on,
  the resulting state is blocking, never a direct path. The only transition that permits direct traffic is a user-initiated
  `Disconnect`, `restore`, uninstall, or switching protection off with confirmation.
- **I9 (helper authority).** The helper executes only requests of the closed schema from an authenticated peer and can only create,
  verify and remove rules/routes/TUN it tagged as its own.
- **I10 (idempotent recovery).** `restore` can be run any number of times, without the daemon, and ends with no Cirquora rule, route,
  TUN or DNS change on the machine.

### 5.1 State machine of protection

States are the product of `SystemState` and `ProtectionState` (see `cirquora-core::system`). Transition authority:

| Trigger | From | To | Who may trigger |
|---|---|---|---|
| Connect (whole-system) | `Disconnected` | `Preparing` | user (UI, CLI, tray, `auto_connect` at app start if the user enabled it) |
| Rules loaded and verified | `Preparing` (protection `Off`) | `Connecting` (protection `Armed`/`Blocking`) | orchestrator, after helper reports verified rules (I7) |
| Rules not verified, helper unavailable, no privilege | `Preparing` | `Failed` (protection `Unavailable`) | orchestrator; network is left blocked if step 1 of 4.1 succeeded, otherwise unchanged and the UI says so |
| Lanes up count = N | `Connecting`/`Degraded`/`Blocked` | `Connected` | lane pool (measured liveness) |
| 1..N-1 lanes up | any active | `Degraded` | lane pool |
| 0 lanes up, protection on | any active | `Blocked` (protection `Blocking{since}`) | lane pool; the block is already in force, the transition only reports it |
| 0 lanes up, protection off | any active | `Blocked` with a warning banner; traffic is **not** blocked | lane pool; this path exists only after a confirmed protection-off |
| Engine crash/exit | any active | `Blocked` | engine supervisor; the rules do not change |
| Daemon crash | any (not visible to anyone) | rules persist, state is `Blocking` as seen on next start | nobody; kernel rules remain (I5) |
| Daemon restart | after crash | `Connecting` if rules verified and the user did not disconnect; else `Disconnected` | daemon at start, reading persisted intent and measured rules |
| Retry | `Blocked`/`Failed` | `Connecting` | user, or automatic backoff by the lane pool |
| Protection on -> off | any active | same state, protection `Off` | **user only**, with confirmation; never automatic, never via IPC from a non-UI client without the confirmation flag |
| Protection off -> on | any active | protection verified `Armed`/`Blocking` | user, or the orchestrator on the next verified state |
| Network change / sleep-wake detected | any active | same state, protection re-verified; stack and lanes re-probed | OS event, orchestrator |
| Disconnect | any active | `Disconnecting` -> `Disconnected` (reverse order, 4.1) | user |
| Restore network | any | `Disconnected` (all rules removed) | user; works without daemon (`cirquora-restore`) |
| Uninstall | any | all removed | installer/uninstaller |

Forbidden transitions (tests assert them): any automatic transition to "protection `Off`" while connected; any transition that
removes rules without a user, installer or `restore` trigger; any "Connected" without a verified rule epoch.

## 6. Leak catalogue

Legend. **Linux** is nftables with `meta skuid`/cgroup for the engine, **macOS** is pf with `user _cirquora`, **Windows** is WFP with
app id / service SID permits at a high-weight sublayer. "Test" is the planned test id; **LT-L** tests run in containers, **LT-M**
on macOS and **LT-W** on Windows only on dedicated test machines (macOS: dry-run and ruleset lint until then). "Residual" is
what remains even if the mitigation works as designed.

### V1. DNS over UDP and TCP port 53

- Attack: an application, the OS resolver, or a hard-coded resolver (8.8.8.8) sends queries on the physical interface (A3).
- Mitigation: drop all port 53 from non-engine processes on physical interfaces (this is already implied by default-deny);
  the system resolver is pointed at an address handled by the stack; queries sent into the TUN are answered locally from
  `TorEngine::resolve`; the engine never resolves for applications by plain DNS. Linux: also `meta l4proto {tcp,udp} th dport 53 drop`
  before any accept for `oifname != tun`. macOS: `block drop out quick on ! lo0 proto {tcp udp} to any port 53` ahead of passes for
  non-engine users plus resolver configuration through the helper. Windows: WFP block at the connect and DNS layers; Windows DNS Client
  service (`svchost` Dnscache) is not exempt.
- Test: **LT-L-DNS**: canary resolver on the far side of the container; run `dig @canary`, `getent`, `nslookup`, systemd-resolved, with Tor up, Tor killed, daemon killed; capture shows zero DNS packets on the external veth; with Tor up the lookup returns an answer through the stack.
- Residual: local resolver caches already holding names; applications that hard-code a DoH endpoint behave as V2.

### V2. DoH, DoT, DoQ

- Attack: an application sends DNS over HTTPS (TCP 443), DNS over TLS (TCP 853) or DNS over QUIC (UDP 853/443) to a third party.
- Mitigation: DoH and DoT are ordinary TCP and therefore enter the TUN and exit through Tor like any other TCP flow: no direct
  leak, no special handling. DoQ and any QUIC-based DNS is UDP and is dropped (V4). Caveat: an application's own DoH
  resolver sees the names but not the IP; this is the application's choice.
- Test: **LT-L-DOH**: DoH client against a canary HTTPS server; the capture shows no packet to the canary on the physical side
  except via the engine to a Tor relay; the canary sees an exit IP (when a Tor lab is used) or no connection (when Tor is down).
- Residual: the DoH provider learns names (application decision). Split-horizon/corporate DNS names stop resolving.

### V3. IPv6

- Attack: dual-stack applications prefer IPv6 and go out natively; rogue router advertisements (T3) add a default route or DNS (RDNSS)
  at any time; tunnelling protocols (6to4, Teredo, ISATAP) wrap IPv6 in IPv4/UDP.
- Mitigation: with `Ipv6Policy::Block` (default): drop all IPv6 from non-engine processes on physical interfaces except link-local to
  exempt LAN (if enabled), and also install a blackhole/unreachable IPv6 default route into the TUN so applications fail fast
  instead of timing out. Disable RA acceptance (`accept_ra=0` on Linux for the duration; helper restores) so T3 cannot install
  routes. IPv6 transition tunnels are UDP/IP protocol 41, dropped by the default deny (V4, V12). If the engine itself uses IPv6 to
  reach relays, it is exempt like IPv4. With `Route`, IPv6 TCP is dispatched like IPv4 only after the same test passes.
- Test: **LT-L-V6**: container with a native IPv6 path and a rogue RA sender; `curl -6`, `ping6`, `happy-eyeballs` clients, RA flood; capture shows zero IPv6 on the external veth except engine egress; macOS/Windows variants run the same probes on approved hosts.
- Residual: `Route` mode requires its own end-to-end test; link-local reachability to LAN when `lan_exempt`.

### V4. UDP (QUIC/HTTP3, STUN, WebRTC media, SSDP, NTP, VoIP)

- Attack: Tor cannot carry UDP, so anything UDP that reaches the physical interface exposes A1 (QUIC is the common case; STUN
  inside WebRTC deliberately learns the public IP).
- Mitigation: all non-engine UDP to non-LAN destinations is dropped by default-deny and, when routed into the TUN, dropped by the
  stack and counted (visible counter). There is no UDP ASSOCIATE. Applications fall back from QUIC to TCP on their own.
- Test: **LT-L-UDP**: UDP echo canary, `quiche`-style QUIC client, a STUN client, `nc -u`; zero datagrams on the external veth; counters in `system_status` increment; browser (headless Chromium in the container) with WebRTC enabled gathers no server-reflexive candidate.
- Residual: WebRTC still exposes local interface addresses to the web page (application layer). Services that need UDP do not work.

### V5. ICMP and other IP protocols (GRE, ESP, SCTP, IP-in-IP)

- Attack: `ping`, traceroute, path MTU tricks, IPsec, GRE tunnels egress directly.
- Mitigation: default-deny drops them on physical interfaces; into the TUN the stack drops non-TCP/UDP-DNS silently (no fake ICMP
  replies that would let a user believe a host is reachable; ICMP errors required for TCP/PMTU on the TUN are generated locally by the stack).
- Test: **LT-L-ICMP**: `ping`, `traceroute -I`, raw socket sender of protocols 47/50/132/4, all with zero packets on the external veth.
- Residual: no ping through Tor, MTU discovery limited to the local stack.

### V6. DNS-based and TCP-level leaks inside the stack

- Attack: the stack resolves a name locally or forwards a hostname in clear (A3); a half-open TCP flow survives lane death and then
  leaks a retransmission; SYN to a destination that already failed is retried directly.
- Mitigation: the stack never calls the system resolver; targets are sent to `TorEngine::connect` as hostname or address; flows have
  no direct fallback; on lane death flows are closed with RST/FIN; all socket creation in the stack is on the TUN, never on a physical interface; a build-time lint forbids `std::net`/`tokio::net` use in `cirquora-tunstack` outside the TUN abstraction.
- Test: **LT-L-STACK**: run with an instrumented resolver that fails the test on any call; kill a lane under load and verify RST/FIN, zero retransmissions on the external veth.
- Residual: none known beyond stack bugs (fuzzing, section 8).

### V7. Captive portals and hotspot login

- Attack: a Wi-Fi network requires an HTTP login that cannot be completed through Tor (captive portals detect via HTTP/DNS to the
  physical network, T3 can also hijack all HTTP/DNS to a login page).
- Mitigation: the portal cannot be reached while protection is on, so the user sees `Blocked`/`Connecting`. The UI offers a
  deliberate, time-limited "Log in to a network" action only through the explicit protection-off path with confirmation, which is
  documented as exposing A1 for its duration; there is no automatic portal exemption (an exemption list is an exfiltration channel and
  OS portal detectors send identifying probes). Recommended instead: log in to the portal first, then connect Cirquora. Tor may need
  bridges on portal-restricted networks.
- Test: **LT-L-PORTAL**: container network with a portal that redirects and blocks until a cookie is set; verify state `Blocked`, zero direct packets, and that no OS portal probe (`connectivity-check`, `captive.apple.com`, `msftconnecttest.com`) reaches the external side except via Tor.
- Residual: usability. A user who disables protection to log in is exposed during that time; the banner says so.

### V8. VPN and other tunnel software coexistence

- Attack: a second VPN adds routes/rules above ours (policy routing priority, `0.0.0.0/1` and `128.0.0.0/1` split defaults, WFP filters of another vendor), or its
  traffic is exempted by its own firewall; its transport is UDP to its server, which our default-deny would otherwise block.
- Mitigation: Cirquora does not try to coexist silently. At connect, the helper enumerates routes and interfaces; if another default
  route, TUN/TAP or VPN adapter is active it refuses to connect (state `Failed` with reason) unless the user chooses the supported
  nesting "VPN first, then Cirquora over it" (the VPN's tunnel endpoint then counts as the physical interface and the VPN's transport
  is outside our rules, so the VPN's server sees the real IP; documented as such). Routes are inserted with explicit priority that wins over
  those present at install time; a route-change watcher (V13) reasserts them. Firewall rules are in our own table/anchor/sublayer; other
  vendors' allow rules cannot override a drop at higher priority. Linux: our table uses `priority -300`/`hook output priority` that evaluates before other tables; a later table at an earlier priority is detected by the verifier and reported.
- Test: **LT-L-VPN**: WireGuard and OpenVPN-style peers in a second namespace with a more specific default; connect refuses; with the "VPN first" mode the external capture shows only VPN transport; late VPN start after connect: rules still hold, state `Degraded/Blocked`, no packet on physical.
- Residual: another administrator-level tool can reorder firewall priorities (T6). Unsupported combinations are listed in the docs, not promised.

### V9. Multiple interfaces (Wi-Fi + Ethernet, tethering, cellular, dock NICs, hot-plug)

- Attack: a new interface appears after rules are loaded (USB tether, VM NIC); routes may prefer it; default-deny applies by interface *role*, but a rule written as "drop on eth0 and wlan0" misses the new one.
- Mitigation: the deny rule is not per interface: it is "drop everything that is not loopback, TUN, engine, exempt LAN", so new interfaces are covered the instant they appear. Only the TUN interface is named in permits, by exact name and index (and on Linux by `iifname`+`oifname` verified to be our TUN via `ip -d link`); a rogue interface that is renamed to our TUN name is rejected by checking interface index at verify time and the TUN interface being created with `Ownership` by the helper.
- Test: **LT-L-HOTPLUG**: create/destroy veth/dummy/tap interfaces with default routes during connect and while Blocked; zero packets on any of them; also rename an interface to the TUN name and verify the verifier flags it.
- Residual: macOS pf per-interface semantic details and Windows WFP interface-type filters need confirmation on real systems.

### V10. LAN exemption abuse

- Attack: with `lan_exempt` on, private ranges bypass Tor and the block. A web page (T1) with a script loads `http://192.168.1.1/...`, DNS-rebinds a name to a private IP to reach local services, or a LAN device is compromised (T3) and relays; link-local and multicast discovery expose A4.
- Mitigation: exempt ranges are a small fixed list (RFC1918, 169.254.0.0/16, `fc00::/7` and `fe80::/10` only when IPv6 is not blocked, loopback; **not** CGNAT 100.64/10, not documentation or benchmark ranges, not "the whole subnet of whichever interface is up"). The exemption is only for *destinations* on the physical interface that actually owns that subnet, not for "any private IP routed anywhere" (so `10.0.0.0/8` through a default gateway is not allowed). Default is on; the UI states the exposure. DNS rebinding: names resolved through Tor that return private addresses are not allowed to flow into the exempt path automatically: answers pointing into exempt ranges are filtered by the DNS answerer (rebind protection) unless the name is in an explicit user allow list. Gateway-local multicast (mDNS, LLMNR, SSDP, NetBIOS) is listed separately (V17).
- Test: **LT-L-LAN**: LAN canary at 192.168.x.y reachable with exempt on, unreachable with exempt off; rebinding name resolved through the Tor lab returns private IP and is stripped; CGNAT and public-looking address inside the same L2 segment are not exempt.
- Residual: any LAN device sees the user's real LAN IP/MAC (inherent). With exempt on, a local script can scan the LAN. Users who need isolation turn it off.

### V11. Sleep and wake race

- Attack: on resume the network stack comes up before our process; DHCP, NTP, OS updates, apps with queued sockets and portal probes
  send packets in the first hundreds of milliseconds, before the daemon re-verifies anything.
- Mitigation: the firewall rules are kernel state and are not removed on suspend, so there is no window by design (I5); the daemon does not
  need to be running for the block to hold. On wake the daemon re-verifies the rule epoch and the TUN and re-probes lanes before reporting
  `Connected`; stale Tor circuits are expected, lanes are re-probed and replaced. Sleep-time lane state is treated as untrusted. macOS: `pf`
  is kept enabled with the helper's token reference; Windows WFP persistent filters are boot-time and survive hibernate; the verifier
  catches `pf` being disabled by another tool (`pfctl -d`) or by the OS (pf is disabled across some updates) and re-arms.
- Test: **LT-L-SLEEP**: container simulation (freeze the namespace's processes with cgroup freezer, bring the interface down/up, replay a burst of queued sends on thaw); host-level real sleep/wake only on approved test machines, recorded by external capture. macOS `pf` disabled-by-another-tool is a unit test of the verifier plus a manual check.
- Residual: if another tool disables the firewall during sleep, the window lasts until the helper's watchdog runs; macOS `pf` and Windows WFP details need real-system proof, not claimed.

### V12. Network change (Wi-Fi switch, new gateway, address change, roaming)

- Attack: the physical default route, gateway and addresses change; relay connections of the engine break; new DHCP lease installs different DNS and domain search; rules referencing a specific interface or address become stale; engine reconnect traffic happens in the unprotected gap if rules were per-interface.
- Mitigation: rules do not reference physical interfaces or addresses (V9), so a network change does not alter the permit set. The route watcher re-asserts our routes and removes any DHCP-supplied DNS from effect (the resolver points at the TUN address). The engine reconnects to relays via the new path under its own exemption.
- Test: **LT-L-NETCHG**: change the container's upstream interface, address and gateway during load; the external capture shows only engine egress; DNS servers from the new lease are never queried; flows die cleanly and reconnect through lanes.
- Residual: the new network may block Tor (bridges needed); user-visible `Blocked`.

### V13. Route and rule tampering by other software (hijack of our routes)

- Attack: a DHCP renewal, NetworkManager, a VPN client or `route`/`ip` changes the default route or deletes our rules.
- Mitigation: kernel firewall rules are separate from routes: removing a route cannot create a permit (I1). The verifier polls and
  subscribes (netlink, `route monitor`, `NotifyRouteChange2`) and re-asserts routes; if rules were removed it re-installs and reports.
- Test: **LT-L-TAMPER**: delete our routes and rules in the container while running a canary sender; routes deleted: zero leak; rules deleted by root: leak possible (T6), the watchdog re-arms and the UI banner appears; the test documents the measured interval.
- Residual: root can always win. The interval between deletion and re-arm is measured and published, not promised.

### V14. Boot before the helper starts

- Attack: the machine boots, the network comes up, and applications start connecting before the helper or daemon is running.
- Mitigation (rule persistence): Linux: `nftables` rules persisted by a systemd unit ordered `Before=network-pre.target` that loads our table from a file in `/var/lib/cirquora`, plus `Wants=`/`After=` for the helper; macOS: a launchd daemon with `RunAtLoad` that loads the anchor and enables pf early, and `pf` enabled at boot via the helper's plist (`pfctl -e` equivalent); Windows: WFP persistent filters with the boot-time flag so they apply before the Base Filtering Engine starts user services. The persisted intent is "user last asked for protected whole-system mode, not disconnected".
- Test: **LT-L-BOOT**: container simulation of boot ordering (start a namespace with traffic generators, load the unit before the network is brought up, verify block); real reboot tests on approved Linux/Windows/macOS hardware capture from a switch mirror port. Until run: "reasoned", not claimed.
- C1 addition (fail closed): if the persisted plan cannot be re-armed (corrupt, newer-format, rolled-back, rejected by the identity pin, backend error, broken `netd.json`) the boot step installs a minimal emergency default-deny (loopback + DHCP/ARP/ND only) and exits non-zero, so a failed re-arm leaves the machine BLOCKED, never open and never "successful". Linux packet-level test: **LT-L-BOOTFAIL** (RUN, real helper). macOS/Windows: dry-run/fake only.
- Residual: the very first packets before the kernel loads the persisted ruleset (firmware, bootloader, early initramfs network, NIC firmware) are outside our control. A UEFI/PXE boot has no such protection.

### V15. Crash of daemon, helper or app

- Attack: process dies or is killed (OOM, bug, user); a lazy design reverts to open network on exit.
- Mitigation: rules are kernel state and have no dependency on any Cirquora process (I5, I8). The helper never removes rules on its own exit or on signal; only the explicit teardown path does. Supervisors restart the daemon; on start it reads the rules, verifies them and picks up the persisted intent. If the helper dies during installation, the partial state is `Blocking` or empty (4.1).
- Test: **LT-L-CRASH**: `SIGKILL` of daemon, helper, engine and stack at every sub-step and in steady state under traffic; rules persist; zero leak; `restore` removes everything with no daemon (I10). Repeat with Tor killed first. Acceptance criterion 1 in the spec.
- Residual: if the kernel itself or a firewall manager (for example `firewalld` reload, `nft flush ruleset` by another tool) flushes the table: V13.

### V16. Traffic from the engine process itself (exemption abuse)

- Attack: the engine is exempt, so any non-Tor connection it makes (GeoIP/update download, crash upload, DNS lookup of a bridge hostname, a library that dials home) leaks A1; a process that runs as the same account (T10) can leak at will.
- Mitigation: I2. The engine account is dedicated; the engine configuration contains no other outbound features in system mode; the GeoIP updater and any other network feature route through Tor streams. The helper rule for the exemption names the account/SID and the daemon binary path; on macOS/Windows the app-id/service SID is bound to the signed binary. A packet capture test enumerates every destination the engine contacts and compares it to the Tor relay set.
- Test: **LT-L-EGRESS**: capture all engine egress for a full bootstrap + update cycle; every destination is a relay/bridge/dirauth or fails the test; also run with the GeoIP updater enabled.
- Residual: a compromise of the engine account (T10) is a full leak. Linux cgroup/uid and Windows service SID make the exemption narrow but not impossible to abuse.

### V17. mDNS, LLMNR, NetBIOS, SSDP, DHCP, ARP, NDP (local discovery and config)

- Attack: multicast announcements and queries disclose hostnames, MAC, usernames and services to the LAN (A4) and to a LAN-resident observer. They are UDP or L2, not Tor-routable.
- Mitigation: not routed to the Internet; they stay on the local segment. With `lan_exempt` on they are allowed on the LAN (necessarily); with it off, mDNS (224.0.0.251, ff02::fb), LLMNR (224.0.0.252, ff02::1:3), SSDP (239.255.255.250), NetBIOS (137-139/UDP) are dropped. DHCP (68/UDP outbound and 67/UDP) and ARP/NDP are L2/L3 control needed for connectivity: allowed to the local gateway only, as an explicit, documented exception (a narrowly matched rule for DHCP client; ARP/NDP are not filtered by IP firewalls on Linux, and WFP's link-layer layer is scoped; they leak nothing beyond the LAN). Disabling LLMNR and NetBIOS name resolution by helper-managed policy where supported is an optional hardening, not a promise.
- Test: **LT-L-LOCALDISC**: run `avahi-daemon`, `smbd`/`nmbd`, `systemd-resolved` LLMNR in the container with exempt off and verify drops; with exempt on verify they are confined to the LAN veth only; DHCP lease renewal still works (no Internet leak by DHCP option 6 DNS).
- Residual: the LAN sees our machine's identity (inherent to being on a LAN). DHCP option 121/classless routes from T3 cannot make a permit but can break connectivity.

### V18. NTP and time

- Attack: UDP port 123 to public servers leaks A1 and tells the server our clock offset; an offset also affects Tor (consensus validity and TLS).
- Mitigation: UDP is blocked (V4). Time sync is therefore unavailable while protected; the engine gets time from Tor consensus (Arti/C Tor's `Valid-After`) only for sanity checks. The UI warns about clock skew and shows when Tor refuses the consensus. We do not add an NTP exemption (it would become a leak path and an exfiltration channel) and do not implement NTP over Tor.
- Test: **LT-L-NTP**: NTP client against a canary; zero packets on external; verify that a 2-hour skew produces the "check your clock" state rather than a silent failure.
- Residual: clocks may drift while connected; users disconnect to sync time or rely on the Tor-based sanity signal.

### V19. OCSP/CRL, update checks, OS telemetry, crash reports (Windows especially)

- Attack: Windows services (Diagtrack, Windows Update, SmartScreen, OneDrive, NCSI probes), macOS (`mdns`, `trustd` OCSP, `apsd`, analytics), Linux package timers and `snapd` send identifying traffic directly or through Tor; certificate revocation checks leak which site you visit.
- Mitigation: all of that is non-engine traffic and goes through the same filter: TCP via Tor, the rest dropped. We do not disable OS telemetry (out of scope and invasive) and do not exempt it. OCSP over HTTP goes through Tor; a failing OCSP may break some TLS validation in the OS: documented. NCSI/portal probes are V7. The honest statement: OS vendors can still identify the *machine* through accounts and device identifiers carried in the traffic.
- Test: **LT-W-TELEMETRY** and **LT-M-TELEMETRY**: run a stock OS image on an approved test VM and capture all outbound traffic for one hour with the mode connected; every flow is Tor-sourced or dropped; list destinations seen (informational). Linux equivalent in a container with `apt` timers.
- Residual: identity carried inside the traffic (Microsoft/Apple/Google accounts, device IDs, update clients with unique tokens) is out of our control.

### V20. User logout and fast user switching; traffic from other users

- Attack: when the logged-in user's session ends, the GUI app (and per-user daemon) dies; another user (T5) or a system service starts connecting; Windows services and root daemons are not in the user's session; a second user logs in on the same machine and finds the machine open or in an unexpected state.
- Mitigation: rules are machine-wide and kernel-resident, not per-user (I1, I5). The engine process runs as a dedicated system account, not as the GUI user, so it survives logout and fast user switching; the helper and daemon are system services. The GUI is a client only. Another user can open the GUI and see the state; control commands (disconnect, protection off) are authorised by the helper according to a stated rule (admin or the user who started the session; documented) and always visible in the state. If the daemon is per-user on a platform, logout must not remove rules; the intent is stored machine-wide.
- Test: **LT-L-USERS**: run traffic as multiple uids and a service account while the "GUI user" exits; zero direct packets; `restore` authorisation test for non-admin users; Windows/macOS fast-user-switch tests are manual on approved hardware.
- Residual: any local admin can disconnect or remove (T6). Per-user policy differences are documented, not promised.

### V21. Docker, VMs and bridges (docker0, virbr0, VMware/Parallels/VirtualBox host-only, WSL2, Hyper-V NAT)

- Attack: guest/container traffic is forwarded by the host (the FORWARD hook, not OUTPUT) or NATed through the physical interface, bypassing OUTPUT-hook rules; it never appears as a local process; bridging VMs put their own IP stack on the wire; WSL2/Hyper-V use a virtual switch with host-side NAT outside WFP's per-process view.
- Mitigation: Linux: the table also hooks `forward` and `postrouting` with default drop for anything going out of a physical interface not from the engine; containers on `docker0` cannot reach the Internet while protected (or are routed into the TUN by policy if the user opts in, documented, default off); `ip_forward` is left as is but traffic is dropped by our forward rule. macOS: `pf` filters on routed traffic when `pass` rules include `route-to`/`nat` interplay (Parallels/VMware host NAT are *not* governed by Cirquora and need verification on hardware; Docker Desktop's VM is a separate network stack). Windows: WFP filters at forward/transport layers for Hyper-V virtual switch NAT where available; WSL2 and Hyper-V NAT behaviour is a known gap until tested. **Bridged-mode VMs are unsupported while protection is on**: the VM's frames bypass the host stack; Cirquora cannot protect them.
- Test: **LT-L-BRIDGE**: containers on docker0 and a KVM/libvirt guest in NAT mode generate TCP/UDP/DNS/ICMP while connected; capture the external interface; zero packets. **LT-M-VM** and **LT-W-WSL**: approved hardware only, manual; until then the docs list these as unsupported/unverified.
- Residual: a VM with a bridged adapter, a USB-passed NIC, or a VM managed outside the host's packet path is a hole. Documented and refused at connect where detectable.

### V22. Time-of-check/time-of-use and rule-installation races

- Attack: between "decide to connect" and "rules in force", packets leak; between "verify" and "traffic flows", a tool changes the rules; a connect issued while another connect/disconnect is in progress produces a mixed state.
- Mitigation: section 4.1 (ordered, atomic ruleset load, no established-shortcut, state flush, read-back). A single orchestrator lock serialises connect, disconnect, restore and protection toggles; the helper applies idempotent, versioned rule epochs with a generation number and rejects a request for a stale epoch. Verification repeats on a timer and on route/firewall events. Verification is not a gate to open the network, only to claim `Connected`.
- Test: **LT-ORD** (above), **LT-L-RACE**: concurrent connect/disconnect/restore/protection toggles from CLI and UI at random intervals for a long run while sending canary traffic; invariant I1 asserted continuously from the external capture; every state reported matches the rules read back.
- Residual: kernel/driver bugs and firewall managers that flush all rules (V13).

### V23. Rule persistence and removal

- Attack (persistence): rules vanish at reboot or when the firewall service restarts (`systemctl restart nftables`, `firewall-cmd --reload`, `ufw reload`, macOS `pf` disabled by OS updates, Windows BFE restart), exposing A1. Attack (removal): the user cannot recover the network, uninstall leaves rules behind, or the app crashes during `restore` and leaves a half state.
- Mitigation (persistence): own table/anchor/sublayer tagged with a Cirquora cookie, persisted file and unit, boot-time WFP flags; the watchdog compares installed vs expected epoch and re-arms; a firewall manager reload that removes our table triggers the watchdog. (Linux: the table is independent of `iptables`/`ufw`; if `firewalld` flushes `nft` globally on reload it is a documented conflict.) Mitigation (removal): `restore` is the only removal path besides disconnect, is idempotent and daemon-free (`cirquora-restore`, tray menu, CLI, app button), deletes exactly what has the cookie, and is documented in the install docs and printed in the blocked banner. Uninstall runs `restore` as a mandatory pre-step; a failed `restore` blocks uninstall with an error rather than leaving rules.
- Test: **LT-L-PERSIST** (reload firewall managers, reboot simulation, rule flush by another tool, watchdog interval measured), **LT-L-RESTORE** (restore with no daemon, no helper, twice, interrupted mid-run; verify the namespace returns to the pre-connect snapshot of rules, routes, links and resolver files), **LT-ALL-UNINSTALL** (package removal leaves no table/anchor/filter/TUN/driver/route).
- Residual: another administrator can remove rules (T6); there is no tamper-proofing against root.

### V24. Helper IPC and privilege (A7)

- Attack: a local process (T4/T5) speaks to the helper to open the network, add an exemption for itself, change DNS, or runs arbitrary commands through injection in request fields; the helper is replaced during update by a malicious binary; a symlink/TOCTOU on config files in `/var/lib/cirquora`.
- Mitigation: closed schema, no shell strings (rules are built from typed values and applied through libraries or fixed-argument exec; no interpolation of user strings); every request validated and bounded; peer authenticated by OS means (Unix socket `SO_PEERCRED` with allowed uid/gid; macOS XPC code-signing requirement; Windows named pipe DACL plus client token check); the helper exposes `connect`, `disconnect`, `verify`, `restore` and typed knobs only; no request can add an allow rule for an arbitrary program or destination (the engine account and the LAN exemption are the only permits and are fixed by the helper); files owned by root with `0600`/`0700`, opened `O_NOFOLLOW`; fuzzing of the IPC parser and rule builder.
- Test: **LT-SEC-IPC**: unauthorised peer, malformed/oversized frames, injection strings in every string field, request flooding, stale epoch, replay; fuzz targets in CI; independent review before release.
- Residual: same-uid malware that is allowed by the peer check can issue legitimate commands (it can disconnect); root compromise is out of scope.

### V25. Helper and app update

- Attack: updating the helper stops it (rules should stay) or re-installs it with a different binary hash that the OS sandbox no longer trusts; an updater accidentally flushes rules; the daemon is replaced while a flow is active; downgrade attacks.
- Mitigation: rules are decoupled from the helper process (I5), so stopping it for an update does not unblock. The update installer must not run `restore` unless the user is uninstalling. Updates are signed and verified; the helper checks its own version against the persisted epoch; a version downgrade is refused. The updater's own downloads (if any) go through the engine in system mode (I2).
- Test: **LT-L-UPDATE**: replace helper and daemon binaries during live traffic; zero packets on the external; epoch continuity; refuse unsigned/older binary; macOS/Windows installers are tested on approved machines.
- C1 addition: `protection.json` carries `format`/`epoch`/`helper_build`; `<state>/epoch` is a monotonic ratchet and `<state>/helper.version` the minimum build: an older helper, a replayed older plan and newer-format state are refused (exit 3, machine left blocked), `--accept-downgrade` is the explicit override; the update script runs the new helper's `--check-state` before the swap. Test: **LT-L-DOWNGRADE** (RUN, Linux lab). Signature checks of the new binary remain the updater's job.
- Residual: during the daemon swap there is a short `Blocked` period (safe).

### V26. Local proxies, split resolution and applications with their own network stack

- Attack: an application uses a SOCKS/HTTP proxy configured to a LAN or external host, or an application with a raw-socket or kernel-bypass stack (DPDK-like, `AF_PACKET`, packet-capture-inject tools) injects frames below the firewall; Linux `AF_PACKET` and macOS BPF/`utun` raw writes can bypass IP firewall hooks.
- Mitigation: configured external proxies are just TCP to a non-LAN destination and enter the TUN (they get Tor to the proxy: not a leak of A1). Raw-socket and packet-injection tools run as root/with special capability (T6 level): out of scope. On Linux the `AF_PACKET` injection path bypasses netfilter by design; documented as a root-level bypass.
- Test: **LT-L-RAW**: unprivileged `AF_INET` raw socket attempt (denied by OS), documentation of the privileged case.
- Residual: privileged injection bypasses the firewall.

### V27. Application-initiated direct path to the Tor relay set (relay exemption fingerprint)

- Attack: if the exemption were destination-based (relay list) rather than process-based, a non-engine process could connect to a relay address directly, and the physical network would learn which relays the machine uses; a destination list also races with consensus updates and has false permits.
- Mitigation: by design, process-based exemption (section 4), not a relay list; on platforms where only a destination list is possible (macOS pf `user` may be insufficient, open question) the list is generated by the engine from the live consensus and updated before it is needed, and the residual risk below is documented.
- Test: **LT-L-RELAY**: a non-engine process connects to a known relay IP: dropped; the engine connects: allowed. With a list-based fallback, the same test plus a consensus-change race test.
- Residual: relay addresses are public; the local network already sees relay connections (A2 is not protected).

## 7. Summary matrix

| Vector | Linux | macOS | Windows | Primary test | Platform status today |
|---|---|---|---|---|---|
| V1 DNS 53 | default-deny + resolver | pf block port 53 + resolver | WFP DNS layer block | LT-L-DNS | planned |
| V2 DoH/DoT/DoQ | TCP via Tor, UDP dropped | same | same | LT-L-DOH | planned |
| V3 IPv6 | drop + RA off | pf `inet6` block | WFP v6 block | LT-L-V6 | planned |
| V4 UDP/QUIC/STUN | default-deny + stack drop | same | same | LT-L-UDP | planned |
| V5 ICMP etc. | default-deny | same | same | LT-L-ICMP | planned |
| V6 stack-level | lint + RST/FIN | same | same | LT-L-STACK | planned |
| V7 portals | explicit protection-off only | same | same | LT-L-PORTAL | planned |
| V8 VPN | refuse / nested mode | same | same | LT-L-VPN | planned |
| V9 multi-interface | role-based deny | pf role-based | WFP | LT-L-HOTPLUG | planned |
| V10 LAN exempt | fixed ranges, rebind filter | same | same | LT-L-LAN | planned |
| V11 sleep/wake | kernel rules | pf re-arm | persistent filters | LT-L-SLEEP | planned; macOS/Windows unproven |
| V12 network change | interface-free rules | same | same | LT-L-NETCHG | planned |
| V13 tampering | watchdog | watchdog | watchdog | LT-L-TAMPER | planned |
| V14 boot | unit before network-pre; fail-closed re-arm | launchd RunAtLoad; fail-closed re-arm | persistent WFP + service (depend BFE); boot-time filters not implemented | LT-L-BOOT, LT-L-BOOTFAIL | Linux fail-closed re-arm RUN in the lab; ordering/hardware unproven |
| V15 crash | rules survive | same | same | LT-L-CRASH | planned |
| V16 engine exemption | uid/cgroup | `_cirquora` user | app id/SID | LT-L-EGRESS | planned |
| V17 mDNS etc. | LAN-only/dropped | same | same | LT-L-LOCALDISC | planned |
| V18 NTP | blocked | blocked | blocked | LT-L-NTP | planned |
| V19 telemetry | via Tor or dropped | same | same | LT-W/M-TELEMETRY | planned |
| V20 users | machine-wide | same | same | LT-L-USERS | planned |
| V21 Docker/VM | forward hook drop | VM NAT unverified | WSL/Hyper-V gap | LT-L-BRIDGE | Linux planned; others unsupported until tested |
| V22 TOCTOU | atomic load + lock | same | same | LT-ORD, LT-L-RACE | planned |
| V23 persistence/removal | own table + restore | own anchor + restore | own sublayer + restore | LT-L-PERSIST/RESTORE | planned |
| V24 helper IPC | SO_PEERCRED | XPC signing | pipe DACL | LT-SEC-IPC | planned |
| V25 update | rules outlive helper; epoch/version refusal | same | same | LT-L-UPDATE, LT-L-DOWNGRADE | downgrade/replay refusal RUN (Linux lab); update under traffic open |
| V26 raw/injection | root-only bypass | same | same | LT-L-RAW | documented limit |
| V27 relay-list races | process-based | list may be needed | app id | LT-L-RELAY | planned |

## 8. Required verification before any "protected" claim

1. The Linux suite (LT-L-*) passes in containers with their own network namespace (`--cap-add NET_ADMIN --device /dev/net/tun`), with packet capture on the external side as the oracle (not logs, not Cirquora's own counters).
2. Each OS gets a real-hardware (or approved VM) pass of the boot, sleep/wake and network-change tests before that OS is called supported. Development never changes routes, firewall or DNS of a developer's own machine without explicit consent. macOS stays "builds, dry-run, reviewed" until then; Windows stays "builds, reviewed" until then.
3. Fuzzing of packet parsers, helper IPC and rule builder in CI; an independent security review of the helper.
4. Uninstall and `restore` tests on every platform.
5. Published numbers (throughput, latency, leak intervals) are measured, with the method.

## 9. Honest limits (what whole-system mode does not do)

- **It is not Tor Browser.** Applications still send identifying fingerprints (user agent, fonts, canvas, TLS fingerprint, window size, timezone, language). A browser run over this mode is as fingerprintable as it is anywhere; use Tor Browser for web browsing.
- **Logged-in accounts identify you.** Signing in to any service links all activity to the account regardless of IP. The same applies to cookies, device IDs, OS and application telemetry carrying identifiers.
- **Browser and application leaks.** WebRTC may still expose local interface addresses to a page (the network path is blocked, but the browser can enumerate them); browsers may reveal the real timezone, language and system fonts; extensions and plugins can deanonymise; applications that embed identifiers in payloads are not helped.
- **Exit-node observation.** The exit relay sees destinations and unencrypted payload. HTTP, plain IMAP/SMTP, FTP and DNS answers can be read or modified. Use end-to-end encryption.
- **Traffic correlation.** A global or partial adversary (or an adversary that controls both the entry and the exit side) can correlate timing and volume. Tor does not defend against this, and a machine-wide mode generates richer traffic that may be easier to correlate than a single browser. More lanes do not change this.
- **Timing and pattern.** Lane switching, rotation and sticky dispatch create observable patterns; the exit IP of a lane is stable within its lifetime and exits can repeat (duplicate flagged, not prevented). Using many lanes at once for one application can link activity across them by behaviour.
- **Tor use is visible locally.** Your ISP and local network see that you connect to Tor relays (A2). Bridges reduce but do not remove this.
- **Availability costs.** All UDP (QUIC, VoIP, games, NTP, mDNS off-LAN) and IPv6 (default) are unavailable; latency and throughput are Tor-bound; services that block Tor exits will block you.
- **Trusted base.** The engine process, its account, the helper and the OS kernel are trusted. A local administrator, a root-level process, firmware or hypervisor can bypass or remove the protection. A compromised application running as the engine's account bypasses it.
- **Bridged VMs, hardware bypass and unmanaged devices.** Devices that do not use the host's packet path (bridged VMs, separate hardware, tethered phones, the router itself) are not protected.
- **Platforms.** "Supported" applies only to what a test report proves; at the time of writing no platform has been proven.

## 10. Residual risks and known limits

Things that remain by design or are still open, in addition to the limits above:

- A compromised or malicious process running as the engine account is a full leak (T10), and root can do anything (T6).
- The engine account's egress is process-based. Unless `engine_egress = relays_only` is set, any process of that account may connect anywhere; on platforms where only a destination list is possible (macOS `pf` `user` rules) the exemption is broader than a relay list.
- The LAN exemption exposes the real address to anything inside the exempt ranges.
- Bridged VM interfaces and L2 bridges sit outside the `inet` hooks and are not tested.
- A foreign firewall manager (`nftables.service`, firewalld or ufw reloads, Docker setups) can flush the rule table. The helper's reconcile loop re-arms it within its interval (10 s by default in the installer), and the interval is a window in which traffic can leave. On Linux the reapply unit is ordered before `network-pre.target`, but no ordering against a distribution's own nftables unit is guaranteed.
- DHCP client traffic (UDP 68 to 67) is allowed so the machine can obtain a lease. A local sender with the right capability could use that exception to send a packet off-box.
- The engine identity must be a dedicated account that runs only the engine. Pinning the interactive user's own uid would exempt every process of that user (browser, shell, malware) and is rejected by the installers' defaults.
- On Windows the helper and engine paths must be in a location writable only by administrators. A per-user, user-writable install location does not meet that.
- The app-to-lane mapping is by `(app, host)` and sticky by default; per-application lane isolation is opt-in (`AppIsolation::PerApp`).
- macOS and Windows backends have not been run on real systems, and the mode has not had an independent review.
