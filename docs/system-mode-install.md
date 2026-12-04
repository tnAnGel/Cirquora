# System mode: helper installation, privileges, emergency restore

Scope: helper install, boot re-arm and emergency restore; threat model V14, V23, V24, V25. Files: `deploy/netd/*`,
`scripts/system/*`. Vocabulary: **RUN** = executed (container or validator), **REASONED** = reviewed, not run anywhere.

## 1. What is installed

| Piece | Linux | macOS | Windows |
|---|---|---|---|
| Helper | `/usr/lib/cirquora/cirquora-netd`, `cirquora-netd.service` | `/Library/PrivilegedHelperTools/dev.cirquora.netd`, daemon `/Library/LaunchDaemons/dev.cirquora.netd.plist` | `%ProgramFiles%\Cirquora\cirquora-netd.exe`, service `CirquoraNetd` |
| Boot re-arm | `cirquora-netd-reapply.service` (`Before=network-pre.target`, `DefaultDependencies=no`) | daemon `RunAtLoad` (the helper re-arms the persisted plan at start) | service start type Automatic (not delayed), depends on BFE; persistent WFP filters |
| Engine identity (relay-egress exemption; runs the daemon `cirquora-daemon --system-service`) | user/group `cirquora-tor` (sysusers), `cirquora-engine.service` | `_cirquora` (dscl, id 200..399), `dev.cirquora.engine` | virtual account `NT SERVICE\CirquoraEngine`, pinned by exe path under Program Files |
| Controller (the helper's ONLY peer; `cirquora-gateway`) | `cirquora-ctl`, `cirquora-gateway.service`, group `cirquora-gw` | `_cirquora_gw`, `dev.cirquora.gateway` | virtual account `NT SERVICE\CirquoraGateway` |
| Users of the service (not helper peers, not the engine) | the installing user, group `cirquora` | group `_cirquora_ipc` | the installing user's SID |
| Roles file (root-owned) | `/etc/cirquora/service.json` | `/Library/Application Support/Cirquora/service.json` | `%ProgramData%\Cirquora\service.json` |
| Config (root-owned) | `/etc/cirquora/netd.json` | `/Library/Application Support/Cirquora/netd.json` | `%ProgramData%\Cirquora\netd.json` |
| State (plan, 0700) | `/var/lib/cirquora-netd` | `/Library/Application Support/Cirquora` | `%ProgramData%\Cirquora\netd` (SYSTEM+Admins) |
| Socket / pipe | `/run/cirquora-netd/netd.sock` | `/Library/Application Support/Cirquora/netd.sock` | `\\.\pipe\cirquora-netd` |
| Emergency tool | `/usr/sbin/cirquora-restore` | `/usr/local/sbin/cirquora-restore` | `%ProgramFiles%\Cirquora\cirquora-restore.exe` |

The socket directory is the code default (`config.rs`), not `/run/cirquora` (that directory belongs to the daemon unit and is 0700 `cirquora`;
the transport requires a root-owned directory without group/other write). On macOS `/var/run` is cleared at boot and the helper does not create its
directory, so the socket lives in the persistent root-owned `Application Support` directory.

## 2. Linux

Install (root; the desktop app runs it through its constant stager and `pkexec`, see [system-mode-desktop.md](system-mode-desktop.md) section 3):
`sudo scripts/system/install-linux.sh --user NAME --bin-dir DIR [--dry-run]`, where DIR holds `cirquora-netd`, `cirquora-restore`,
`cirquora-gateway`, `cirquora-daemon` and `cirquora-svc-check`. Steps: sysusers (engine `cirquora-tor`, controller `cirquora-ctl`, groups
`cirquora`, `cirquora-gw`), the installing user joins `cirquora` (log in again), binaries (atomic rename), `netd.json` (`allowed_uids` =
controller, `engine_uids` = engine; an existing file is kept) and `service.json` (the three roles; existing users are kept),
`cirquora-svc-check config` (the install fails on a violation: an old `netd.json` that lists the user as a peer or pins the user as the engine
needs `--reset-config`), tmpfiles, four units, polkit actions, enable and start in the order helper, gateway, engine. Idempotent. Needs `nft`
and `ip`; refuses otherwise, and refuses a `--user` that is one of the service accounts.

Units (`deploy/netd/`):
- `cirquora-netd.service`: root, `CapabilityBoundingSet=CAP_NET_ADMIN CAP_CHOWN` (CHOWN hands the 0600 socket to the user), `NoNewPrivileges`,
  `ProtectSystem=strict` with `ReadWritePaths` = state dir, runtime dir, `/etc/resolv.conf`, `/dev/net/tun` only, syscall and address-family
  filters. `ProtectKernelTunables=no` is deliberate (sysctl writes for IPv6/RA); set `yes` in a drop-in if the backend uses netlink only.
  No `ExecStop`: stopping, crashing or killing the helper never touches rules.
- `cirquora-netd-reapply.service`: oneshot, `RemainAfterExit`, runs only when `protection.json` exists, CAP_NET_ADMIN only, no `ExecStop`.
  `WantedBy=sysinit.target`, so it runs in rescue mode too (see RESTORE.txt for the GRUB `systemd.mask=` escape).

Privilege prompt: `dev.cirquora.netd.policy` defines three polkit actions bound to exact executable paths: install and uninstall `auth_admin`
(keep for uninstall), restore `auth_self` (the user's own password: it only removes protection and must work when no admin is around). Nothing is
passwordless. `cirquora-restore.sudoers` is an optional headless alternative: group `cirquora-admin` may run only `cirquora-restore --yes`.

`cirquora-tor` has no login, no shell, no home and owns only `/var/lib/cirquora-engine`; run nothing else as it (the exemption makes this
identity part of the trusted base, T10/V16). It is what runs: `cirquora-engine.service` starts the daemon as `cirquora-tor` with
no capabilities, `ProtectSystem=strict`, `AF_UNIX AF_INET AF_INET6`; `cirquora-gateway.service` runs as `cirquora-ctl` with no capabilities and
`AF_UNIX` only. The pin (`engine_uids`) is fixed in `netd.json` and enforced by the helper; the install invariant (distinct roles, the helper's
peer is the controller, the interactive user is neither) is `cirquora-svc-check config`, also run by the gateway unit before every start.
`netd.json` is written with `"require_off_confirmation": false` (the helper's peer is the gateway, whose user grant is the human step; see the design notes for
why and how to harden). Socket directories come from `RuntimeDirectory=` (engine IPC, gateway) and `cirquora-tmpfiles.conf` (control socket: setgid, group `cirquora`).

Uninstall: `uninstall-linux.sh [--yes] [--purge]`. Order: (1) `cirquora-restore` while everything is installed; if it fails nothing is removed;
(2) stop and disable both units, restore again (the watchdog could have re-armed); (3) `verify-clean.sh --runtime-only`; (4) remove units, polkit,
sysusers, config, state, binaries; `--purge` also deletes `cirquora-tor`. `restore-linux.sh` runs `cirquora-restore` and, if the binary is gone,
falls back to `nft delete table inet cirquora` plus deleting `cirquora*` links.

## 3. macOS

Production (REASONED, needs a Developer ID build): the signed app registers the daemon with `SMAppService.daemon(plistName:)`
(`deploy/netd/dev.cirquora.netd.smappservice.plist` is placed at `Cirquora.app/Contents/Library/LaunchDaemons/`, the helper at `Contents/MacOS/cirquora-netd`).
macOS shows "Background item added"; the user approves it in System Settings > Login Items. Requirements: Developer ID Application certificate,
hardened runtime (`codesign --options runtime --timestamp`), notarization and stapling (`scripts/macos/sign-notarize.sh` pattern), the helper signed
with the same Team ID, the plist `Label` equal to the helper's identifier. The helper must verify the XPC/socket peer by code-signing requirement
(`SecCodeCheckValidity` with `anchor apple generic and identifier "dev.cirquora.app" and certificate leaf[subject.OU] = "<TEAMID>"`); the current
transport checks the peer uid only. `SMJobBless` is deprecated since macOS 13 and is not used; its equivalent would need `SMPrivilegedExecutables`
in the app and `SMAuthorizedClients` in the helper's `Info.plist`.
Account `_cirquora`: SMAppService cannot create users; the first-run step (or the pkg postinstall) must create it like `install-macos.sh` does.
Whether pf `user _cirquora` is enough for the exemption is the an open question.

Developer install: `sudo scripts/system/install-macos.sh --user NAME --bin-dir DIR [--dry-run]` (DIR as for Linux; it also creates `_cirquora_gw`,
the group `_cirquora_ipc`, the three persistent socket directories under `Application Support/Cirquora`, `dev.cirquora.gateway` and
`dev.cirquora.engine` launchd jobs; sockets inherit the directory's group on BSD), `uninstall-macos.sh [--yes] [--purge]`,
`restore-macos.sh`. Same restore-first contract as Linux. Update = replace the binary atomically and `launchctl kickstart -k system/dev.cirquora.netd`
(install-macos.sh does this when the job is already loaded); pf rules are kernel state and stay armed.

## 4. Windows

`install.ps1` (wrapper `install.bat`, self-elevating): verifies `wintun.dll` before placing it (pinned SHA-256 from `wintun.dll.sha256`, Authenticode
valid with signer "WireGuard LLC", machine type printed to compare with the helper), locks the install directory (SYSTEM and Administrators write,
Users read/execute; protects against DLL hijack), writes `netd.json` with the installing user's SID, creates the service: `Automatic` (explicitly not
delayed), `depend= BFE`, `failure` restart 2 s / 5 s / 30 s, `failureflag 1`, `sidtype unrestricted`. `uninstall.ps1`: restore first (abort if it fails),
stop, restore again, `verify-clean.ps1 -RuntimeOnly`, `sc delete`, remove files and wintun.dll. `update.ps1`: stage, stop, swap, start, roll back if not
Running in 20 s; the WFP filters are owned by BFE and persist. All scripts take `-DryRun` and need no elevation for it.

**Protected install location (user to SYSTEM) and the three identities.** `install.ps1` first creates `%ProgramFiles%\Cirquora` with an admin-only ACL, copies the bundle
into `%ProgramFiles%\Cirquora\incoming`, verifies the DACL of Program Files and every component down to it (`Assert-ProtectedChain`: owner SYSTEM /
Administrators / TrustedInstaller, no write rights for anyone else, no reparse points; the DACL is checked, not the path) and REFUSES otherwise, and
only then runs the Wintun hash check on the COPY. It registers `CirquoraGateway` (`NT SERVICE\CirquoraGateway`) and `CirquoraEngine`
(`NT SERVICE\CirquoraEngine`) as virtual service accounts, writes `netd.json` with `allowed_sids` = the gateway SID and `engine_app_paths` = the
daemon exe under Program Files (so the pin is no longer empty), and `service.json` with the three roles; the installing user is only in `user_sids`.
**The two services are registered demand-start and NOT started**: the Windows named-pipe transport of the gateway and of the engine IPC is not
implemented, `cirquora-gateway.exe` exits with code 2, and the installer prints a warning. Per-user NSIS installs (`installMode: currentUser`,
`%LOCALAPPDATA%`) cannot install the helper at all: the app asks for a per-machine installation (`installer_required`), because the app's own files
are the trust anchor of the baked hashes and a user can replace them. The app's elevation goes through a constant PowerShell stager that repeats
these checks as administrator, copies the listed files into a fresh admin-only directory, verifies the SHA-256 of the copy and runs `install.ps1`
from it (system-mode-desktop.md section 3). NOT run on Windows.

**Service mode (C1):** `cirquora-netd.exe service run [--config FILE]` is the SCM entry point (`windows-service` 0.8; `install.ps1` registers it with
`depend= BFE`, `start= auto`, failure restart 2 s / 5 s / 30 s, `failureflag 1`). It re-arms the persisted plan FAIL-CLOSED before reporting Running; a failed re-arm
(exit 3/4/5, service-specific) stops the service so the failure actions retry and nothing shows "success"; Stop/Shutdown never removes the persistent WFP filters.
Compiled for both msvc targets, NEVER run on Windows. Pin the Wintun DLL first (`scripts/system/wintun-pin.sh`, `docs/system-mode-windows.md` 5b): the pin table is empty.

MSI / NSIS integration (REASONED):
- Install: deferred custom action, `impersonate=no`, after `InstallFiles`: `powershell -File install.ps1 -User "[LogonUser]"` (or call `sc.exe`/`icacls` directly).
- Uninstall: a deferred custom action sequenced **before `RemoveFiles`**, condition `REMOVE="ALL"`, with **no** `Return="ignore"`: run
  `"[INSTALLFOLDER]cirquora-restore.exe" --state-dir "[CommonAppDataFolder]Cirquora\netd" --yes`; a non-zero exit fails the uninstall.
  Do not run it on `Upgrade` (`UPGRADINGPRODUCTCODE` set) or the update would drop protection. NSIS: `un.onInit`/uninstall section first line `ExecWait`
  with the same command; `IfErrors`/exit code != 0 then `Abort`.
- Do not put `wintun.dll` in a user-writable folder or System32; the installer must not rely on `PATH`.

## 5. The emergency binary `cirquora-restore`

Single file, no runtime dependency, no daemon or helper state needed (`crates/cirquora-netd/src/bin/cirquora-restore.rs`). `scripts/system/build-restore.sh`:
Linux static musl (x86_64, aarch64, in `rust:alpine`), macOS universal with `lipo` (then Developer ID sign and notarize), Windows x86_64-msvc with static CRT
(`cargo xwin` or native), size profile via environment (`opt-level=z`, fat LTO, `panic=abort`, strip). It writes `SHA256SUMS` and copies
`deploy/netd/RESTORE.txt` next to each binary. Install it in a path that needs no network and no GUI, and ship `RESTORE.txt` with it (also printed in
the "blocked" banner and linked from the install docs). Safe-mode notes are in RESTORE.txt: Linux `systemd.mask=` on the kernel command line, Windows
Safe Mode with Networking, macOS Safe Boot (all REASONED).

## 6. Helper update without a leak window

`update-linux.sh` (RUN in a container with test stubs, see below): snapshot `nft list table inet cirquora`; preflight (ELF, new `cirquora-restore`
runs, new helper can parse the persisted plan: a plan it cannot parse would not be re-armed at the next boot, i.e. fail-open); atomic rename of the
binaries (old kept as `.prev`); restart **only** `cirquora-netd.service`; require that the table still exists with `policy drop`; roll back if the new
helper does not become active. The sequence contains no `restore`, no `disarm`, no stop of the reapply unit and no `nft` write. A concern: the helper's
start-up re-arms the persisted plan in posture `Blocking`, so a connected session loses its TUN permit at restart (traffic blocks until the daemon
reconnects; no leak). Since C1 the preflight also runs the NEW helper's `--check-state` (version/epoch/format gate: an older binary, a rolled-back or a newer-format plan is refused BEFORE the swap) and `--reapply-only --dry-run` (non-zero = would fail closed). Not implemented: signature verification of the new binaries (the app's updater must do it before calling the script).

## 7. Verification

`scripts/system/verify-clean.sh` / `windows/verify-clean.ps1`: nothing may remain of rules (all nft families, pf anchor, WFP objects named Cirquora),
TUN/Wintun adapters, routes, ip rules, resolver overrides, the persisted plan, units/services/job, files, state dir, polkit action, accounts, drivers.
`--runtime-only` after a restore, full check after uninstall, `--keep-user` when the account is kept.

| Item | Status |
|---|---|
| shellcheck on all `scripts/system/*.sh` | RUN, clean |
| `plutil -lint` both plists | RUN, OK |
| PowerShell parser on all `.ps1` (Linux `pwsh` container) | RUN, no syntax errors |
| `systemd-analyze verify` of both units (Debian 12 container) | RUN, no output |
| macOS install/uninstall/restore `--dry-run` on a Mac (now with the gateway and engine jobs, accounts and groups) | RUN (prints plan, changes nothing) |
| Linux privilege separation: `scripts/system/test-linux-container.sh` now 47 checks, including the REAL `cirquora-svc-check` (built in a throwaway `rust:1-bookworm` container, `SVC_CHECK=path` skips the build): units verify clean (helper, reapply, gateway, engine), distinct identities in `netd.json`/`service.json`, the user absent from `allowed_uids`, gateway runs as `cirquora-ctl` and engine as `cirquora-tor` (not alice, not root) with no capabilities, directory owners and modes, a `netd.json` that lists the user as a peer stops the gateway, `--reset-config` repairs it, a service account is refused as `--user`, `--dry-run` changes nothing | RUN with stub gateway/daemon/helper binaries (`testdata/stub-svc.c`); not the real gateway/daemon |
| `cirquora-svc-check` output | `OK roles are distinct: engine uids [996], controller uids [995] (helper peers [995]), interactive users [1000]; helper pin [996]`; `identity engine --uid 1000` -> `REFUSED ... not the engine account`; `identity engine --uid 996` -> `OK`; the engine uid as controller -> `REFUSED` (RUN) |
| Linux: install, idempotent re-install, caps (`CapBnd` = NET_ADMIN+CHOWN), NoNewPrivs, dir modes, SIGKILL/stop of helper keeps table, update v1 to v2 keeps table, non-ELF update refused, "reboot" (container restart) re-arms the table via the reapply unit before `network-pre.target`, failed restore aborts uninstall with nothing removed, uninstall `--purge` then `verify-clean` clean, nft fallback restore | RUN with `scripts/system/test-linux-container.sh` (28 checks) against a real nftables table, but with **stub helper and restore binaries** (`testdata/*.c`): it proves the units, sandbox (nft ran under the syscall/capability filters), ordering and scripts, not the real helper's logic |
| Packet-level proof of zero leaked packets after a FAILED boot re-arm, version/epoch refusal, emergency-op throttling exemption, TUN fd handoff, reconcile loop | RUN in the Linux leak lab with the REAL helper binary: LT-L-BOOTFAIL, LT-L-DOWNGRADE, LT-L-EMERGENCY, LT-L-FDHAND, LT-L-RECONCILE (`docs/system-mode-linux.md` section 4). Update-under-traffic (LT-L-UPDATE) is still open |
| Real Linux backend under the unit sandbox (`ip`, `/dev/net/tun`, sysctl, resolver) | NOT done: `linux.rs` was still a stub; the unit may need drop-ins |
| `cirquora-restore` static musl build (`rust:alpine`, HEAD sources, size profile) | RUN: aarch64 660 KB and x86_64 718 KB (built under emulation, not executed); the aarch64 binary is `not a dynamic executable` and runs `--dry-run`, but prints "restore is not implemented yet" because the OS backends were stubs. macOS universal and Windows builds NOT run |
| macOS daemon load/boot re-arm, SMAppService, signing, notarization, `_cirquora` creation | REASONED only (never executed) |
| Windows service, ACLs, Wintun check, `sc.exe` calls, failure actions, `.bat` elevation, MSI/NSIS | REASONED only |

## 8. Follow-up items and their status

1. `--reapply-only` failing open -> FIXED. On any failure (corrupt/newer/rolled-back state, rejected plan, backend error, broken `netd.json`) it installs the minimal emergency
   default-deny (loopback + DHCP/ARP/ND only), writes `<state>/EMERGENCY-BLOCK.txt`, logs loudly and exits 3 (refused: downgrade/rollback), 4 (fail-closed) or 5 (even the emergency
   block failed). The systemd unit therefore FAILS (no `SuccessExitStatus`), the launchd re-arm job retries (`KeepAlive.SuccessfulExit=false`), the Windows service stops with a
   service-specific code. Linux: RUN in the lab (LT-L-BOOTFAIL, real helper, packet capture). macOS/Windows: dry-run/fake tests only.
2. Windows SCM entry point -> DONE (compile only), see section 4.
3. Engine identity pin -> DONE: `netd.json` fields `engine_uids`, `engine_gids`, `engine_app_paths`; plans naming another identity (or no identity) are rejected by `arm_protection`/`prepare` AND by the boot re-arm; the Linux/macOS installers write `engine_uids` (`cirquora-tor` / `_cirquora`); Windows writes `engine_app_paths`; `NetdConfig::validate()` runs at startup (uid/gid 0 refused, paths validated). Privilege separation -> DONE: the daemon that carries the engine identity now RUNS as that account, the helper's only peer is the separate controller (`allowed_uids`), the installers write distinct allowed and engine identities, and `cirquora-svc-check`, the gateway and the engine daemon refuse a configuration where they overlap. Open (lead/FA1): expose the pin in the helper's `hello` so the daemon need not read `netd.json`.
4. Persisted version/epoch -> DONE: `protection.json` is `{format, epoch, helper_build, plan}`; `<state>/epoch` (monotonic ratchet, survives `clear`) refuses a rolled-back/replayed copy; `<state>/helper.version` makes an OLDER binary refuse to read, write or serve (`--accept-downgrade` is the explicit override); newer-format state is never overwritten. Lab: LT-L-DOWNGRADE.
5. macOS socket directory -> the helper now creates it (0755). Verifying peers by code signature (XPC) is still not done.
6. Helper restart while connected drops the TUN permit -> unchanged by design (boot re-arm is `Blocking`); a "reapply only if the table is absent" mode was not added. The new `reconcile` loop never touches an armed posture.
