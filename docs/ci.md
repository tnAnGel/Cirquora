# Continuous integration

Workflows live in `.github/workflows/` and are written for **GitHub Actions**. They execute on GitHub, or on an Actions-compatible runner. **None of them has run on a runner yet.** What was verified: `actionlint` is clean for all five files, `shellcheck` is clean for `scripts/release/*.sh`, and the commands the jobs run were executed on a macOS arm64 machine (see [Verified locally](#verified-locally-and-what-only-the-first-run-can-show)).

## Hosting note

On Gitea/Forgejo (`act_runner`) expect to change: `runs-on` labels, the ARM and macOS jobs (no hosted equivalents), the `gh api` release calls in `release.yml`, the ghcr login in `docker.yml`, and `actions/attest-build-provenance` (GitHub-only). `scripts/build.sh` / `build.bat` are the host-independent way to build locally ([building.md](building.md)).

## Workflows

| File | Trigger | Purpose |
| --- | --- | --- |
| `ci.yml` | push to `main`, pull requests, manual | Gate for merges: Linux, macOS, Windows |
| `nightly.yml` | cron (nightly and weekly), manual | Live Tor smoke, short fuzz run, ARM/Intel test runs (public repos), advisory re-check; never blocking |
| `release.yml` | tag `[0-9]+.[0-9]+.[0-9]+*` (no leading `v`), manual (dry run by default) | Every installer and archive for every OS/arch, checksums, one GitHub Release |
| `docker.yml` | called by `release.yml` for tags, Docker-related PR paths, manual | Image build and smoke test; push to ghcr on tags |

### ci.yml jobs

- **workflows**: actionlint (docker image `rhysd/actionlint`, pinned tag) and YAML parsing of workflows, templates and config examples.
- **versions**: `scripts/release/check-version.sh` (every declared version agrees: Cargo manifests and lockfiles, `tauri.conf.json`, `package.json` and its lock, `docs/openapi.yaml`), shellcheck of the release scripts, sanity checks of the asset list.
- **msrv**: `cargo +1.94 check --workspace --all-targets --locked` (the manifests declare `rust-version = "1.94"`).
- **rust** (matrix `ubuntu-24.04`, `macos-14`, `windows-latest`): `cargo fmt --check`, clippy `-D warnings` with `--all-features` and with default features, `cargo test --workspace --all-features --locked`, and (Linux only) `cargo doc` with warnings denied. The network tests (`crates/cirquora-engine-arti/tests/live.rs`, `crates/cirquora-engine-ctor/tests/live.rs`, the keychain test) are `#[ignore]`d in the code, so `cargo test` never touches the public Tor network. **The Windows test step is `continue-on-error`** (matrix field `test_experimental: true`) because the suite has never been run on Windows: a red step there is reported but does not block. When it has been green once, set the field to `false`.
- **standalone**: `benchmarks/` and `tests/e2e/` (own workspace and lockfile): fmt, clippy, tests.
- **desktop-shell** (same three OSes): builds the UI first (`generate_context!` needs `frontendDist`), then fmt, clippy, tests of `apps/desktop/src-tauri`; installs the Tauri Linux system packages (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libxdo-dev`, `libssl-dev`, `patchelf`).
- **build-script** (same three OSes): `scripts/build.sh|bat --list`, `all --selftest`, then a real `daemon cli` build through the script.
- **frontend**: `npm ci`, lint, typecheck, test (vitest), build in `apps/desktop/ui` (Node 22).
- **cargo-deny** (root and `apps/desktop/src-tauri` lockfiles), **cargo-audit** (four lockfiles), **npm-audit**: supply-chain checks (policy in `deny.toml`; the two `--ignore` ids of `cargo audit` must match its documented ignores).
- **ci-ok**: one aggregate check (`CI result`) to require in branch protection.

Common settings: `permissions: contents: read`, per-ref `concurrency` with cancel-in-progress, `timeout-minutes` on every job, every third-party action pinned to a full commit SHA with a version comment, `Swatinem/rust-cache` for Rust, npm cache keyed by `package-lock.json`, `--locked` everywhere cargo can take it.

### Runner matrix

| Label | Arch | Where used | Blocking |
| --- | --- | --- | --- |
| `ubuntu-24.04` | x86_64 | ci.yml | yes |
| `macos-14` | arm64 | ci.yml; release (arm64 native, x86_64 cross-compiled) | yes |
| `windows-latest` | x86_64 | ci.yml; release | yes (Windows test step: no, see above) |
| `ubuntu-22.04` | x86_64 | release (glibc 2.35 baseline for the Linux packages) | yes |
| `ubuntu-22.04-arm`, `ubuntu-24.04-arm` | arm64 | release (22.04); nightly (24.04) | release: yes; nightly: no |
| `macos-15-intel` | x86_64 | nightly only | no. `macos-13` was retired by GitHub, so the Intel Mac release build is cross-compiled on `macos-14` |
| `windows-11-arm` | arm64 | release (best effort), nightly | no |

ARM Linux/Windows runners are free only for **public** repositories; on a private repository they need paid larger runners and the job would queue indefinitely. That is why they are not in the per-push matrix of `ci.yml` (a queued job would keep every run pending), why the nightly ARM job is skipped on private repositories, and why `release.yml` assumes a public repository (the Linux arm64 release legs are required). Re-check the labels before relying on them; `actionlint` knows the labels of its own release date.

### nightly.yml

- `live-tor-smoke` runs `scripts/smoke-live-tor.sh` against the public Tor network; allowed to fail.
- `fuzz-quick` runs `tests/fuzzlike` (`cargo test --release`, `PROPTEST_CASES`, `FUZZLIKE_SECONDS`) if that crate exists, otherwise prints a notice and skips.
- `rust-extra-runners` runs `cargo test --workspace` on Linux arm64, macOS Intel and Windows arm64 (public repositories only; informational).
- `audit` re-runs cargo-deny advisories, cargo-audit and npm audit.

## Release workflow in one paragraph

A tag such as `0.9.8` or `0.9.8-beta.1` starts `release.yml`: `meta` validates the tag and every declared version, then the `cli` and `desktop` matrices build, the `sbom` job runs, `assemble` collects everything under stable names, refuses to continue if a required file is missing, writes `SHA256SUMS`; `publish` creates a draft release, uploads, re-reads the asset list from the API, then publishes. Details, secrets, and the first-run checklist: [release-process.md](release-process.md).

## Supply chain hardening

- **SHA pinning**: all actions in `ci.yml`, `nightly.yml`, `docker.yml` and `release.yml` use `owner/name@<40-hex sha> # vX.Y.Z`. The SHAs were resolved with `git ls-remote` and re-checked to exist on 2026-12-04. `dtolnay/rust-toolchain` has no version tags: it is pinned to the tip of its `stable` branch and passes `toolchain: stable` explicitly (a SHA ref no longer implies the toolchain). Dependabot (`.github/dependabot.yml`) bumps the pins; review the diff of each bump. The Tauri CLI is installed from npm at an exact version (`@tauri-apps/cli@2.13.0`, the version in `docs/building.md`).
- **Checkouts** use `persist-credentials: false`; no workflow uses `pull_request_target`. Event data (tag names, inputs) reaches shell code only through `env:` and after the tag has been validated against a strict pattern.
- **Permissions**: workflow default `contents: read`; `contents: write` only on the `publish` job; `id-token`/`attestations: write` only on `attest`; `packages: write` only on the docker call. No secret is echoed.
- **Release secrets**: none is required. Optional signing secrets exist only on the steps that use them; job env holds only booleans. `npm ci` runs with `--ignore-scripts`.
- **Residual risk**: when the optional Apple secrets are configured, the "Build installers" step compiles the Rust workspace (`build.rs`, proc macros of locked dependencies) with them in its environment, because `tauri build` compiles and signs in one command. Mitigations: `Cargo.lock` is committed and `--locked`, `cargo deny`/`cargo audit` run in CI.

## Verified locally, and what only the first run can show

Verified on macOS arm64 (2026-12-04): `actionlint` (v1.7.12) on all workflows; `shellcheck` on `scripts/release/*.sh`; `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features --locked -D warnings` and with default features; `cargo test --workspace --all-features` (stale tests were fixed: two in `cirquora-cli` and one in the desktop shell predated the proxy-pool "needs an endpoint" rule, one in `cirquora-stats` predated storage migration 0005); desktop-shell fmt, clippy and tests; UI `npm ci`, lint, typecheck, test (534), build; `cargo deny check` for both lockfiles; `cargo audit` for four lockfiles; `npm audit`; `scripts/build.sh --list` and `all --selftest`; `scripts/release/check-version.sh` (pass, wrong tag, `v` prefix), `extract-notes.sh`, `expected-assets.sh`; the macOS arm64 release path end to end (`cargo build --release`, `package-cli.sh --smoke`, `build-desktop.sh` with the helper binaries and `collect-desktop.sh`).

Only a real run can confirm: Linux and Windows builds of every step, the ARM runners, Tauri bundling of AppImage/RPM/NSIS/MSI on those OSes, the cross-compiled macOS Intel bundle, the cache behaviour, the GitHub API calls of the publish job, attestations, and the ghcr push. First-run checklist: [release-process.md](release-process.md#first-run-checklist).

## Running the checks locally

`actionlint` for workflows (`brew install actionlint`); the commands in each job are the same you run by hand ([development.md](development.md#tests)); `scripts/build.sh check` runs fmt, clippy, tests and the UI checks of the host. Dependabot (`.github/dependabot.yml`) updates cargo (4 manifests), npm, Docker and Actions weekly.
