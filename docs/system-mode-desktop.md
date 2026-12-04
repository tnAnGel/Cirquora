# Whole-system mode in the desktop app

Scope: the Tauri shell (`apps/desktop/src-tauri`) and the Home screen for whole-system mode.
The daemon, IPC and helper are described in [system-mode.md](system-mode.md), [system-mode-architecture.md](system-mode-architecture.md) and
[system-mode-install.md](system-mode-install.md). Vocabulary: **RUN** = executed here, **REASONED** = reviewed, not run on that platform.

## 1. Commands (Tauri, snake_case, same names as the IPC)

| Command | Arguments | Result | Notes |
|---|---|---|---|
| `system_status` | none | `SystemStatus` | measured, never invents a success |
| `system_connect` | `mode?` (`whole_system` or `proxy_pool`) | `SystemStatus` | first Connect without a helper: `helper_missing`, nothing changed |
| `system_disconnect` | `restore_network?` | `SystemStatus` | |
| `system_restore` | none | `SystemStatus` | daemon first; if it or its helper is unreachable (`helper_missing`, `ipc`, `unsupported`) the elevated `cirquora-restore --yes`; a partial restore is the error `restore_incomplete`, never a success |
| `system_set_protection` | `enabled`, `confirmed?` | `SystemStatus` | OFF without `confirmed: true` is `confirmation_required`; the UI sends it after its confirmation dialog |
| `system_refresh_lanes` | `ids?` (0..=22, at most 22, deduplicated) | `SystemStatus` | empty = all lanes |
| `system_settings_get` / `system_settings_set` | `settings` | `SystemSettings` | replaces only the `system` block of `AppSettings` |
| `system_helper_status` | none | `HelperStatus` | installed, reachable (`hello`), protocol, installer usable |
| `system_install_helper` / `system_uninstall_helper` | none | `HelperStatus` | see section 3 |

Both backends are covered by one implementation over the IPC `Command` vocabulary: **Embedded** (the manager runs in the app process) and
**Remote** (a daemon over local IPC). **Whole-system mode never runs in the app's own process**: the embedded manager, and a daemon
started by the user, answer `system_connect` for `whole_system` with the error `requires_service` ("Whole-system mode needs the background
service", nothing changed, saved mode untouched); the proxy pool keeps working embedded. When the installed background service answers, the
shell sends the `system_*` commands to it (`SplitBackend`, section 8). Error codes pass through unchanged as `{ code, message }`: `helper_missing`, `protection_unavailable`,
`confirmation_required`, `wrong_state`, `requires_service`, `invalid_config` (bad arguments, rejected in the shell before any backend call: unknown mode, lane ids,
lanes outside 8-22, rotation below 60 s, more than 64 exit countries). The generic `set_settings` applies the same system validation.
`AppSettings.system` round-trips through `get_settings`/`set_settings`; an imported profile never changes it (storage `deny!(system)`).

ACL: every command has its own `allow-<command>` permission (`build.rs` list, `capabilities/main.json`, `generate_handler!`; `tests/acl_sync.rs`
keeps the three in step). The webview gets nothing else: no fs, shell, http, dialog or opener permission.

## 2. Events

| Event | Payload | Rate |
|---|---|---|
| `cirquora://system` | full `SystemStatus` | coalesced, latest wins, at most 4 per second; re-emitted after a lag or a daemon reconnect |
| `cirquora://system-blocked` | `{ since_ms, reason, network_blocked: true }` | not coalesced; sent only when the network really is blocked (protection off + Tor down is a status warning and a notification, not this event) |
| `cirquora://helper-install` | `{ op: install/uninstall/restore, phase: verifying/authorizing/waiting/done/failed, message, code }` | per phase |
| `cirquora://tray-action` | `{ action: confirm_protection_off / install_helper / quit_warning }` | when the tray needs the window |

The Remote backend subscribes to the `system` topic (an older daemon without it is tolerated). The forwarder also feeds a `watch` channel with the
latest status; the tray and the quit rule read it.

## 3. Helper installation ("Install helper")

The Home screen shows the install dialog on `helper_missing` (and when the tray asks). **Install helper and connect** calls `system_install_helper`;
only on success does it connect again. Cancelling the OS prompt is the code `elevation_cancelled` and changes nothing.

Safety rules of the shell (`src/helper.rs`):

0. **Nothing is elevated from the bundle in place** (TOCTOU on Windows and its Unix counterpart). Items 2 and 3 are checks that run before the
   prompt; what is elevated is a CONSTANT stager embedded in the executable (`stage-unix.sh`, `stage-windows.ps1`, `include_str!`), never a bundle file.
   Unix: `pkexec /bin/sh -c <stager> cirquora-stage <stage-base> <bundle> <user> <install|uninstall> <script> <bin|-> HASH:REL...` (macOS: the same
   through `osascript` with `quoted form of`). The root process copies every listed file into a fresh root-only directory
   (`mktemp -d`, `/run` or `/var/run`), refusing links (`[ -L ]`, `cp -P`, regular-file check after the copy), verifies the SHA-256 of the COPY
   against the hashes baked into the executable, runs the installer from the copy and removes it. A file swapped after the app's check changes
   nothing or aborts with exit 67; unit tests run the stager unprivileged (tamper, symlink, hostile arguments, uninstall). Windows: an elevated
   `powershell -EncodedCommand` = data literals (restricted alphabet) + the constant stager: refuses unless the bundle is under Program Files and the
   DACL of every component is admin-only, copies into a new directory under Program Files (admin-only by inheritance, verified), hash-checks the copy,
   runs `install.ps1 -BinDir <copy>`. **Per-user installs cannot install the helper** (`installer_required`: "reinstall for all users"; the Home
   dialog shows it from `needs_machine_install`).
1. The commands take **no arguments**. The installer is a file inside the app bundle (`<resources>/system/...`), chosen by the OS and a constant name.
2. Before elevating, each bundled file is verified: plain relative path (no `..`, no separators of the other OS), no symlinks anywhere on the path,
   regular file, not group/other-writable, and its **SHA-256 equals the hash baked into the executable by `build.rs`** (from `helper-files.json`).
   The trust anchor is the signed executable, not a manifest next to the files. A mismatch is `installer_tampered`; nothing is elevated.
3. In release builds on Unix every file and directory must also be **owned by root**, and so must every directory ABOVE the bundle up to `/`, none
   group/other-writable (macOS: root:admin 0775 such as `/Applications` is accepted): `installer_required` ("install Cirquora from the system package
   or the signed installer"). Debug builds skip this so a developer bundle can be tested. The five helper binaries are required for an install
   (`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`, `cirquora-svc-check`).
4. Elevation is an argument array, never a shell string built from data (the stager text is a constant, the values are argv items):
   - Linux: `/usr/bin/pkexec /bin/sh -c <stager> ...` as in item 0 (the user name comes from `/usr/bin/id -un`, validated).
   - macOS: `/usr/bin/osascript` with a constant AppleScript that applies `quoted form of` to every argv item (`do shell script ... with administrator privileges`).
     This is the unsigned/developer path; production should use SMAppService (see 3.1).
   - Windows: PowerShell `Start-Process -Verb RunAs -Wait` (UAC via ShellExecute `runas`) of the bundled `install.ps1`; values are restricted to a
     conservative alphabet before they are quoted (no quotes, `$`, backtick, `;`, `&`, `|`, `%`, newlines).
5. After the script returns 0 the shell waits (15 s) until the helper answers `hello`; an installer that "succeeded" while nothing answers is an error.
6. One operation at a time (`wrong_state` otherwise). Exit mapping: pkexec 126/127, osascript "User canceled (-128)" and the UAC "canceled by the
   user" message become `elevation_cancelled`; everything else is `helper_install_failed` with the last lines of output.

`system_uninstall_helper` runs the bundled uninstall script the same way (`--yes`; the script restores the network first and stops if that fails).
`system_helper_status` reports `installer_ready` and `installer_problem` (`installer_missing`, `installer_required`, `installer_tampered`) without
elevating anything; the dialog disables the install button and explains why. It also reports `service_installed` (a trusted root-owned `service.json`),
`service_reachable` (the service's IPC socket answers, server uid pinned) and, on Windows, `needs_machine_install`.

### 3.1 macOS and the signed installer (REASONED)

The Developer ID path is SMAppService: the signed app registers `dev.cirquora.netd.smappservice.plist` (see system-mode-install.md section 3), the user
approves it in System Settings > Login Items. That needs signing and notarization and is **not implemented in the shell**. Until then a release app on
macOS can only use the osascript path when its bundle files are root-owned (for example installed by a package); otherwise it answers
`installer_required` with a clear message.

## 4. Packaging (Tauri resources)

`helper-files.json` lists, per OS, the installer scripts and units (paths relative to the repository root). The platform config files add exactly those as
`bundle.resources`, mapped to `system/<same path>` so that the scripts find `deploy/netd` by their own relative lookup:

| Platform conf | Bundled under `<resources>/system/` |
|---|---|
| `tauri.linux.conf.json` | `scripts/system/{install,uninstall,restore,update}-linux.sh`, `verify-clean.sh`, `lib.sh`; `deploy/netd/` units, sysusers, polkit policy, sudoers, example config, RESTORE.txt |
| `tauri.macos.conf.json` | `scripts/system/{install,uninstall,restore}-macos.sh`, `verify-clean.sh`, `lib.sh`; both plists, example config, RESTORE.txt |
| `tauri.windows.conf.json` | `scripts/system/windows/*.ps1` (not the `.bat` wrappers), example config, RESTORE.txt |

`tests/helper_bundle.rs` fails if `helper-files.json`, the three conf files and the repository drift apart. The base `tauri.conf.json` has no `resources`,
so existing bundling is unchanged and a platform never ships another platform's scripts.

**The helper binaries** (`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`, `cirquora-svc-check`; on Windows also `wintun.dll` +
`wintun.dll.sha256`) are staged by `scripts/system/stage-helper-bins.sh` (release builds, `--locked`; it only builds and copies) into
`apps/desktop/src-tauri/helper-bin/` (git-ignored). **`scripts/build.sh` does this automatically** for the desktop bundle (Linux, macOS incl. universal)
and passes `--config tauri.helper-bin.conf.json`, so every bundle it produces, a `--debug` one included, carries `system/bin/*`, the installer scripts and the
launchd/systemd units; `build.rs` hashes what is in `helper-bin/` and bakes the hashes into the executable. `build.bat` does the same on Windows when
`helper-bin\wintun.dll` and `.sha256` are already there (pinned: `scripts/system/wintun-pin.sh`); otherwise it builds without them and says so.
By hand: `scripts/system/stage-helper-bins.sh`, then `cargo tauri build --debug --bundles app --config tauri.helper-bin.conf.json` from `apps/desktop/src-tauri`
(Windows: `tauri.helper-bin.windows.conf.json`). Release builds of the helpers add roughly 30 MB to the bundle. Sign them first if you sign for distribution
(signing changes the bytes; the hash is taken from what is staged).

The button runs the install only: staged hash-checked copy, system accounts, binaries, launchd/systemd units. No firewall rule is applied by an install (the
helper re-arms only a plan persisted by an earlier Connect; a fresh install has none). Rules are applied on Connect.

A `cargo tauri dev` run has no bundle, so there the dialog says the installer is missing and shows the exact manual command (`system_helper_status` fields
`installer_detail` and `manual_command`); a failed install shows the installer's own output and the same command.

Release (non-debug) builds additionally require the bundle to be root-owned (rule 3 above), so the Install button works from a package that places the files
in root-owned locations; a drag-installed user-owned `.app` is refused with `installer_required` and the manual command. Debug bundles skip that check.

## 5. Tray

Items: Show/Hide, **Connect / Disconnect (whole system)**, **Protection on/off**, **Restore network**, Start/Stop all proxies, Quit. Labels, enabled state
and the tooltip follow the live status (`tray::model`, a pure function with tests):

- Connect appears while disconnected or failed; Disconnect while connecting/connected/degraded/blocked; the item is disabled while preparing or disconnecting.
- Protection shows "on - turn off..." or "off - turn on". **Turning off never acts from the tray**: the window comes forward and asks with the same
  confirmation dialog as the Home screen. Turning on needs none.
- **Restore network** is always enabled and acts at once (its label says it removes protection). It works without the daemon (section 1, `system_restore`).
- A Connect from the tray that hits `helper_missing` opens the Home screen's install dialog.

Native notifications (only when the notifications setting is on): "Network blocked - Tor unavailable" (or, with protection off, the honest "traffic is NOT
blocked" warning), "Reconnected" (blocked to connected/degraded), "Lane pool degraded" (connected to degraded). They fire on transitions, never on the
seeding re-sync.

## 6. Closing, quitting, start-up

- **Closing the window never disconnects system mode.** With protection armed the window hides to the tray even if "close to tray" is off (a notification says so).
  With no usable tray the first close is refused with the warning and the second one goes through.
- **Quit while protection is armed** (tray Quit, Cmd+Q, last window): the first attempt is refused with "Rules stay active until you disconnect or
  restore the network" (toast in the window plus a notification if enabled); the next attempt quits. The embedded manager stops its session but, with
  protection on, the kill switch stays in the kernel, so the machine stays blocked until you reconnect or restore.
- **Start-up.** The embedded backend runs the daemon's start-up step (`Manager::system_init`): it measures the kernel; rules left by a crash are adopted as
  `disconnected` + protection `blocking` (never dropped silently), then `auto_connect` is honoured. The shell then shows the window (even when started
  minimized), raises a notification, and the Home screen shows the blocked banner with **Retry** (connect) and **Restore network**. With a Remote daemon the
  daemon does the same and the shell sees it through the first status re-sync.

## 7a. Home screen: `requires_service`

A Connect in whole-system mode that comes back with `requires_service` opens the helper dialog in its **service** variant: title "Whole-system mode
needs the background service", the three explanations (what it does, why: the exempt program must not be you, how to remove) and the button
"Install background service" (Russian copy too). Installing runs the same `system_install_helper` command (which now installs the helper, the gateway and
the engine service); only on success is Connect retried. A `helper_missing` keeps the original "A privileged helper is needed" dialog. On a per-user
Windows install the dialog shows the "reinstall for all users" explanation and the button stays off.

## 8. Two daemons: the user's and the service (`SplitBackend`)

With the service installed (`/etc/cirquora/service.json` trusted and its socket answering, `CIRQUORA_SOCKET` not set) the shell wraps the main backend:
`system_*` commands go to the service over its pinned socket (`Remote::connect_service`: the directory and the peer must be the engine account);
`get_settings` takes the `system` block from the service and `set_settings` mirrors it there first (the service is authoritative, it may refuse);
everything else (proxies, groups, GeoIP, statistics) stays with the user's daemon. Service events about system mode are merged into the one event stream.
Before the steps that remove the kill switch (`system_disconnect`, `system_set_protection` off, `system_restore`) the shell asks the gateway for a grant
on the control socket (`cirquora_system::gateway::unix::request_grant`: the gateway uid is pinned, a failure stops the command before the service hears of
it, covered by `backend::split_tests`). `cirquora system ...` does the same. Limits: statistics of system-mode lanes are recorded in the service's own
database, so the desktop's Statistics screen (user daemon) does not show them; leftover rules adopted by the service at start are visible through its
status only, the user daemon cannot read the helper any more (it is not a peer); "Restore network" still works without the service through the elevated
`cirquora-restore`.

## 7. Verification status

| Item | Status |
|---|---|
| Command bodies over Embedded with the netd MOCK helper + in-memory TUN + mock engine: lifecycle, confirmation, restore, validation, settings round trip (lanes 8, 12, 22 ok; 0, 7, 23, 255 rejected), imported profile leaves `system` alone | RUN (`tests/system.rs`) |
| `helper_missing` flow (a socket that does not exist), restore fallback to the emergency tool (fake), quiet start-up without a helper | RUN |
| Leftover rules adopted at start-up as `blocking`, then restored | RUN (mock helper) |
| Event forwarder: 4 Hz coalescing, blocked events not coalesced, notifications on transitions and gated by the setting, re-sync on lag | RUN |
| Installer verification (traversal, wrong hash, symlinks, writable files, non-root owner, missing files), command builders (pkexec, osascript, PowerShell), exit-code mapping, one operation at a time, no elevation after a failed check | RUN (unit tests with fakes) |
| UI: install dialog flow, tray requests, leftover banner, `confirmed` argument, contract with the shell (`tests/ui_contract.rs` without any allow-list) | RUN |
| Debug macOS app (`cargo tauri build --debug --bundles app`, built; a variant with another identifier and the mock engine was launched with a temp data dir, temp sockets and no helper, then quit cleanly; env and temp files removed) | RUN for build, launch, bundle resources and clean quit; the Home screen was NOT driven (no GUI access was granted), the `helper_missing` flow is proven by `tests/system.rs` instead |
| Embedded manager answers `requires_service` (proxy pool still works, helper untouched, mode not saved, `system_init` quiet); a service-like manager still answers `helper_missing`; Home screen opens the service dialog on `requires_service` (en + ru); `SplitBackend` routing, grant-before-disconnect, fail-closed on a failed grant | RUN (`tests/system.rs`, `backend::split_tests`, UI `homeScreen.test.tsx`) |
| The constant Unix stager (tampered file after hashing -> exit 67 and nothing run, symlink -> 66, hostile arguments -> 64/65, runs from the copy, cleans up); Windows stager text decoded from `-EncodedCommand`, per-user refusal, ancestor-ownership rule | RUN (unit tests; the Windows script only PARSED with PowerShell) |
| Real pkexec / osascript / UAC prompts, the real install on Linux/macOS/Windows from the app, SMAppService, signed packaging, Windows build, the Windows stager's DACL checks | REASONED only |
| Tray behaviour on Linux/Windows (menu updates, tooltip) | REASONED only (macOS tray not driven either) |
