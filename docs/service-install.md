# Running the daemon as a background service

Applies to the headless `cirquora-daemon` (not the desktop app). The daemon exits cleanly on SIGTERM/SIGINT.

## macOS (launchd LaunchAgent) - verified

```sh
scripts/macos/install-service.sh --bin /usr/local/bin/cirquora-daemon
scripts/macos/uninstall-service.sh            # PURGE=1 also deletes data and log
```

The template is `deploy/dev.cirquora.daemon.plist`. Defaults: label `dev.cirquora.daemon`, data and socket in `~/Library/Application Support/dev.cirquora.daemon/`, log `~/Library/Logs/Cirquora/dev.cirquora.daemon.log`. Override with `LABEL`, `DATA_DIR`, `SOCKET`, `LOG_DIR`, `PLIST_DIR`. The socket directory must be mode 0700 (the daemon refuses otherwise), so keep the socket inside the data directory; the path must stay under 100 bytes. The CLI needs `--socket <path>` (or `CIRQUORA_SOCKET`) to reach it.

Verified with a temporary label and paths via `launchctl bootstrap gui/$UID`: it starts at load; after `kill -9` launchd restarts it (`runs` 1 to 2); `kickstart -k` restarts it; `kill -TERM` (clean exit 0) is not restarted because `KeepAlive` uses `SuccessfulExit=false`; `bootout` stops it. This is a per-user agent: it runs only while the user is logged in.

## Linux (systemd)

- System service: `deploy/cirquora.service` (dedicated `cirquora` user).
- User service: `deploy/cirquora.user.service`; install steps are in its header. `loginctl enable-linger` keeps it running without a session.

Checked only with `systemd-analyze verify` in a Debian 12 container (systemd 252): both units load without errors (the user unit with `--user`). Not started on a real systemd host.

## Windows - unverified

No Windows host was available; nothing here was run. Source in `crates/cirquora-daemon/src/service_windows.rs` (cargo feature `windows-service`, not built or reviewed on Windows) describes a native mode, from an elevated prompt:

```bat
cirquora-daemon service install --user <account>
cirquora-daemon service uninstall
```

The service must run as the account that uses the GUI/CLI (the default pipe and its DACL are per user), so a LocalSystem service would be unreachable. Check `cirquora-daemon service --help` in a build with that feature. Without it, a wrapper such as NSSM could be used (also untested). Plain `sc.exe create` on the console daemon does not work, because it does not speak the service control protocol.
