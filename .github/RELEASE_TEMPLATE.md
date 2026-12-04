## Cirquora __VERSION__ (beta)

> **Beta software, published for testing.** Not an official Tor Project product. The installers are **not code-signed or notarized**: Windows SmartScreen and macOS Gatekeeper will warn on first start. How to open them anyway, and how to verify your download: [docs/installing.md](__REPO_URL__/blob/__TAG__/docs/installing.md).

### Downloads

Names are stable: `cirquora-__VERSION__-<os>-<arch>.<ext>`, with `<os>` = `macos`, `linux`, `windows` and `<arch>` = `arm64`, `x86_64`.

| Platform | Desktop app | CLI + daemon (no GUI) |
|---|---|---|
| macOS, Apple Silicon | `cirquora-__VERSION__-macos-arm64.dmg` (or `.app.tar.gz`) | `cirquora-cli-__VERSION__-macos-arm64.tar.gz` |
| macOS, Intel | `cirquora-__VERSION__-macos-x86_64.dmg` (or `.app.tar.gz`) | `cirquora-cli-__VERSION__-macos-x86_64.tar.gz` |
| Windows, x86_64 | `cirquora-__VERSION__-windows-x86_64-setup.exe` (and `.msi`) | `cirquora-cli-__VERSION__-windows-x86_64.zip` |
| Windows, ARM64 (best effort, may be absent) | `cirquora-__VERSION__-windows-arm64-setup.exe` | `cirquora-cli-__VERSION__-windows-arm64.zip` |
| Linux, x86_64 | `.AppImage`, `.deb`, `.rpm` as `cirquora-__VERSION__-linux-x86_64.<ext>` | `cirquora-cli-__VERSION__-linux-x86_64.tar.gz` |
| Linux, ARM64 | `.AppImage`, `.deb`, `.rpm` as `cirquora-__VERSION__-linux-arm64.<ext>` | `cirquora-cli-__VERSION__-linux-arm64.tar.gz` |

The CLI archives contain `cirquora` and `cirquora-daemon`. `SHA256SUMS` lists every file; `cirquora-__VERSION__-sbom.tar.gz` holds CycloneDX SBOMs when that job succeeded. A Docker image of the daemon is pushed to `ghcr.io` for tag builds. __MSI_NOTE__

### Read before installing

- Presence of a file is not a support claim: only what the changes below describe as verified has been run by the maintainer.
- **Windows installers do not include the whole-system helper** (Wintun is not pinned); on Windows only the proxy pool is available. macOS and Linux desktop bundles include the helper for the experimental whole-system mode.
- Everything is unsigned. Verify the SHA-256 of what you downloaded: `sha256sum -c SHA256SUMS --ignore-missing` (Linux), `shasum -a 256 -c SHA256SUMS --ignore-missing` (macOS), `Get-FileHash <file> -Algorithm SHA256` (Windows). Build provenance, where available: `gh attestation verify <file> -R <owner>/<repo>`.

### Changes

__CHANGELOG__

Full changelog: [CHANGELOG.md](__REPO_URL__/blob/__TAG__/CHANGELOG.md).
