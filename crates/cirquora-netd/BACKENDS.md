# OS backends of `cirquora-netd`

Contract for the Linux, macOS and Windows backends. Implement the `NetBackend` trait in `src/backend.rs`
(files `src/linux.rs`, `src/macos.rs`, `src/windows.rs`). The `mock` backend is the executable reference.

**Contract additions (C1, all additive: every earlier method keeps its meaning)**

* `NetBackend::emergency_block(ctx)` (default provided): the FAIL-CLOSED fallback used when the boot-time re-arm of the persisted plan
  fails. Install the most minimal default-deny that can still be trusted: loopback + DHCP/ARP/ND only, posture `Blocking`, no relays, no
  LAN, no engine exemption, no TUN permit, independent of any plan or state file. Same fixed names as the normal ruleset (so `restore`,
  `disarm` and the next `arm_protection` replace it atomically). The default arms `backend::emergency_plan(name)` (a plan that exempts
  nobody); Linux overrides it with a dedicated script (`ruleset::emergency_script`, rule tag `cirq:emergency`).
* `NetBackend::open_tun(ctx)` (default `Unsupported`): hand the prepared TUN out of the helper: `TunEndpoint::Fd` (unix descriptor,
  delivered over `SCM_RIGHTS`) or `TunEndpoint::Port` (Windows: packet port served over the authenticated data pipe). Must refuse when
  no TUN is prepared. The backend keeps its own copy only where the platform needs it (macOS: `teardown` closes it).
* `OpCtx::record(kind, detail)`: log a NON-PROCESS effect (netlink/FFI call, file write) as `~ <kind> <detail>` next to the command lines,
  in dry-run AND real runs, so the plan/audit trail is complete (the Windows backend uses it for WFP/Wintun/IP Helper effects).
* `backend_for_state(platform, state_dir)` / `platform_backend_with_state(dir)`: the backend and the engine's plan store agree on the state dir.
* macOS: `tun_name` must be `utun<N>` (checked by `validate::validate_tun_name_for("macos", ..)` in the engine; bare `utun` is refused: it
  is a pf interface group that would permit every utun device). `validate::sample_plan_for(Platform::MacOs)` gives `utun9`.

**Contract additions**

* `BackendPolicy { engine_egress: any|relays_only, lan_scope: ranges|on_link }` (`backend_for_policy`, `platform_backend_with_policy`): install-time
  settings from `netd.json`, never from the controller's plan. `relays_only`: the engine identity reaches ONLY the plan's relay allow-list
  (Linux `meta skuid U ip daddr . tcp dport @relays4 accept`; macOS pf `... to <relay> port N user U`; Windows one app+ip:port filter per
  relay); in every mode the relay allow-list rules are evaluated BEFORE the engine's blanket permit (Windows: group weight 13 vs 12).
  `on_link`: Linux measures the main table's connected routes and exempts only those inside `lan_ranges` (+ link-scoped multicast/link-local);
  macOS and Windows return `Unsupported` for `on_link` (no connected-route measurement there; they refuse rather than silently widen).
* `NetBackend::quick_posture(ctx)` (default `status().posture`): the cheapest liveness check, used once per second by the helper (Linux: one
  `nft -j list table`). The engine's `fast_check()` turns a vanished kill switch into a re-arm in `Blocking` plus a `drift` audit record.
* Rule-order invariants every backend must keep (tested per backend): DNS (53/853) is dropped before ANY LAN permit and spares only the TUN
  (`oifname != @tun_ifname` on Linux, `pass ... on <tun>` before the drop on macOS, group weight 11 > 10 > 9 on Windows); the DHCP permit is
  bound to the DHCP ports AND to 255.255.255.255 (v4) / ff02::1:2 (v6); a Linux TUN is created root-owned (no `user`) and only interfaces
  recorded by us (marker in the root-owned state dir, or the `tun_ifname` set of our own table) are ever deleted; Linux `tun_name` must start
  with `cirquora`.

## Rules that apply to every backend

1. **No shell, ever.** All effects go through `OpCtx::run(Cmd)` / `OpCtx::probe(Cmd)` (argument arrays). Scripts for
   `nft -f -` / `pfctl -f -` go to stdin via `Cmd::with_stdin`. Interpolate only validated plan fields
   (`validate.rs`: interface names `[A-Za-z][A-Za-z0-9_.-]{0,14}`, CIDRs, IPs, ports, absolute paths without shell metacharacters).
   Tools are found only in root-owned system dirs (`exec::TOOL_DIRS`), never via `$PATH`.
2. **Idempotent.** Run twice = same OS state; `OpOutcome.changed` is false when nothing changed.
   A half-applied earlier call (crash) must converge when repeated.
3. **Dry-run.** When `ctx.is_dry_run()`: change nothing, do not parse output (`CmdOutput.dry_run == true`), still call
   `ctx.run` for every command you WOULD run, in order, so the recorded log is the plan. `verify` returns
   `ProtectionReport::unmeasured()`, `status` returns `measured:false`.
4. **Atomic rule changes.** Replace the ruleset in one transaction (nft `-f` with `flush`+`add` in one file; pf anchor load;
   WFP transaction). Never an instant with a half set. If impossible: install the deny first.
5. **Stateless naming.** Everything created has a fixed Cirquora name so `restore` works with no state and no daemon:
   nft table `inet cirquora`; pf anchor `com.cirquora`; WFP provider/sublayer GUIDs fixed in code; interface name from
   the plan but always matched by prefix `cirquora`/`utun` created by us (recorded in a root-owned marker file
   `<state_dir>/tun.name`).
6. **Persistence.** Kill-switch rules survive helper/daemon crashes (kernel state) and reboot (boot persistence:
   Linux `cirquora-netd --reapply-only` systemd unit ordered `Before=network-pre.target`; macOS launchd daemon at load;
   Windows persistent WFP filters / service start type auto). The helper re-arms the persisted plan in posture `Blocking`.
7. **Link necessities are always permitted** (not in the plan): loopback; DHCPv4/DHCPv6 client traffic; ARP/NDP; and
   for ipv6 `Route` the ICMPv6 needed for ND. Everything else not listed below is dropped by default.

## Operations, in the order the Engine calls them

Connect: `arm_protection` -> `prepare` -> `verify` -> (Tor ready) `unblock`.
Disconnect: `block` -> `teardown` -> `disarm`. Emergency: `restore` (any time, any state).

| Operation | Must do | Must NOT do |
|---|---|---|
| `capabilities` | Preflight: root/Administrator, tools present (`nft`+`ip` / `pfctl`+`route`+`ifconfig`+`networksetup` / WFP+Wintun), kernel features. Return `Unsupported`/`Permission` with an actionable message. | Change anything. |
| `arm_protection(plan)` | Install default-deny ruleset atomically. Permit: loopback; link necessities; own egress (`plan.identity`: Linux `meta skuid`/`skgid`, macOS pf `user`, Windows WFP app id from `app_path`); every `relay_allowlist` ip:port (TCP); `lan_ranges` when `lan_exempt` (all protocols); TUN interface `tun_name` **only if `plan.permit_tunnel`**. Drop: UDP, all other TCP, DNS (53, DoT 853) to anything but the TUN, IPv6 when policy `Block`. Count dropped UDP (counter for `blocked_udp_packets`). Persist for boot. Posture afterwards: `Blocking` (or `Armed` when `permit_tunnel`). Reject a plan missing what the OS needs (e.g. Linux needs `uid` or `gid` unless relays cover all egress) with `Invalid`. | Touch interfaces, routes, DNS. |
| `update_relay_allowlist` | Replace only the relay permit set, atomically; keep posture. Error if not armed. | Rebuild other rules non-atomically. |
| `block` / `unblock` | Remove / add the TUN permit only (single atomic change). Error if not armed. | Touch relay/LAN/identity permits. |
| `prepare(plan)` | Create (or adopt) TUN `tun_name`, set `tun_addr_v4`/`tun_addr_v6`, `mtu`; add routes so that the default route (v4 and, if `ipv6 == Route`, v6) goes into the TUN **with exceptions that keep Tor's own egress out of the TUN** (relay routes via the original gateway / policy routing by uid / pf `route-to`); when `dns_redirect`: set the system resolver(s) to `dns_server` and remember the previous ones in `<state_dir>` (root-owned) for `teardown`; `ipv6 == Block`: disable v6 on the physical interfaces or drop (kill switch already drops). Sub-steps order: TUN, addresses, exception routes, default route, DNS. | Alter firewall rules. |
| `teardown` | Reverse of `prepare`: DNS (restore the saved resolvers), routes, TUN. Tolerate already-missing pieces. | Alter firewall rules (the kill switch stays exactly as it is). |
| `disarm` | Remove the ruleset and its boot persistence. | Leave partial rules. |
| `emergency_block` | See "Contract additions". Never reads the persisted plan. | Apply any relay/LAN/identity permit. |
| `restore` | Stateless emergency: find and remove by name every Cirquora rule/anchor/filter, route, TUN device, resolver override, boot persistence. Collect errors in `RestoreReport.errors` and continue; list each removed object in `removed`; `already_clean = true` and no error when nothing existed. Must work with no helper state. | Fail because something is already gone. |
| `verify` | MEASURE: dump the real rules (`nft list table inet cirquora`, `pfctl -a com.cirquora -sr` + `pfctl -si`, WFP filter enumeration) and check each fact below. | Infer from "what we asked for". |
| `status` | Cheap measured `NetStatus` (posture, tun present, routes present, dns overridden, relay rule count). | Deep checks. |

## What "measured" means (`ProtectionReport`)

Every field comes from reading the OS after the operation:

* `rules_present`: our table/anchor/filters exist in the kernel. `rules_active`: they are in effect (nft chains hooked
  with policy drop; `pfctl -si` shows `Status: Enabled` and the anchor is referenced by the main ruleset; WFP filters
  enabled in the engine).
* `default_deny`: the default-drop rule itself is present. `udp_blocked`, `ipv6_blocked`: the corresponding drop rules.
* `posture`: `Armed` iff the TUN permit rule is present, `Blocking` if rules exist without it, else `Disarmed`.
* `tun_up`: the interface exists, is up, has the planned addresses. `routes_ok`: the routing table shows the planned
  default route(s) via the TUN **and** the exception routes. `dns_ok`: resolver configuration points at `dns_server`.
* `relay_rules`: number of relay permit entries counted in the dump. `blocked_udp_packets`: rule counter or `None`.
* `leaks`: anything contradicting the plan: a permit rule not in the plan, a route bypassing the TUN, a resolver other than
  `dns_server`, IPv6 default route present while blocked. Empty = none found.
* Fields not applicable (no tunnel prepared) are `false`; the Engine's `Expectation` decides what is required.
* A report is only valid with `measured: true`; the Engine treats `measured:false` or any failed expectation as a failed
  step and rolls back to the safe side (kill switch stays, posture `Blocking`).

## Operations added by C1 (engine/server level, not per-backend)

* `reconcile` (`Request::Reconcile`, also the helper's periodic loop `reconcile_secs`): measure; if the kill switch vanished and a plan is
  persisted, re-arm it in `Blocking` (never `Armed`); if the tunnel part drifted (routes/DNS, gateway or interface change, wake) re-run
  `prepare` with the last plan (idempotent); report `tun_recreated` so the daemon hands the TUN over again.
* `tun_handoff` (`Request::TunHandoff`): see `src/tunfd.rs` and `src/datapipe.rs`.

## Dry-run command format

Each command is recorded by `OpCtx` through `Cmd::render()` and returned in `OpReport.commands` / `RestoreReport.commands`:

```
+ <program> <arg> <arg> ...        one line per command; args single-quoted only when they contain characters
                                   outside [A-Za-z0-9_@%+=:,./-]; embedded ' becomes '\''
| <script line>                    one line per line of the stdin script, directly after its command
```

Example:

```
+ nft -f -
| add table inet cirquora
| add chain inet cirquora out { type filter hook output priority 0 ; policy drop ; }
+ ip route add 203.0.113.7/32 via 192.0.2.1
```

The text is for humans and golden tests only; it is never executed through a shell. Write golden tests with
`ScriptedRunner` / `OpCtx::dry_run()` and run them on any host (all three backends compile everywhere).
`cirquora-restore --dry-run --platform linux|macos|windows` prints a platform's restore plan on any machine.

## Verification vocabulary (for reports and docs)

"verified by running" (a real container/VM run with packet capture) and "verified by reasoning/review" must be reported
separately. macOS: compile + unit + dry-run + review only. Windows: compile (`cargo xwin`) + review only. Real network
changes only in a Linux container (`--cap-add NET_ADMIN --device /dev/net/tun`, own network namespace); never on a
developer machine.

## Helper process requirements the backends can rely on

The helper (`src/server.rs`) validates every field, enforces the order through `Engine`, runs one operation at a time, and
persists the (secret-free) `ProtectionPlan` to `<state_dir>/protection.json` before arming (format/epoch/helper-build metadata, see `store.rs`;
older helpers and rolled-back copies are refused). Backends do not need to
authenticate callers or re-validate syntax, but must reject plans lacking OS-specific required fields.
