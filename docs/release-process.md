# Release process

How a release is prepared, built, published and verified. **No release has been published yet and the release workflow has never run on a GitHub runner**: it was linted with `actionlint`, and its scripts and the macOS arm64 path were exercised locally ([ci.md](ci.md#verified-locally-and-what-only-the-first-run-can-show)). Treat this page as the intended procedure and use the [first-run checklist](#first-run-checklist) for version 0.9.8.

## Contents

- [Principles](#principles)
- [Tags and versions](#tags-and-versions)
- [Checklist](#checklist)
- [What the workflow does](#what-the-workflow-does)
- [First-run checklist](#first-run-checklist)
- [Secrets, settings and signing](#secrets-settings-and-signing)
- [Verification before and after publishing](#verification-before-and-after-publishing)
- [Versioning](#versioning)

## Principles

- The first public version, **0.9.8**, is a beta: it is published as a GitHub pre-release (every version below 1.0.0, and every version with a suffix, is).
- A platform is listed as supported only if **this exact build** was installed on real hardware or a clean VM of that platform and the core scenarios were run (start, create an endpoint, proxy a request, stop cleanly). The release notes say what is and is not verified; the file list is not a support claim.
- No half-published release: the workflow creates a **draft**, uploads everything, re-reads the asset list from the API, and only then publishes. Any failure leaves a draft you can inspect or delete. Two ways to release: push the tag and let the workflow create the page, or publish the page yourself with the tag and let the workflow attach the files.
- Nothing needs a signing certificate. Builds are unsigned (macOS: ad-hoc), and the docs say so ([installing.md](installing.md#unsigned-builds-gatekeeper-and-smartscreen)). Signing is claimed only when the credentials were actually used.
- Checksums protect against corruption, not against a compromised release page.

## Tags and versions

- Tags have **no leading `v`**: `0.9.8`, `0.9.8-beta.1`. The workflow trigger is `[0-9]+.[0-9]+.[0-9]+*`; the first job then enforces the strict form `MAJOR.MINOR.PATCH` or `MAJOR.MINOR.PATCH-prerelease` and fails on anything else (`v0.9.8`, `0.9.8x`).
- The tag must **equal** the declared version everywhere, checked by `scripts/release/check-version.sh <tag>` (also run without a tag by CI on every push): root `Cargo.toml` `[workspace.package]` (all crates inherit it), `apps/desktop/src-tauri/Cargo.toml`, `tauri.conf.json`, `apps/desktop/ui/package.json` and `package-lock.json`, `docs/openapi.yaml`, the standalone crates `benchmarks/`, `tests/e2e/`, `tests/fuzzlike/`, every first-party package in the five `Cargo.lock` files, and a `## [<version>]` section in `CHANGELOG.md` (its body becomes the release notes).
- Pre-release suffixes: the Windows **MSI is not built** for a version with a suffix (WiX requires a numeric version); the NSIS setup is. The expected asset list adapts automatically.
- Pre-release flag: set when the major version is 0 or the version has a suffix.

## Checklist

1. Update `CHANGELOG.md`: move `Unreleased` entries into a new `## [X.Y.Z] - date` section (summary, honest limits, details).
2. Bump versions consistently (everything in the list above): edit the manifests, then `cargo update --workspace --offline` in the root, `apps/desktop/src-tauri`, `benchmarks`, `tests/e2e` and `tests/fuzzlike`, and `npm version X.Y.Z --no-git-tag-version` in `apps/desktop/ui`. Run `scripts/release/check-version.sh X.Y.Z`.
3. Run the full local gate: `cargo fmt`, clippy with `-D warnings`, `cargo test --workspace --locked`, the standalone crates, the desktop shell tests, and the frontend lint, typecheck, test and build ([development guide](development.md#tests)); `scripts/build.sh check` does the host part.
4. Re-run `cargo deny check`, `cargo audit` and `npm audit --omit=dev`; review new advisories.
5. Re-read [security.md](security.md) and review Tauri capabilities and the CSP.
6. Run the relevant live scripts on at least one platform and record results ([development guide](development.md#live-network-scripts)); update [performance.md](performance.md) and the backend notes only with measured results.
7. Whole-system mode stays **experimental**: call a platform supported for it only if its leak suite or acceptance checklist passed on a real system ([roadmap](roadmap.md#not-done)). The macOS and Linux bundles carry the helper binaries; Windows bundles do not (the Wintun pin in `crates/cirquora-netd/src/windows/pin.rs` is empty), and the notes say so.
8. Dry run first: Actions, **Release**, **Run workflow**, `tag` = the version, `dry_run` = checked (the default). Everything is built and uploaded as workflow artifacts (`release-assets`), nothing is published. Download and try a file or two.
9. Commit, then `git tag X.Y.Z && git push origin X.Y.Z` on the GitHub repository (or push the tag from the mirror). The release workflow does the rest.
10. Open the release, read the notes, install on the platforms you can ([verification](#verification-before-and-after-publishing)), and edit the notes if you verified something the template does not say.

## What the workflow does

`.github/workflows/release.yml` targets **GitHub Actions** (the project's canonical remote is a private self-hosted git; the workflow runs once the repository is on GitHub, see [ci.md](ci.md#hosting-note)). Trigger: push of a tag matching `[0-9]+.[0-9]+.[0-9]+*`, or a manual run with `tag` and `dry_run`.

1. **meta**: the tag form, `check-version.sh <tag>`, the changelog section; computes the pre-release flag and whether to publish (a manual run with `dry_run` publishes nothing).
2. **cli** (matrix, one archive per target): `cargo build --release --locked -p cirquora-daemon -p cirquora-cli` and `scripts/release/package-cli.sh`, which runs `--version` of both binaries from the unpacked archive on native runners. Targets: Linux x86_64 (`ubuntu-22.04`), Linux arm64 (`ubuntu-22.04-arm`), macOS arm64 (`macos-15`), macOS x86_64 (cross-compiled on `macos-15`; `macos-13` was retired), Windows x86_64 (`windows-latest`), Windows arm64 (`windows-11-arm`, optional).
3. **desktop** (same matrix): installs the Tauri Linux libraries, the UI dependencies and `@tauri-apps/cli@2.13.0`; `scripts/release/build-desktop.sh` stages the five helper binaries with `scripts/system/stage-helper-bins.sh --target <triple>` and builds with `--config tauri.helper-bin.conf.json` on macOS and Linux (the in-app "Install background service" needs them); on Windows it builds **without** the helper (no pinned Wintun) and prints a note; then `collect-desktop.sh` renames the bundles. Formats: macOS `.dmg` and `.app.tar.gz`; Linux `.deb`, `.rpm`, `.AppImage`; Windows NSIS `-setup.exe` and `.msi`.
4. **sbom** (optional): CycloneDX SBOMs for the Rust and npm trees in one tarball.
5. **assemble**: downloads everything, compares the files with `scripts/release/expected-assets.sh <version>` (required, optional; stray files are an error too), fails if a required file is missing or empty, writes `SHA256SUMS`, uploads the set as `release-assets`.
6. **attest** (optional, publishing runs only): build-provenance attestation for every file; `continue-on-error`.
7. **publish** (publishing runs only): fills `.github/RELEASE_TEMPLATE.md` and the changelog section into the notes, creates (or reuses) a **draft** release for the tag, uploads every file, **re-reads** the asset list (names, state, size equal to the local file), and flips the draft to published (pre-release when applicable). If you already published the release page by hand (Releases -> Draft a new release, with the tag `0.9.8`), the workflow keeps its title, notes and pre-release flag and only adds the files to it; creating that page also creates the tag, which starts the build.
8. **docker** (tag pushes only): `docker.yml` builds the daemon image, smoke-tests it and pushes `ghcr.io/<owner>/<repo>-daemon` for `linux/amd64` and `linux/arm64`. It runs in parallel and does not gate the release.

### Asset names

`cirquora-<version>-<os>-<arch>.<ext>` for desktop installers, `cirquora-cli-<version>-<os>-<arch>.tar.gz` (`.zip` on Windows) for CLI + daemon, `SHA256SUMS`, `cirquora-<version>-sbom.tar.gz`. The authoritative list is `scripts/release/expected-assets.sh`; user-facing description: [installing.md](installing.md#release-files-and-names). Required: Linux x86_64 and arm64, macOS arm64 and x86_64, Windows x86_64 (desktop and CLI). Optional: Windows arm64 (desktop and CLI) and the SBOM; a missing optional file only produces a warning.

## First-run checklist

For the owner, before and during the first real run (everything below is about GitHub; nothing was run there yet).

Repository settings:
1. **Settings, Actions, General, Workflow permissions**: "Read and write permissions" (the `publish` job asks for `contents: write`, the docker call for `packages: write`; both are declared per job, but the repository default must not be set to a policy that forbids them). Allow GitHub Actions and reusable workflows from this repository.
2. The repository should be **public** (or the ARM runners need a paid plan: the Linux arm64 jobs are required and would queue forever on a private repository). Attestations also need a repository where GitHub supports them; otherwise that job just fails softly.
3. No secrets are required. Optional: see below.

Run order:
1. Push the commit to GitHub and watch `CI`. Expect to fix small things on the first run (see "can only be confirmed by a real run" in [ci.md](ci.md#verified-locally-and-what-only-the-first-run-can-show)); the Windows test step is non-blocking until it has been green once.
2. Run **Release** manually with `tag` = `0.9.8` and `dry_run` on. Check the `release-assets` artifact: all required names are there and `SHA256SUMS` is correct. Typical first-run failures: a missing system library on a Linux leg, the AppImage tool on ARM, WiX/NSIS download problems on Windows, the Intel bundle cross-compile; the job logs say which.
3. Create the tag on the commit you tested: `git tag 0.9.8 && git push origin 0.9.8` (the GitHub remote). Do not create the release by hand.
4. After the run: open the pre-release, download one file per OS you own, verify `SHA256SUMS`, install, and follow [installing.md](installing.md#unsigned-builds-gatekeeper-and-smartscreen). Check the ghcr package visibility (new packages are private; make it public if you want anonymous pulls).
5. If something is wrong: a draft left by a failed run can be deleted in the UI; a published release can be deleted and the tag moved or recreated (use a new tag if the tag was already seen by others).

## Secrets, settings and signing

**None is required.** Referenced by name only; when a secret is absent the matching step is skipped, and the artifact stays unsigned (macOS: ad-hoc signed by `tauri.macos.conf.json`, which Gatekeeper still rejects for downloads). Optional hooks:

| Secret | Used for |
| --- | --- |
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` | base64 Developer ID `.p12`, its password, and the identity name; Tauri signs the macOS bundles with it instead of the ad-hoc identity |
| `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` | notarization (Apple ID, app-specific password, team) |
| `WINDOWS_CERTIFICATE`, `WINDOWS_CERTIFICATE_PASSWORD` | base64 Authenticode `.pfx` and its password; imported into the runner's user store and applied through `certificateThumbprint` |
| `GITHUB_TOKEN` | automatic; `contents: write` for the release, `packages: write` for ghcr, `id-token`/`attestations: write` for attestations |

Empty secrets are unset by `scripts/release/build-desktop.sh` so Tauri never sees an empty `APPLE_*` variable. EV or cloud-HSM Windows certificates cannot be exported as a `.pfx` and are not covered. The in-app updater is **not wired into the release workflow**: it stays inactive until the owner creates an updater key pair, fills the public key in `tauri.conf.json`, and adds the signing and `latest.json` steps ([updater.md](updater.md)). The release notes template says "not signed" unless you edit it after the fact.

## Verification before and after publishing

- Download the files and check `SHA256SUMS` ([installing.md](installing.md#verifying-downloads)).
- On each platform you intend to claim: install, start the app or daemon, create an endpoint, fetch a page through it, rotate it, stop cleanly, uninstall. Record the OS version and hardware in the release notes.
- Windows installers carry no whole-system helper; macOS and Linux bundles do (the Home screen offers **Install background service**; do not install it on a machine you cannot recover, whole-system mode is experimental).
- Unsigned Windows builds trigger SmartScreen, and macOS builds are blocked by Gatekeeper until allowed; that is expected, not a defect.
- Remove from the notes any claim you did not verify.

## Versioning

The project follows [Semantic Versioning](https://semver.org/); until 1.0, minor versions may change flags, output formats, settings keys and the profile `schema_version` (migrations are provided for stored data and profiles). The IPC protocol has its own version (`protocol_version`, currently 1), which the server checks. Pre-release versions use the suffix form `0.9.8-beta.1` (tags without `v`).
