# Linux verification

Two reports: [whole-system mode on a real Linux VM](#whole-system-mode-on-a-real-linux-vm-arm64-systemd-nftables) (2026-12-04) and
[x86_64 packaging under emulation](#linux-x86_64-verification-amd64-emulation-on-apple-silicon--orbstack).

# Whole-system mode on a real Linux VM (arm64, systemd, nftables)

The Docker leak lab ([system-mode-linux.md](system-mode-linux.md), 32/32) runs the helper against containers with stub peers. This run
exercised the WHOLE installed chain on a machine with a real kernel and a real init: `cirquora-netd` (root), `cirquora-gateway`
(`cirquora-ctl`), `cirquora-daemon --system-service` (`cirquora-tor`, Arti, real Tor network), installed by `scripts/system/install-linux.sh`,
12 lanes (the default; 8, 22 and the 8..22 bounds were also tried), `ip_protection` on.

Setup: OrbStack machine `cirquora-lab` (Debian 12, kernel 7.2.12-orbstack aarch64, systemd 252, nftables 1.0.6, iproute2 6.1.0), created for this
test and deleted afterwards. Binaries built inside the VM from the working tree (`cargo build --release`, based on commit 1bb27ae plus the fixes below);
the VM's own network namespace is separate from the Mac's, the Mac's network was never touched. The oracle for leaks was `tcpdump` on the VM's `eth0`
(everything that actually left the VM interface, after netfilter), compared against the public Tor relay list (onionoo `summary`, 8063 IPv4 relays).

| # | Check | Result | Evidence |
|---|---|---|---|
| 1 | Install, privilege separation | PASS | installer ran idempotent-clean; `cirquora-svc-check`: roles distinct (engine uid 995, controller 994, user 501); helper `CapEff=CapBnd=0x1001` (NET_ADMIN, CHOWN), gateway and engine `CapEff=0`, `NoNewPrivs=1`; `netd.sock` `srw------- cirquora-ctl` in a root 0755 dir; engine socket `0660 cirquora-tor:cirquora` in a 0750 dir; control socket `cirquora-ctl:cirquora` setgid 2750; state dirs 0700; all three units active |
| 2 | Connect, exit IP is a Tor exit | PASS | `check.torproject.org/api/ip` -> `IsTor:true` from inside the VM (real IP 89.x was shown before connecting and again after disconnect, never while connected); 12/12 lanes alive 25-35 s after `connect`; `system lanes` listed 11-12 distinct exit IPs; with sticky dispatch 7 different destination hosts returned 7 different exits; with `dispatch=round_robin` 30 requests to one host returned 11 different exits |
| 3 | Leak tests while protected | PASS (with the limits below) | see the list below |
| 4 | Kill / restart / reboot | PASS | see the list below |
| 5 | `cirquora-restore`, off-confirmation, uninstall | PASS after 2 fixes | see the list below |
| 6 | Orb management channel | not affected | `orb` exec kept working in every state (armed, BLOCKING, services stopped, `lan_exempt=false`); no lock-out happened and `orb restart` was needed only for the deliberate reboot test. How OrbStack carries the channel was not investigated; do not assume this for other hypervisors |

## 3. Leak tests (tcpdump on `eth0` for the whole connected period, including bootstrap)

* Outbound packets that left `eth0` to non-LAN addresses: only TCP, 9 distinct IPs over the first ~9 minutes (the engine's guards and directory
  relays); every one is in the onionoo relay list except `1.1.1.1:80`, which is the deliberate test of the engine identity (see residual below).
  No outbound UDP at all (the only UDP in the capture is inbound mDNS from a neighbour VM), no outbound IPv6 after connect, no ICMP except to the LAN gateway.
* DNS: `dig @8.8.8.8`, `@1.1.1.1`, `@9.9.9.9`, `@0.250.250.200` (the hypervisor resolver) all answered with the same Cirquora/Tor-resolved
  address, and nothing for port 53/853 reached `eth0` (`dig` to the LAN gateway :53 timed out: the DNS drop precedes the LAN accept, counter `blocked_dns` increments).
* IPv6: `curl -6`, `ping -6` fail ("No route"/refused); `ipv6-drop` counter increments; a forced `disable_ipv6` toggle produced MLD/RS packets that were dropped, none captured on `eth0`.
* UDP (NTP, QUIC-like to 1.1.1.1:443, DNS to 9.9.9.9 outside the DNS path): no answer, nothing on `eth0`.
* Direct TCP to a non-Tor address bypassing the TUN (`curl --interface eth0 1.1.1.1`, source-bound to the eth0 address, as root and as an unprivileged user): times out, nothing on `eth0`.
  TCP to a relay address as a non-engine process (`193.182.111.42:443`, `51.77.214.113:9100`) connects through the TUN and Tor (the SYNs never appear on `eth0`).
* LAN exemption (default `lan_exempt=true`): ping and TCP to the gateway `192.168.139.1` work directly (by design, they are on the wire, see the capture); with
  `lan_exempt=false` (applied at the next connect) the LAN accept rules and ip rules 4710-4714 are gone, ping to the gateway fails, Tor keeps working.
* **Residual, demonstrated, not fixed:** a process running as the engine account `cirquora-tor` reaches ANY destination directly
  (`sudo -u cirquora-tor curl --interface eth0 http://1.1.1.1/` -> HTTP 301, SYN on the wire). This is the documented V16 (`engine_egress=any`); nothing else
  should ever run as that account.

## 4. Failure injection (traffic generator running once per second, capture on)

| Injection | Kill switch | Recovery |
|---|---|---|
| `kill -9` the engine daemon | table stays, `policy drop`, TUN down, network blocked; systemd restarts the daemon in 3 s; the daemon logs "rules from an earlier run are still in force (Blocking)" | the state is `disconnected` + BLOCKING until `cirquora system connect` (by design, `auto_connect` is off); then 12/12 in ~15-25 s |
| `kill -9` the gateway | table stays; engine and traffic continue (gateway restarts in 2 s) | automatic, no reconnect needed |
| `kill -9` the helper | table stays; helper restarts, re-arms "blocking" and the controller restores the TUN permit | automatic, traffic resumed within one 3 s poll |
| `stop` all three services | table, ip rules and TUN stay; `curl` fails (rc 6), `--interface eth0` times out | starting the units: network stays BLOCKING until `system connect` |
| `SIGSTOP` the engine for 25 s | TUN permit stays, nothing flows, nothing leaks | `SIGCONT`: 12/12 immediately |
| Tor unreachable (engine uid rejected by a separate nft table for ~60 s) | `BLOCKED (no live lane)` after ~40 s, rules "BLOCKING", nothing on the wire | table removed: 12/12 within ~10 s |
| real reboot (`orb restart`: new PID 1, new netns) | `cirquora-netd-reapply` finished 20 ms BEFORE `systemd-networkd` started and before eth0 got carrier; boot capture (`tcpdump -i any` from `sysinit.target`): only DHCP request/reply (permitted by design), ARP, an inbound IPv6 MLD report, then the engine's own relay connection | status `disconnected`, BLOCKING; `system connect` recovers; note `/etc/resolv.conf` keeps pointing at `198.18.0.2` until disconnect/restore |

Capture over the injection phase: 4 external endpoints, all relays, all TCP, none non-relay; the direct probe `--interface eth0` returned `000` (no connection) in every logged iteration.

## 5. Restore, off-confirmation, uninstall

* `cirquora system protection off` without `--yes`: refused. With `--yes`: table removed while the tunnel keeps carrying Tor; `protection on` re-arms it. `cirquora system disconnect` (through the gateway grant): table, ip rules, TUN removed, `/etc/resolv.conf` back to the original, real IP visible again.
* Restore with the daemon stopped: `sudo cirquora-restore --yes` removes the nft table, 12 ip rules, route table 47471, `cirquora0`, the resolver override; second run "Nothing to remove"; `verify-clean.sh --runtime-only` CLEAN.
* `cirquora system restore` through a stopped engine or stopped gateway: see bugs 2 and 3 below.
* `uninstall-linux.sh --yes --purge`: step 1 restore, units stopped, verify, files/units/polkit/sysusers/tmpfiles/users/groups removed; afterwards `nft list ruleset` is empty, `ip rule` has only the three defaults, no `cirquora0`, no units, no accounts, `verify-clean.sh` CLEAN. First attempt failed (bug 1).

## Bugs found and fixed

1. `restore-linux.sh` (and so `uninstall-linux.sh`) passed an explicit `--state-dir` to `cirquora-restore`, which refuses it under `sudo`/`pkexec`. Every `sudo scripts/system/uninstall-linux.sh` aborted at step 1 ("not uninstalling, the helper stays"); the container test missed it because it ran as plain root. The scripts no longer pass the default directory (the macOS twins had the same pattern; changed identically, macOS NOT run).
2. `cirquora system restore --yes` with the gateway stopped failed with "cannot reach the Cirquora gateway" instead of falling back to the daemonless restore the docs promise. A stopped gateway is now `NotRunning` and falls through; run unprivileged, the fallback now says to use `sudo` before touching anything (before it half-failed against the root-owned state dir). Unit test added.
3. `cirquora config get|set system.*` talked to the per-user daemon, so the installed service's lanes, dispatch, `lan_exempt` could not be changed from the CLI. `system.*` keys now use the service socket. Unit test added.

## Not proven / open observations

* One VM, one afternoon (~1 h connected in total): no soak, no sleep/resume, no NetworkManager or systemd-resolved, no `ipv6=route`, no C Tor engine, no bridges, no update-under-traffic (LT-L-UPDATE), only arm64 and Debian 12. Nothing here proves the kill switch leak-proof: it shows that on this kernel, in these scenarios, nothing but relay traffic (and the permitted DHCP/ARP/LAN) left `eth0`.
* The capture is inside the VM on its virtual NIC; what the hypervisor does downstream was not observed. The relay comparison uses public relays only (a bridge or a relay missing from onionoo would show as a false positive).
* The "Tor unreachable" test is a local nft reject of the engine's traffic, not a real outage; the engine-crash recovery needs an explicit `system connect` (design), so an unattended machine stays blocked after an engine crash or reboot unless `system.auto_connect` is on.
* Cosmetic/behavioural, not fixed: `system status` can say `BLOCKED (no live lane)` while `Lanes: 11 alive of 12` (stale lane count during the outage); one lane often sits in `starting` for 1-2 minutes at connect (a 12-lane pool reached 12/12 after 25-35 s, but 22 lanes took ~25 s and a replaced lane stayed `starting` >100 s in another run); `cirquora system restore --dry-run --platform macos` run unprivileged exits 10 when the helper is installed (it cannot read the root-only state dir; the dry run should not need it); `cirquora status` and the other non-`system` commands still talk to the per-user daemon, not the service.
* Saved lane count persists: `connect` without `--lanes` reuses the last chosen count (a 12-lane expectation after a `--lanes 8` run is wrong by design).

---

# Linux x86_64 verification (amd64 emulation on Apple Silicon / OrbStack)

Scripts: `scripts/linux/` (`01-sync-source` ... `06-systemd`, `common.sh`, `Dockerfile.builder`, `cleanup.sh`).
Everything runs with `--platform linux/amd64` (Rosetta emulation). Source = `git archive HEAD` (commit 9b1ae4f) copied to volume `cqx86-src`;
caches: volumes `cqx86-cargo`, `cqx86-target`, `cqx86-tauri-target`, `cqx86-rustup`; outputs in `cqx86-out`. Remove all with `scripts/linux/cleanup.sh`.

## Commands and results

| # | Command | Result |
|---|---------|--------|
| 0 | `docker build --platform linux/amd64 -t cqx86-builder -f scripts/linux/Dockerfile.builder scripts/linux && scripts/linux/01-sync-source.sh` | ok |
| 1 | `scripts/linux/02-build-test.sh test` (`cargo test --workspace --all-features --no-fail-fast`, `CIRQUORA_TEST_TIMEOUT_SCALE=4`) | 36 test binaries; all pass except 1 (see below); previous run: 456 tests passed |
| 2 | `scripts/linux/02-build-test.sh release` (`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`) | ok, ELF x86-64 stripped, `cirquora 0.1.0` |
| 3 | `scripts/linux/03-tauri-bundles.sh` (`cargo tauri build --bundles deb,rpm,appimage`, `APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=true`) | `Cirquora_0.1.0_amd64.deb` 17.1 MiB, `Cirquora-0.1.0-1.x86_64.rpm` 17.1 MiB, `Cirquora_0.1.0_amd64.AppImage` 106 MiB |
| 4 | `scripts/linux/04-install-tests.sh debian12 / ubuntu2404 / fedora / appimage` | see below |
| 5 | `scripts/linux/05-docker-image.sh linux/amd64 "-e TMPDIR=/run/cirquora"` and `linux/arm64` | see below |
| 6 | `scripts/linux/06-systemd.sh` | see below |

### 1. Tests under emulation
Only failure: `cirquora-daemon --test geoip :: auto_update_off_stays_offline_until_check_now_and_direct_mode_is_explicit`
(`direct mode does not touch the Tor client`, left: 2 right: 0). Reproducible: 4 of 5 runs fail under amd64 emulation, 5 of 5 pass natively (macOS arm64).
Cause: a test race, not an emulation timeout and not fixed by `CIRQUORA_TEST_TIMEOUT_SCALE`. `Manager::open` starts the GeoIP updater with the default
`geoip_auto_update=true` / via Tor; the test turns it off with `set_settings` only afterwards. When the runtime is slow the first Tor fetch has already
connected (`engine.connects == 2`). Fix for the test: pass `geoip_auto_update=false` + `GeoipVia::Direct` in the config given to `Manager::open` instead of `set_settings` after open
(or have `set_settings` cancel an in-flight Tor fetch).
An earlier run on an older snapshot also failed `ipc_roundtrip::event_stream_delivers_status_engine_activity`; it passed on HEAD 9b1ae4f (deflaked).

### 4. Clean-container installs (bundles from step 3, daemon/CLI from step 2)
| Distro | install | desktop file / icons | deps | daemon (default engine Arti) + 2 endpoints + `curl --socks5-hostname` |
|---|---|---|---|---|
| Debian 12 | `apt-get install ./Cirquora_0.1.0_amd64.deb` ok | `Cirquora.desktop` passes `desktop-file-validate`; icons 32/128/256@2 in hicolor | Depends: libayatana-appindicator3-1, libwebkit2gtk-4.1-0, libgtk-3-0; `ldd` no missing | ready in 3 s, both ports `{"IsTor":true}` |
| Ubuntu 24.04 | same, ok | valid | same, none missing | ready in 2 s, both `IsTor:true` |
| Fedora (latest) | `dnf install Cirquora-0.1.0-1.x86_64.rpm` ok | valid | Requires: libayatana-appindicator3.so.1, libgtk-3.so.0, libwebkit2gtk-4.1.so.0 | ready in 4 s, both `IsTor:true` |
| AppImage (extracted, Debian 12) | runs under xvfb | desktop file ok | none missing | desktop app starts, Arti `Tor client ready` |

Notes: the deb/rpm ship only `/usr/bin/cirquora-desktop` (+ icons, desktop file, gst plugin); the `cirquora` CLI and `cirquora-daemon` are NOT in the packages,
so `cirquora --version` was run from the step-2 binaries (`cirquora 0.1.0`, `cirquora-daemon 0.1.0`). The desktop app under xvfb (12 s, no D-Bus session) starts the Arti engine
(`manager opened ... engine Arti`, `Tor client ready` on Debian 12/AppImage); only the expected appindicator "no session bus" warnings. A `dpkg -I` "Maintainer: cirquora" is a placeholder.
AppImage emits a harmless warning about `APPDIR` being set without being detected as AppImage (because `APPIMAGE_EXTRACT_AND_RUN=1`).

### 5. Headless Docker image (root `Dockerfile`)
| | amd64 | arm64 (native) |
|---|---|---|
| build | ok (43 MB content) | ok (189 MB on disk) |
| user | `10001:10001` non-root | same |
| healthcheck (`cirquora status`) | healthy | healthy |
| `--read-only --cap-drop ALL --no-new-privileges --tmpfs /run/cirquora` | **fails without workaround**: `cannot bind IPC endpoint: Read-only file system`; healthy with `-e TMPDIR=/run/cirquora` (or `--tmpfs /tmp`) | healthy with the same workaround |

Root cause (outside the scope of this run): `crates/cirquora-ipc/src/transport.rs::unix::own_uid()` learns the uid by creating a file in `std::env::temp_dir()`.
Minimal fix (Linux, no temp file):
```rust
// at the top of own_uid(), after the OnceLock check:
#[cfg(target_os = "linux")]
if let Ok(m) = std::fs::metadata("/proc/self") { return Ok(*UID.get_or_init(|| m.uid())); }
```
The headless `docs`/`deploy/docker-compose.example.yml` should otherwise add `tmpfs: /tmp` or `TMPDIR` until that lands.

### 6. systemd (`deploy/cirquora.service`, Debian 12 container with systemd 252, `--privileged --cgroupns=host`)
- `systemd-analyze verify`: exit 0; `systemd-analyze security`: exposure 1.4 OK.
- `systemctl start cirquora`: active (running), `/run/cirquora` 0700 cirquora, socket 0600, `cirquora status` as the service user works (engine arti bootstrapping), `systemctl stop` -> inactive, clean shutdown.
- Emulation artifact: under Rosetta, the unit's `ProcSubset=pid`/`ProtectKernelTunables` hides `/proc/sys/vm/mmap_min_addr`, which Rosetta reads; the daemon dies with SIGTRAP. The script applies a drop-in (`ROSETTA_DROPIN=1`, default) relaxing these. On real x86_64 hardware run with `ROSETTA_DROPIN=0` to test the unit as shipped (not done here).

## Infrastructure notes
- A concurrent cleanup removed the builder image and base images once mid-run; scripts are idempotent, rebuild takes ~3 min.
- `rust-toolchain.toml` (`channel = "stable"`, components rustfmt/clippy) makes rustup download a newer toolchain inside the container each run; `common.sh` now mounts `cqx86-rustup` on `/usr/local/rustup` as cache (an earlier run failed with "No space left on device" while downloading it into the container layer).
- `05-docker-image.sh` builds from `git archive HEAD` (a half-edited working tree with a stale `Cargo.lock` broke `--locked`); `SYNC_MODE=worktree` restores the old behaviour.
- Not verified: real x86_64 hardware, AppImage launching a visible window (only xvfb), `rpm` signature (none), desktop app with a D-Bus session.
