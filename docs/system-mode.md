# Whole-system mode (user guide)

Whole-system mode sends **all TCP traffic of this computer** through Tor, answers DNS through Tor, and, with the
**IP exposure protection** switched on, blocks the network instead of ever falling back to a direct connection.
It sits next to the older **proxy pool** mode (local proxy endpoints that applications opt in to).

Design: [system-mode-architecture.md](system-mode-architecture.md).
What can still leak: [system-mode-threat-model.md](system-mode-threat-model.md). Installing the helper:
[system-mode-install.md](system-mode-install.md).

## Contents

- [Status: what is verified and what is not](#status-what-is-verified-and-what-is-not)
- [How it works](#how-it-works)
- [Enabling it](#enabling-it)
- [IP exposure protection explained](#ip-exposure-protection-explained)
- [Lanes](#lanes)
- [Settings](#settings)
- [Command line and API](#command-line-and-api)
- [Limits: what it does not protect](#limits-what-it-does-not-protect)
- [Troubleshooting](#troubleshooting)
- [Recovery: getting the network back](#recovery-getting-the-network-back)

## Status: what is verified and what is not

| Part | Verified by running | Not verified |
|---|---|---|
| Daemon, IPC, CLI integration (connect, lanes, statistics with `lane:N` sources, blocked/recovery, restore, settings validation, `helper_missing`, shutdown, auto-connect) | Yes: daemon tests with the **mock** helper backend, an in-memory TUN and a mock Tor engine (no real network change) | - |
| Live Tor (Arti) through the orchestrator with the mock helper and an in-memory TUN | Yes, one gentle run (see the development notes) | A long soak |
| Linux firewall/routing/DNS (nftables, policy routing) | Yes, in a container lab (see [system-mode-linux.md](system-mode-linux.md)) | Packet-capture proof for every leak path; boot/update races |
| macOS (pf, utun, `networksetup`) and Windows (WFP, Wintun) backends | Compiled, dry-run and unit tests only | **Never run against a real system**. Do not rely on them yet |
| Handing the TUN device from the helper to the daemon | Yes (unix): daemon tests use the real `NetdClient` over a real unix socket against the helper server with the mock backend: the descriptor arrives as `SCM_RIGHTS`, is adopted, and is taken again after the helper re-created the TUN | A daemon with the real privileged helper on a real machine (never run); the Windows data-pipe provider (`HelperPipeProvider`) compiles but was never run |

One live run (RUN, 2026-12-04): the real Arti engine on the public Tor network, the netd **mock** helper (no firewall, route or DNS
change on the machine), an in-memory TUN, the `cirquora` CLI against the in-process daemon
(`cargo run -p cirquora-daemon --example live_system_cli`). Eight lanes were all alive about 16 s after the connect command, the
state went `degraded (2/8)` then `connected`, one HTTP request fetched through TUN -> stack -> lane -> Tor answered `HTTP/1.1 200 OK`,
the mock helper was clean after `disconnect`. Output of the CLI at the end of the run (exit IPs are real Tor exits):

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Flows:        0 active
Traffic:      in 888 B, out 56 B
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
3     healthy  203.55.81.1      FR  2324 ms  0      0 B    0 B   16s     -
4     healthy  204.8.96.168     US  3005 ms  0      0 B    0 B   16s     -
5     healthy  193.218.118.128  UA  3460 ms  0      0 B    0 B   12s     -
6     healthy  171.25.193.132   SE  4768 ms  0      0 B    0 B   15s     -
7     healthy  45.66.35.40      NL  1671 ms  0      0 B    0 B   14s     -
```

"Supported" means a test report proves it. At the time of writing no platform is proven for daily use. Treat whole-system
mode as **experimental**.

## How it works

```
 applications ──TCP──▶ TUN device ──▶ userspace TCP stack ──▶ lane (one of 8-22 Tor identities) ──▶ Tor ──▶ exit
      │                                   │
      └──DNS (port 53)─────────────────▶ answered by Cirquora through Tor (the exit resolves names)
```

* The **daemon** runs without administrator rights. Every network change (firewall rules, TUN, routes, resolver)
  is made by the small privileged **helper** `cirquora-netd`, the only process that can. The daemon reaches it on
  a local socket (default `/run/cirquora-netd/netd.sock` on Linux, `/var/run/cirquora-netd/netd.sock` on macOS,
  `\\.\pipe\cirquora-netd` on Windows; override with the environment variable `CIRQUORA_NETD_SOCKET`).
* **Order is an invariant**: the blocking rules are installed first, then the TUN and routes, and only then
  does traffic flow through Tor. Disconnect is the reverse. There is no moment in between when direct traffic is
  allowed.
* UDP cannot be carried by Tor and is blocked (the counter "Blocked UDP" in the status shows how much). IPv6 is
  blocked by default.
* The exit sees names, not IP addresses: when an application resolved a name through Cirquora, the connection is
  made to the **name** at the exit.

## Enabling it

1. **Install the helper once** (needs administrator rights; the app explains this on the first connect). See
   [system-mode-install.md](system-mode-install.md). Without it every system command fails with the error
   `helper_missing` and **nothing is changed**.
2. Start the daemon (`cirquora-daemon`, or the desktop app which embeds it).
3. Connect:

   ```console
   $ cirquora system connect              # whole-system, 12 lanes (or the saved count), protection ON
   $ cirquora system connect --lanes 16
   $ cirquora system status
   ```

   `connect` returns when the rules and the TUN are installed **and measured**, then waits for the lanes. The home
   screen of the desktop app does the same with its one big button.
4. Optional: `auto_connect` (setting `system.auto_connect`) restores whole-system mode when the daemon starts if
   whole-system was the last mode you connected.

The saved mode (`system.mode`) is the last mode you connected (the desktop button and `auto_connect` reuse it; the IPC command `system_connect` without a mode does too); `cirquora system connect --mode proxy-pool` starts the
engine and all configured proxy endpoints instead (no helper needed).

## IP exposure protection explained

The protection is a **kill switch** in the operating system's firewall. While whole-system mode is on and the
protection is **on** (the default):

* the only traffic allowed to leave the machine directly is loopback, the TUN device, the local network (if
  `lan_exempt`), and Cirquora's own connections to Tor relays;
* when Tor is not usable (starting up, crashed, all lanes dead) the helper **blocks the tunnel too**. Your applications
  then simply have no network ("Blocked"). That is the protection working, not a bug. Your real IP address is not
  shown to anyone;
* the state is **measured** from the real rules, never assumed. If the rules cannot be installed or verified, connecting
  fails and does not claim success;
* the rules live in the operating system kernel. They **survive a crash of the app, the daemon or the helper**, and (by
  design) a normal daemon shutdown while connected: the machine stays blocked until you connect again, disconnect, or
  run `cirquora system restore`. The daemon logs this when it stops and the status shows protection `blocking`.

With the protection **off**: Tor failures do not block anything; you see a warning, and after a grace period the tunnel
is taken down so direct traffic works. **Your real IP address is then exposed whenever Tor is down.** Turning it off
always needs an explicit confirmation (`--yes` on the CLI, a dialog in the app), and it is refused while the network is
blocked because Tor is unhealthy (restore the network instead).

Changes while connected apply without a gap: switching protection on arms the rules first; switching it off removes
them with the tunnel still carrying traffic.

## Lanes

A **lane** is a permanent Tor identity of this mode: its own circuits and, as far as Tor allows, its own exit IP. You choose
**8 to 22** lanes (default 12); values outside the range are rejected everywhere (settings, IPC, CLI, UI). New TCP
connections are spread over the live lanes (`sticky`: the same destination keeps the same lane; or `round_robin`). A dead
lane is replaced with a new identity with an exponential pause. Lanes are watched by active probes; every field shown
(exit IP, country, latency) is measured.

State: **Connected** = all lanes alive, **Degraded** = some alive, **Blocked** = none alive (the protection blocks).
`cirquora system refresh [lane...]` ("New IP") gives chosen or all lanes a new identity; two lanes can still end up with
the same exit IP, which is flagged `DUP` (Tor decides exits; uniqueness is best effort).

## Settings

`cirquora config get system` / `cirquora config set system.<field> <value>` (or the Settings screen). Imported profiles
never change them.

| Field | Default | Meaning |
|---|---|---|
| `mode` | `proxy_pool` | Last chosen mode |
| `ip_protection` | `true` | The kill switch |
| `lanes` | 12 | 8-22 |
| `dispatch` | `sticky` | `sticky` or `round_robin` |
| `lane_rotation_secs` | none | Replace each lane's identity this often (at least 60) |
| `lan_exempt` | `true` | Private ranges bypass Tor and the block |
| `ipv6` | `block` | `block` or `route` |
| `udp` | `block` | Only `block` |
| `exit_countries` | empty | Allow list of exit countries for every lane |
| `auto_connect` | `false` | Connect at daemon start |

Applied **live** while connected: `lanes`, `dispatch`, `lane_rotation_secs` (a new pool is started and swapped in once it
serves; no gap). Applied at the **next connect**: `ipv6`, `udp`, `lan_exempt`, `exit_countries`. `ip_protection` changes
through `system protection on|off` (settings edits that would switch it off while connected are refused).

### Other network use of the daemon

Everything else the daemon does on the network goes through Tor in this mode too. The one exception is the GeoIP database
update when you set `geoip_update_via` to `direct` yourself: that would connect **directly** (the helper permits the daemon's own
traffic) and show your real IP to the GeoIP host. With the protection **on** the daemon therefore **refuses**: `connect` fails with
`direct_egress_feature` (nothing is installed), changing the setting while connected shows the same error in the status, and the
updater's own dial is refused. With the protection **off** it only warns in the activity log on every connect and every such
update. Leave it at the default `tor`.

### Tor engines with an incomplete relay list (C Tor)

The kill switch permits Tor's own connections by process identity and by a list of relay addresses that the engine announces
([relay-allowlist.md](relay-allowlist.md)). The Arti engine announces every address before dialing it (exact list). The C Tor engine
cannot: its list is best effort. With the protection on, a connect with such an engine is **refused** (`relay_list_incomplete`).
`cirquora system connect --accept-incomplete-relay-list` (or `accept_incomplete_relay_list` in the IPC command
`system_connect`) accepts it for that one connect: **this weakens the kill switch** (Tor's connections to relays missing from
the list are blocked by the firewall, so availability suffers; where the platform cannot match the engine by identity the permit is
destination-only). It is never saved and logged as a warning; `auto_connect` never uses it.

## Command line and API

```console
cirquora system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]
cirquora system disconnect [--restore-network]
cirquora system status [--json]
cirquora system lanes [--json]
cirquora system refresh [<lane-id>...]
cirquora system restore [--dry-run] [--platform linux|macos|windows] [--yes]
cirquora system protection on|off [--yes]
```

Full reference: [cli.md](cli.md#cirquora-system). Local IPC commands: `system_status`, `system_connect{mode?, accept_incomplete_relay_list?}`,
`system_disconnect{restore_network?}`, `system_restore`, `system_set_protection{enabled, confirmed?}`,
`system_refresh_lanes{ids?}`; events (topic `system`): `system` (full `SystemStatus`, at most 4 per second) and
`system_blocked`. Error codes: `helper_missing`, `protection_unavailable`, `confirmation_required`, `wrong_state`,
`netd_failed`, `unsupported`, `relay_list_incomplete`, `direct_egress_feature`, plus the usual `invalid_config`. The optional loopback HTTP API has one read-only route,
`GET /v1/system/status` ([api.md](api.md)); connecting and the protection switch are deliberately not exposed over HTTP.

### TUN hand-over and drift

The helper creates the TUN interface (`prepare`); the daemon then receives the packet device from the helper with the netd
request `tun_handoff` (unix: the file descriptor travels as `SCM_RIGHTS` on a dedicated connection, `Utun` framing on macOS and
`Raw` on Linux; `HelperFdSource` in `crates/cirquora-daemon/src/system.rs`). On Windows the helper keeps the Wintun session and
offers an authenticated data pipe; the daemon adopts it with `HelperPipeProvider` (`into_pipe`, compile-checked only, never run on
Windows). The in-memory tests replace it with a `MemTun`; a daemon test also drives the real client over a real unix socket against
the helper server (mock backend).

The descriptor is requested again whenever the helper reports a re-created TUN: the controller runs the helper's `reconcile`
periodically (`Timing::reconcile_interval`, 30 s), after a wake from sleep (wall clock jump) and on
`Manager::system_network_changed()` (for a platform network watcher, such as the desktop shell), repairs routes, DNS and the kill
switch, and after `tun_recreated` it stops the stack and takes a fresh descriptor. The helper additionally runs its own
loop (`reconcile_secs` in `netd.json`, written by the installers as 10 s, with `engine_uids` pinning the engine account). On macOS
the daemon names the device `utun9` in its plan (the kernel names utun devices; the helper refuses a bare `utun`). A runtime
protection switch is remembered by the helper, so a later repair works with protection off as well.

## Limits: what it does not protect

Short version; the full list is in [system-mode-threat-model.md](system-mode-threat-model.md#9-honest-limits-what-whole-system-mode-does-not-do).

* **It is not Tor Browser.** Applications keep their fingerprints (user agent, fonts, canvas, TLS, timezone, language).
  WebRTC can still reveal local interface addresses to a page. Logged-in accounts and cookies identify you whatever the IP.
* **Exit relays see destinations and unencrypted traffic.** Use HTTPS or other end-to-end encryption.
* **Traffic correlation** by an adversary watching both ends is not defended; more lanes do not change that.
* **UDP does not work** (QUIC/HTTP3, VoIP, games, NTP off-LAN) and **IPv6 is blocked** by default. Services that block Tor
  exits block you.
* **Not protected:** bridged virtual machines, other devices (phones tethered to this computer, the router), and anything
  that does not use this computer's packet path. A local administrator or a process running as the engine's account
  can bypass the protection.
* Your provider can see that you use Tor (bridges help but do not hide it entirely).

## Troubleshooting

| Symptom | Cause and action |
|---|---|
| `helper_missing` / exit code 11 | The network helper is not installed or not running, or the socket path differs. Install it ([system-mode-install.md](system-mode-install.md)) or set `CIRQUORA_NETD_SOCKET`. Nothing was changed. |
| `relay_list_incomplete` | The engine (C Tor) cannot list every relay it dials and the protection is on. Use the Arti engine, or accept the weaker permit for one connect with `--accept-incomplete-relay-list`. |
| `direct_egress_feature` | A setting would send the daemon's own traffic around Tor (`geoip_update_via=direct`). Set it back to `tor`, or switch the protection off. Nothing was changed. |
| `protection_unavailable` / exit 12 | The helper cannot install or verify the kill switch here (permissions, missing `nft`/`pfctl`, unsupported platform). Connecting is refused on purpose; the message names the cause. |
| `tun: ...` error at connect | The TUN device could not be received from the helper (descriptor hand-over failed). The network stays blocked when protection is on; run `cirquora system restore` or fix the helper and connect again. |
| Status `BLOCKED`, applications have no network | Tor is not usable (no live lane). This is the protection. Wait for recovery (a few seconds of stable Tor), try `cirquora system refresh`, check `cirquora logs --component system`. A changed network (new Wi-Fi) can take a moment. |
| Status stays `connecting (0/N lanes up)` | The Tor client is bootstrapping or has no network. Blocked networks may need bridges (not covered by this mode yet). |
| `wrong_state` / exit 13 | The command does not fit the state (connect while connected, refresh while disconnected, switching the protection while it is changing). |
| Cannot stop the Tor client | `engine stop` is refused while whole-system mode is connected: `cirquora system disconnect` first. |
| No internet after the daemon was stopped | By design: with the protection on, a normal shutdown leaves the kill switch in place. Start the daemon and connect, or `cirquora system restore`. |
| LAN printer/NAS unreachable | `system.lan_exempt` is off, or the device is outside the private ranges. |
| A VPN is running | Do not combine two tunnel products; see threat model V8. |

Logs: `cirquora logs --component system`; with the daemon in the foreground set `RUST_LOG=debug`.

## Recovery: getting the network back

In order of preference:

1. `cirquora system disconnect` (the normal way; reverse order, safe).
2. `cirquora system restore` (emergency): removes every Cirquora rule, route, TUN device and DNS override. Safe to run at any
   time, repeatedly. **Your real IP is exposed to all applications afterwards.** It asks for confirmation (`--yes` to skip).
   It works **without the daemon**: when the daemon does not answer, the command runs the same code as the standalone tool
   `cirquora-restore` directly and says so (it then needs administrator rights). `--dry-run` prints what would be removed and
   changes nothing, without contacting anything (`--platform` shows another platform's commands).
3. The standalone `cirquora-restore` binary (no daemon, no helper state needed; see [system-mode-install.md](system-mode-install.md#5-the-emergency-binary-cirquora-restore)).
4. The desktop app: the **Restore network** button in the blocked banner and the tray menu.
5. Last resort, if the machine cannot start the tool at all: the safe-mode notes in `RESTORE.txt` shipped with the restore
   binary.

Uninstalling the app and the helper also removes all rules, routes and drivers.
