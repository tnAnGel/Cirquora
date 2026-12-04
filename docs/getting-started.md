# Getting started

Cirquora is **pre-alpha and has no releases yet**: you build it from source. This page takes you from a clean checkout to a working local proxy. Only macOS (Apple Silicon) has been verified for the desktop app; the daemon and CLI were also run in Linux containers; for other systems the steps are what the build tooling documents, marked as untested.

## Contents

- [What you need](#what-you-need)
- [Install per operating system](#install-per-operating-system)
- [Path 1: desktop app](#path-1-desktop-app)
- [Path 2: daemon and CLI](#path-2-daemon-and-cli)
- [Docker](#docker)
- [Run as a service (systemd)](#run-as-a-service-systemd)
- [Your first request](#your-first-request)
- [Where data lives](#where-data-lives)
- [Uninstalling](#uninstalling)
- [Next steps](#next-steps)

## What you need

| Tool | Version | For |
|---|---|---|
| Rust | stable (see `rust-toolchain.toml`); MSRV 1.94 | everything |
| Node.js | current LTS | desktop UI |
| Tauri CLI | `^2` (`cargo install tauri-cli --version "^2" --locked`) | desktop app |
| `tor` binary, >= 0.4.7 | optional | only if you choose the C Tor backend |
| `curl` | any | trying the proxy |

The default backend is **Arti**, which is compiled in; no separate Tor install is needed.

## Install per operating system

| OS | Status | Notes |
|---|---|---|
| macOS (Apple Silicon) | **Verified** (development platform) | Xcode Command Line Tools. Daemon, CLI and a debug desktop build were run. Intel macOS: untested. |
| Linux (x86_64, ARM64) | Daemon and CLI run in Debian 12 containers (live Arti; x86_64 under emulation); desktop app started under Xvfb; **no real desktop session** | A C toolchain and `pkg-config`; the desktop app additionally needs WebKitGTK 4.1, libsoup 3, librsvg and appindicator development packages (see the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/)). The daemon and CLI need no GUI packages. |
| Windows 10/11 (x86_64, ARM64) | Cross-compiled only, **never run** | MSVC Build Tools and the WebView2 runtime for the desktop app. The IPC named-pipe transport has never run on Windows. |

Pre-built installers (DMG, NSIS, MSI, AppImage, DEB, RPM) are targeted by the release workflow but **no release has been published**. See [installing.md](installing.md) for the verification matrix and [release-process.md](release-process.md).

Get the source:

```sh
git clone <repository-url> Cirquora
cd Cirquora
```

## Path 1: desktop app

```sh
cd apps/desktop/ui && npm ci          # once
cd ../src-tauri
cargo install tauri-cli --version "^2" --locked   # once
cargo tauri dev                       # development window
cargo tauri build                     # platform bundle (see docs/building.md)
```

0. Optional: the first screen is **Home**. Choose *Proxy pool* and press **Connect** to start the engine and your proxies in one step. *Whole system* needs the privileged helper and is experimental ([system-mode.md](system-mode.md)).
1. Open **Overview** and press **Start engine**. Arti bootstraps in a few seconds to under a minute on a first run.
2. Open **Proxies -> New proxy**, give it a name, press **Suggest free port**, create it. For a whole pool use the arrow next to **New proxy** -> **New group of proxies...** and create up to 200 in one go (see [creating a pool](user-guide.md#creating-a-pool)).
3. Press the play icon on its row. The status goes Starting, Ready, Healthy; the exit IP and country appear after the first probe.
4. Copy the endpoint (`127.0.0.1:PORT`) from the row menu or the inspector and use it as a SOCKS5 or HTTP proxy.

Run mode (Settings -> General): **Desktop** stops all endpoints when you close the window; **Background** starts a daemon that keeps them running, and the window then talks to it over IPC. A change applies at the next start. For the full tour see the [user guide](user-guide.md).

## Path 2: daemon and CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon          # foreground; Ctrl-C or `cirquora daemon stop` to stop
```

In another terminal:

```sh
alias cirquora=target/release/cirquora
cirquora status
cirquora config import pool.json        # create endpoints from a profile (see below)
cirquora start --all                    # also starts the Tor engine if it is stopped
cirquora list
```

`start --all` prints one line per endpoint (`ok    pool-1 (127.0.0.1:10801) -> ready`); a few seconds later `list` shows them `healthy` with exit country, exit IP and `unique`. Rotate one with `cirquora rotate pool-1`. The commands in this section and in the [CLI reference](cli.md) were run against a real daemon (mock engine, fake exit IPs).

The CLI has no "create endpoint" command: endpoints are created in the UI or by importing a profile. A minimal profile with three endpoints:

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":10802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":10803,"protocol":"http_connect"}]}
```

Validate it first with `cirquora config validate pool.json` or `config import pool.json --dry-run`. Profile fields are in the [configuration reference](configuration.md). Ports must be 1024 or higher.

The daemon flags are `--data-dir`, `--engine`, `--tor-bin`, `--socket`, `--log` (RUST_LOG syntax). The daemon, the CLI and the desktop app all honour `CIRQUORA_SOCKET` (precedence: `--socket` flag, then the variable, then the per-user default), so one exported variable keeps them in agreement. The engine defaults to the one stored in settings (Arti on a fresh install). To use the C Tor backend, see [Choosing a backend](#choosing-a-backend).

### Choosing a backend

```sh
cirquora config set engine c_tor     # or: arti
```

C Tor needs a separately installed `tor` binary (0.4.7 or newer; `brew install tor`, `apt install tor`, ...). Cirquora looks for it, in this order, at `cirquora-daemon --tor-bin PATH` (use it with `--engine ctor`, which spells the engine without the underscore), the `CIRQUORA_TOR_BIN` environment variable (an absolute path to a non-world-writable executable), then `PATH`. If it is missing the engine ends in *Failed* when started, for example `engine error: tor binary /nonexistent/tor: No such file or directory`, and `cirquora status` shows it; endpoints stay stopped until you fix it and start the engine again. Stop and start the engine (or restart the daemon) after changing it. C Tor keeps its state in `<data_dir>/ctor`. Differences are in the README [comparison](../README.md#arti-vs-c-tor).

## Docker

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  --tmpfs /tmp \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

The image runs as uid 10001, uses `/var/lib/cirquora` as the data directory and `/run/cirquora/cirquora.sock` as the socket, and has a `HEALTHCHECK` that runs `cirquora status`. An example Compose file is [`deploy/docker-compose.example.yml`](../deploy/docker-compose.example.yml).

**Reaching endpoints from the host.** Endpoints listen on `127.0.0.1` *inside the container*, which the host cannot reach. To use them from the host you must give the endpoint a non-loopback listen address with `allow_external: true` and an `auth` entry (the password is read from the keychain or from `CIRQUORA_SECRET_<REF>`, see [configuration](configuration.md#secrets)), publish the port, and **bind the published port to the host's loopback** (`-p 127.0.0.1:10801:10801`). Do not publish proxy ports on all interfaces. The Docker image was built and smoke-tested once with the (now development-only) mock engine; running it against real Tor in a container has not been verified here.

## Run as a service (systemd)

[`deploy/cirquora.service`](../deploy/cirquora.service) is a hardened example unit: dedicated `cirquora` user, `StateDirectory`, a `RuntimeDirectory` for the socket, sandboxing options. It has **not been run on a real systemd host**. Review it, install the binary at the path used in `ExecStart`, and adjust.

## Your first request

Use `socks5h` (the `h` makes curl send the hostname to the proxy, so DNS is resolved at the exit relay):

```sh
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# {"IsTor":true,"IP":"..."}
```

For an HTTP CONNECT endpoint: `curl -x http://127.0.0.1:10803 https://api.ipify.org`. More recipes (browsers, Python, Node, proxychains, containers) are in [using-with-other-software.md](using-with-other-software.md).

## Where data lives

| OS | Default data directory |
|---|---|
| macOS | `~/Library/Application Support/Cirquora` |
| Linux | `$XDG_DATA_HOME/cirquora` (usually `~/.local/share/cirquora`) |
| Windows | `%APPDATA%\Cirquora` |

Override with `CIRQUORA_DATA_DIR` or the daemon's `--data-dir`. It holds `cirquora.db` (settings, endpoints, groups, bounded activity log), the engine state (`arti/` or `ctor/`), `api-token` (only if the API is enabled) and, for the desktop app, `shell.json`. The IPC socket is in a per-user runtime location (or `--socket`). `cirquora config path` prints the CLI's view of these paths; note that it does not know about a daemon started with a custom `--data-dir`.

## Uninstalling

Stop the daemon (`cirquora daemon stop`), delete the application and its data directory. Listener passwords stored in the OS keychain use the service name `dev.cirquora.app`; delete those entries separately.

## Next steps

- [User guide](user-guide.md): every screen (Home, Lanes, Statistics, ...), unique IPs and rotation, geo profiles.
- [Whole-system mode](system-mode.md) (experimental): send the whole computer through Tor with a kill switch. Needs a privileged helper; verified only in a Linux container lab, never on macOS or Windows.
- [Using the pool with other software](using-with-other-software.md).
- [Troubleshooting and FAQ](troubleshooting.md).
