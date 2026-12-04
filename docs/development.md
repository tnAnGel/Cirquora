# Development guide

How to build, test, benchmark and extend Cirquora. Prerequisites and platform packages are in [building.md](building.md); contribution rules are in [CONTRIBUTING.md](../CONTRIBUTING.md).

## Contents

- [Repository layout](#repository-layout)
- [Cargo features](#cargo-features)
- [Build and run](#build-and-run)
- [Running a daemon without Tor (mock engine)](#running-a-daemon-without-tor-mock-engine)
- [Tests](#tests)
- [Frontend](#frontend)
- [Benchmarks](#benchmarks)
- [Live-network scripts](#live-network-scripts)
- [Terminology and style rules](#terminology-and-style-rules)
- [Documentation changes](#documentation-changes)

## Repository layout

| Path | What |
|---|---|
| `crates/*` | The root Cargo workspace: core, engine trait and backends, proxy, health, metrics, storage, IPC, daemon, CLI ([crate table](architecture.md#crates)) |
| `apps/desktop/src-tauri` | Tauri 2 shell; its own workspace and lockfile with path dependencies on `crates/*` |
| `apps/desktop/ui` | React 19, TypeScript, Vite, Tailwind v4 UI ([UI README](../apps/desktop/ui/README.md)) |
| `benchmarks/` | Standalone benchmark harness (not a workspace member) |
| `tests/e2e/` | Standalone end-to-end, failure-injection and security regression tests that spawn the real daemon and CLI |
| `scripts/` | Live-network and config validation scripts |
| `deploy/` | Example systemd unit and Compose file |
| `docs/` | Documentation; `docs/design-notes.md` design choices; `docs/i18n/<lang>/` translations mirror this tree |

## Cargo features

| Crate | Feature | Meaning |
|---|---|---|
| `cirquora-daemon` | `arti` (default) | Compile the Arti backend |
| `cirquora-daemon` | `ctor` (default) | Compile the C Tor backend (needs `tor` at run time) |
| `cirquora-daemon` | `keychain` (default) | OS keychain secret resolver |
| `cirquora-daemon` | `http-api` | Optional loopback HTTP API ([api.md](api.md)) |
| `cirquora-daemon`, `cirquora-engine` | `mock-engine` | Fake engine for tests and development, never in release builds |

Check feature combinations you touch, for example `cargo clippy -p cirquora-daemon --all-targets --features http-api -- -D warnings` (CI runs this).

## Build and run

```sh
cargo build --workspace                       # debug
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
cargo run -p cirquora-cli -- --help
cargo run -p cirquora-daemon -- --help
```

Desktop app: `cd apps/desktop/src-tauri && cargo tauri dev` (needs `npm ci` in `../ui`). UI only, in a browser, with a simulated backend: `cd apps/desktop/ui && npm run dev` (port 1420). The simulated backend is development-only, labelled "dev backend" in the UI, and tree-shaken out of production builds. URL knobs: `?proxies=N` (0 = empty), `?engine=stopped|failed`, `?log=N`, `?countries=none|error`.

## Running a daemon without Tor (mock engine)

For development and UI/CLI work without touching the Tor network:

```sh
cargo run -p cirquora-daemon --features mock-engine -- --engine mock \
  --data-dir /tmp/cq-dev --socket /tmp/cq-dev/d.sock
# in another terminal
cargo run -p cirquora-cli -- --socket /tmp/cq-dev/d.sock status
```

The socket directory must be owned by you with mode 0700 and the path short (see [troubleshooting](troubleshooting.md#the-cli-says-the-daemon-is-not-running-exit-3)). Mock exits are fake addresses (`198.18.0.0/15`) and endpoints cannot reach the real internet.

## Tests

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked                    # mock engine only, no network
cargo test -p cirquora-daemon --features http-api  # HTTP API tests

# standalone crates
cargo test --manifest-path tests/e2e/Cargo.toml
cargo test --manifest-path benchmarks/Cargo.toml
# desktop shell
cd apps/desktop/src-tauri && cargo test            # includes a test that diffs the UI's commands against the shell's invoke_handler
# frontend
cd apps/desktop/ui && npm run lint && npm run typecheck && npm test && npm run build
```

Rules: tests must not depend on the public Tor network (use the mock engine or the in-process fake C Tor control port); live tests are opt-in and marked `#[ignore]`:

```sh
cargo test -p cirquora-engine-arti --test live -- --ignored --nocapture
cargo test -p cirquora-engine-ctor --test live -- --ignored --nocapture   # needs tor installed
```

Many daemon and CLI integration tests are gated to Unix. Every fixed bug gets a regression test; the end-to-end suite holds the cross-crate ones (`tests/e2e/tests/`: lifecycle, failure injection, security, flush semantics, IPC client leak).

## Frontend

Scripts: `npm run dev|build|lint|typecheck|test`. Design tokens live in `src/theme/tokens.css` only; components never use raw colours ([design notes](design-notes.md#ui-stack-and-design-tokens)). User-facing strings go in `src/i18n/en.ts` (source of truth for keys) and `ru.ts`, which must satisfy the same shape. The UI's IPC contract and the layout are described in the [UI README](../apps/desktop/ui/README.md). Include screenshots in light and dark in UI pull requests.

## Benchmarks

```sh
cd benchmarks
cargo run --release -- run                       # all sizes, 5 repeats
cargo run --release -- run --counts 10,100 --repeats 3
```

It runs the real manager on the mock engine with loopback clients, each (N, repeat) in a fresh process, and writes `benchmarks/results/bench-<date>-<commit>.{json,md}`. It measures Cirquora's overhead only, never Tor. Results, hardware and the methodology are in [performance.md](performance.md). Do not quote benchmark numbers as Tor performance, and record commit, hardware and parameters with any new result.

## Live-network scripts

All of these talk to the **public Tor network**, are never run in CI, use temporary data directories, and clean up after themselves. Run them sparingly.

| Script | What it does | Env |
|---|---|---|
| `scripts/smoke-live-tor.sh` | Builds, starts a daemon, 2 endpoints, one HTTPS request through each | `SMOKE_PROFILE`, `CARGO_TARGET_DIR` |
| `scripts/live-tor-10.sh` | 10 endpoints: exit-IP rounds, 240 s of keep-alive connections, strict `DE` and unavailable-country geo checks, graceful stop | `ROUNDS`, `ROUND_GAP`, `HOLD_SECS`, `HOLD_PERIOD`, `BASE_PORT`, `LIVE_PROFILE` |
| `scripts/live-tor-pool.sh` | Unique-exit pool: 20 endpoints, New IP, auto-rotation, strict-`DE` pool | `ENGINE`, `POOL_N`, `GEO_N`, `BASE_PORT`, `AUTO_SECS`, `LIVE_PROFILE` |
| `scripts/validate-config-files.sh` | YAML parse of workflows and deploy examples, OpenAPI lint (needs PyYAML, `npx`) | `SKIP_OPENAPI_LINT=1` |

The first three need `curl` and `python3`. Their last output block is JSON with the results; IPs are masked. Published results are in [arti-backend-notes.md](arti-backend-notes.md).

## Terminology and style rules

Use the terms in [architecture.md](architecture.md#terminology) consistently: **proxy endpoint**, **Tor client**, **circuit**, **stream**, **exit relay**, **exit IP** are different things. 1000 endpoints are not 1000 circuits or 1000 unique IPs. Do not state performance, security or platform-support claims without a measurement or a verification you can cite. No telemetry, no silent direct-connection fallback, loopback by default.

## Documentation changes

- File names are stable and kebab-case: translators mirror `docs/` under `docs/i18n/<lang>/`. Do not rename files; add new ones sparingly.
- Every document starts with a purpose line and has a contents list when longer than a screen.
- Commands in the docs should be runnable; mark anything unrun as such.
- Relative links must resolve; check with a link checker before sending a change.
