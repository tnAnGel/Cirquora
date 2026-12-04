# macOS packaging verification

Host: macOS 15 (Darwin 24.6), Apple Silicon, Homebrew Rust. Date: 2026-12-03.

## Verified (run on this host)

- `cargo tauri build --bundles app,dmg` (release, aarch64) produced `Cirquora.app` (35 MiB) and `Cirquora_0.1.0_aarch64.dmg` (13 MiB) headless; the DMG contains the app, an `Applications` symlink, `.DS_Store` and a volume icon (no Finder/AppleScript failure).
- DMG mounts with `hdiutil attach`; the app copied out of it launches via `open` (data dir passed with `launchctl setenv CIRQUORA_DATA_DIR`, unset afterwards), creates the database, `arti/` and `geoip/` directories in that data dir, reaches the Tor state "Ready" in the UI, and quits cleanly via `osascript ... quit`: no process, no listening socket, no `/tmp/dev_cirquora_app_si.sock` left.
- Ad-hoc signing with the hardened runtime and `scripts/macos/entitlements.plist` (now configured in the Tauri bundle itself) passes `codesign --verify --deep --strict`; entitlements (network client/server only) are embedded.

## Not verified

- Creating an endpoint in the app and fetching through `socks5h://`: the app has no IPC socket (embedded manager), and clicking inside the web view needs full-screen control, which was not taken. Not done.
- Intel (`x86_64-apple-darwin`): Rust here is Homebrew's (no `rustup`), so the target is not installable cheaply. Not built.
- Developer ID signing and notarization: no certificate or Apple account here; `scripts/macos/sign-notarize.sh` has only had `bash -n` run on it.
- Gatekeeper first-launch behaviour on a downloaded (quarantined) copy.

## Findings (V2 fixes, verified 2026-12-03)

1. Signing: `tauri.macos.conf.json` now sets `signingIdentity: "-"`, `hardenedRuntime: true` and `entitlements: scripts/macos/entitlements.plist`. Both `cargo tauri build --debug --bundles app` and the release build produce a bundle that passes `codesign --verify --deep --strict` (`flags=0x10002(adhoc,runtime)`, entitlements embedded). A real Developer ID is still applied through the env-driven `scripts/macos/sign-notarize.sh` (or `APPLE_SIGNING_IDENTITY`, which Tauri prefers over the config).
2. Side effect found by this change: with the hardened runtime, library validation rejected the Homebrew `liblzma.5.dylib` that arti's `tor-dirclient` linked dynamically (dyld abort at launch). That dependency also made the app unrunnable on any Mac without Homebrew xz. Fixed by `liblzma-sys` with the `static` feature in `src-tauri/Cargo.toml`; `otool -L` of the debug and release binaries now lists only system libraries. The standalone `cirquora-daemon`/`cirquora-cli` binaries (workspace builds) are not covered by this and still link Homebrew xz on this host unless `LZMA_API_STATIC=1` is set.
3. Single instance: `tauri-plugin-single-instance` hard-codes `/tmp/dev_cirquora_app_si.sock`. Launching the debug bundle twice: the first instance keeps running, the second exits 0, and the first window is frontmost and visible afterwards (System Events). The callback (`show_main`) unminimizes, shows and focuses, also from the tray-hidden state. The plugin's path cannot be configured, so `src/single.rs` mitigates: the socket is chmod 0600 after bind (macOS requires write permission to connect), and when the path exists but is not a socket owned by the current user the plugin is not registered (the app starts without the guard and logs a warning, instead of silently exiting). Residual: check-to-bind is not atomic.
4. Verified a clean quit leaves no process and no socket, and the data dir was a temporary one (`launchctl setenv`, unset afterwards).

## What Developer ID signing and notarization add

| Step | Ad hoc (now) | Developer ID + notarization |
|---|---|---|
| Identity | none (`Signature=adhoc`, no TeamIdentifier) | `Developer ID Application: Name (TEAMID)` certificate |
| Hardened runtime | optional | required (`--options runtime`), with `entitlements.plist` |
| Timestamp | none | secure timestamp (`--timestamp`), required for notarization |
| Notarization | none | `xcrun notarytool submit ... --wait` |
| Ticket | none | `xcrun stapler staple` on app and DMG (offline Gatekeeper pass) |
| First open of a downloaded copy | blocked until the user allows it | opens after the standard "downloaded from the internet" prompt |

Run `scripts/macos/sign-notarize.sh` with `APP_PATH`, `SIGN_IDENTITY` and either `NOTARY_PROFILE` (from `xcrun notarytool store-credentials`) or `APPLE_ID` + `APPLE_TEAM_ID` + `APPLE_APP_PASSWORD`. `DRY_RUN=1` prints the commands. Nothing secret is stored in the repository.

## Live kill-switch test (pf) with automatic rollback

Status: the macOS backend (pf) has so far only been compiled and unit-tested. This page is the procedure for the first real run on a
real Mac, designed so that a mistake or a hang cannot leave the machine blocked. Nothing here has been run on a real pf yet (an agent
cannot use `sudo`); the section [What is proven, and what is not](#what-is-proven-and-what-is-not) is exact about that.

Files: `scripts/macos/live-test.sh` (the test), `scripts/macos/test-live-test-mock.sh` (proof of the rollback logic against a mock),
`crates/cirquora-netd/examples/pf_anchor.rs` (prints the project's rules), `scripts/macos/testdata/livetest-mock/` (the mock tools).

### What the live test does

* Changes exactly two things: the contents of one pf anchor, `com.apple/dev.cirquora` (loaded with `pfctl -a ... -f -`), and the pf
  enable reference (`pfctl -E`, released with `pfctl -X <token>`).
* Never edits `/etc/pf.conf`, never reloads the main ruleset, never touches Wi-Fi/Ethernet settings, DNS servers, routes or interfaces, and
  never disables your other pf rules. The anchor sits under `com.apple/` because the stock main ruleset already evaluates
  `anchor "com.apple/*"`; the script refuses (changing nothing) if the running main ruleset has no such line.
* The ruleset is the project's own: `render_anchor()` in `crates/cirquora-netd/src/macos/pfrules.rs`, printed by the `pf_anchor` example and
  checked with `pfctl -n` before anything is loaded. Rules: loopback, DHCP/ND, `pass tcp user <engine uid>` (the Tor engine), IPv6 block,
  DNS (53/853) block, LAN permits, UDP block, default deny. To keep your session alive it adds, through the same renderer, permits for the
  default gateway, every connected IPv4 subnet (OrbStack/Parallels bridges, your LAN), `198.19.0.0/16` (OrbStack) and `100.64.0.0/10`.
* Before any change it takes a snapshot in `/var/tmp/cirquora-live-test-<timestamp>/snap` (`pfctl -si/-sr/-sn/-sa/-sA`, network services, DNS
  servers per service, `scutil --dns`, `netstat -rn`, `ifconfig -a`) and starts a **detached root watchdog** (own session, not a child that
  dies with the terminal). The watchdog rolls back after `--timeout` seconds at the latest, and at once if the script is killed.
* The test creates no TUN device and no route (the whole-system data path is not part of it), so the watchdog's route/utun cleanup is an
  empty no-op kept for safety.

### Run it (copy-paste)

Build the rule generator and the CLI as your normal user (no sudo), once:

```bash
cd ~/Documents/GitHub/Cirquora
cargo build --release -p cirquora-netd --example pf_anchor
cargo build --release -p cirquora-cli          # the `cirquora` binary, only needed for checks (b)-(d)
scripts/macos/live-test.sh --dry-run           # prints the plan and the exact rules, changes nothing (works without sudo)
```

Start the Cirquora daemon with a Tor endpoint running (desktop app or `cirquora-daemon`), then, in a terminal, sitting next to the Mac:

```bash
sudo scripts/macos/live-test.sh --test-watchdog       # 20 s, no checks: only proves the watchdog rolls back by itself
sudo scripts/macos/live-test.sh --timeout 90          # the full test (type "yes" at the prompt)
```

Optional flags: `--engine-uid UID` (the account running the Tor engine; default: owner of the endpoint's listening socket, else you),
`--socks HOST:PORT`, `--no-rotate`, `--no-tor-down`, `--timeout N` (10..600; the full test needs about 60-80 s, checks that no longer fit are
reported as SKIP, never run half-way; use 120 if you see SKIPs).

### Emergency (any terminal, any time)

```bash
sudo scripts/macos/live-test.sh --restore
```

If the script file is gone or broken, these two commands do the same (they touch only the test's own anchor):

```bash
sudo /sbin/pfctl -a com.apple/dev.cirquora -F all
sudo /sbin/pfctl -d      # ONLY if pf was disabled before the test (the banner and the snapshot say which); never if it was enabled
```

Last resort: reboot. The rules live only in the kernel and are gone after a restart; nothing was written to disk outside
`/var/tmp/cirquora-live-test-*` (the pf enable reference is also reset by a reboot).

### What you will notice while it is armed (by design)

* DNS stops working for everybody (the project's rules block ports 53/853 before the LAN permits, threat model V1), UDP stops, and
  IPv6 stops. Apps of the **engine's account** keep TCP (that is how the Tor engine reaches Tor), so your own browser and other apps keep
  working over TCP until their cached DNS answers expire. When the engine's uid is your own uid (the dev setup), your own apps are therefore
  exempt: this is a known limitation of the development setup (see [system-mode-macos.md](system-mode-macos.md)), and the reason the direct checks run as `root` and
  as `nobody`, not as you.
* Other accounts and system daemons (iCloud, updates) lose direct internet; VMs/containers whose traffic is NATed through the Mac
  (OrbStack machines' internet access) lose internet too, while host-to-VM traffic on the bridge subnets keeps working.
* Existing SSH sessions over the LAN keep working (LAN ranges are permitted for all protocols).

### Checks printed as PASS/FAIL

Every "blocked" check is compared with a baseline taken **before** arming; if something did not work before, it is reported as WARN
"inconclusive" and never as a PASS.

| | Check |
|---|---|
| (a) | direct `curl --max-time 5 https://1.1.1.1` as root and as `nobody`; DNS over UDP and TCP to 1.1.1.1; UDP/123 (NTP) reply; direct IPv6 HTTPS: all must be BLOCKED. Gateway and loopback must stay reachable. Rules that counted packets are listed. |
| (b) | through the local Cirquora endpoint (`curl --socks5-hostname` as you): `check.torproject.org` says `IsTor:true`, exit IP differs from your real IP. Skipped with a note if no daemon/endpoint is found. |
| (c) | `cirquora rotate <endpoint>`, then the exit IP must differ from the previous one (Tor decides; a rare repeat is a FAIL: run again). |
| (d) | `cirquora stop <endpoints>` (Tor down): the endpoint answers nothing and all direct probes stay blocked (fail-closed). The endpoints are started again at the end (also by the watchdog if the script dies). |
| (e) | after rollback: anchor empty; `pfctl -si` status, main rules (`-sr`) and translation rules (`-sn`) identical to the snapshot; pf enabled state equals the snapshot; direct connectivity returns and the direct IP is your real IP again; DNS servers and network services unchanged; routing table unchanged. |

Exit code 0 means every check passed (WARN and SKIP do not fail the run). Logs: `main.log`, `rollback.log`, `watchdog.log`, `fingerprint.diff`
in the run directory.

### What is proven, and what is not

Proven by the mock run (`scripts/macos/test-live-test-mock.sh`, 44 assertions, no privileges, a stateful fake `pfctl`, fake `curl`/`dig`/CLI; run
it as a normal user, about 2.5 minutes):

* the happy path end to end, including the rule of "never `pfctl -f` without `-a`, never touch the main ruleset";
* the watchdog rolls back **on timeout** while the main script is still alive;
* it rolls back when the main script is **SIGKILLed with its whole process group** (the watchdog lives in its own session and survives), both at
  the deadline and at once (within about 2 s) when it notices the main script is gone;
* Ctrl-C/SIGTERM in the main script rolls back by itself; with both main script and watchdog killed, `--restore` recovers;
* the pf enabled state is restored exactly: previously disabled stays/returns disabled, previously enabled (another reference) stays enabled and
  `pfctl -d` is never called; a lost token falls back to the snapshot state;
* `--dry-run` runs unprivileged against the real tools: the rules are generated by the project's code and **accepted by the real `/sbin/pfctl -n`**
  (parse-only check of the generated anchor, with and without tunnel/relay permits, on macOS 15.7).

Only the live run can prove:

* that pf on this macOS really evaluates a rule set in `com.apple/dev.cirquora` with the stock main ruleset, that `quick` rules in it decide, and that
  `block drop` really stops direct TCP/UDP/DNS/IPv6 from root and from other accounts (the checks print LEAK otherwise);
* that the `user <uid>` selector lets the engine through while everything else is blocked, and the Tor engine keeps working (b), (c);
* that `pfctl -E` / `-X <token>` and `pfctl -si` have the output format the script parses on your macOS (the parsers follow the format
  the backend's fixtures use);
* that nothing important of yours is cut (LAN, OrbStack, loopback).

Not covered by this test at all (needs the full helper install, a later step): the helper daemon with its `com.cirquora` anchor and the
`pfctl -f -` main-ruleset reload, the utun device and routes, per-service DNS override, `cirquora system connect`, reboot persistence.

### Residual risks of the live test

* If `pfctl -E` returns no token or an unexpected format, the rollback relies on the snapshot state (`pfctl -d` when pf was disabled before).
* If another program enabled pf in the meantime and you started with pf disabled, rollback disables it again (documented in `rollback.log`).
* States created by rules of your own main ruleset (`keep state`) before arming are not flushed; the stock ruleset has none.
* The test machine's own app traffic is only partly affected when the engine uid equals your uid (see above); it is not a test of per-user isolation.
