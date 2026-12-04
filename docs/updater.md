# Auto-update

Cirquora Desktop updates itself with `tauri-plugin-updater` (Tauri 2). Code: `apps/desktop/src-tauri/src/update.rs`.
Status: implemented and unit-tested; **not exercised end to end** (needs a real signing key and a published release,
both owner-only). Until a real public key is put in `tauri.conf.json` the updater is inert: it makes no network
request and `check_for_update` fails with `update_unavailable`.

## Design

| Property | How |
|---|---|
| Signed updates | Artifacts are verified with minisign against `plugins.updater.pubkey` (tauri.conf.json) before install. |
| Replay / downgrade | `requireSignedVersion: true` binds the signature to the version announced in the (unsigned) manifest; the version comparator accepts only strictly newer versions; the stable channel never offers pre-releases. |
| Transport | Manifest URL must be `https` (checked in our code and by the plugin in release builds). |
| User confirmation | Nothing installs by itself. `install_update(version)` must name the version the user was shown (`check_for_update` result). |
| Webview permissions | The webview has **no** `updater:*` permission. It only calls four app commands (per-command ACL): `check_for_update`, `install_update`, `get_update_prefs`, `set_update_prefs`. |
| Data safety | Before the installer runs the shell stops the backend (in background mode it also stops the daemon, whose binary is replaced) and copies `cirquora.db` (+ WAL) to `cirquora.db.pre-update-<version>` (only the newest is kept; the update is aborted if the copy fails). Independently, the storage crate snapshots to `cirquora.db.bak` on a schema upgrade and refuses to open a database whose schema is newer than the build (so a rollback to an older build cannot corrupt a migrated DB). |
| Failure | If install fails the app restarts the current version. |
| Checks | 45 s after start, then every 24 h, while "check automatically" is on (default on). Setting stored in `update.json` in the data dir (`{ "auto_check": true, "channel": "stable" }`). A tray notification is shown once per found version if notifications are enabled. |

## Channels

`stable` reads the manifest at the configured endpoint (`.../latest.json`). `beta` reads `latest-beta.json` in the same
directory (or substitutes `{{channel}}` with `stable`/`beta` if the endpoint contains that placeholder). A release
workflow publishes both files; beta builds use pre-release versions (`1.1.0-beta.1`).

## Endpoint

Default: `https://github.com/tnAnGel/Cirquora/releases/latest/download/latest.json` (placeholder, change it when
the release hosting is decided). Override without rebuilding: environment variable `CIRQUORA_UPDATE_ENDPOINT`
(https only). Targets for `{{target}}`, `{{arch}}`, `{{current_version}}` templating follow the plugin docs.

## One-time setup

```sh
cargo install tauri-cli --version '^2'
cargo tauri signer generate -w ~/.tauri/cirquora.key     # prompts for a password
```

1. Put the printed **public** key into `apps/desktop/src-tauri/tauri.conf.json` -> `plugins.updater.pubkey`
   (replace the `REPLACE_WITH_...` placeholder).
2. Keep the private key (`~/.tauri/cirquora.key`) out of the repo. In CI provide it as a protected secret:
   `TAURI_SIGNING_PRIVATE_KEY` (key contents or path) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
3. Build release bundles with updater artifacts (`.app.tar.gz` / `.nsis.zip` / `.AppImage.tar.gz` + `.sig`):
   `cargo tauri build --config tauri.updater.conf.json` (that file only sets `bundle.createUpdaterArtifacts`; it needs
   the signing env vars, so plain local builds keep working without a key).
4. Publish `latest.json` next to the artifacts:

```json
{
  "version": "1.0.1",
  "notes": "What changed",
  "pub_date": "2026-01-01T00:00:00Z",
  "platforms": {
    "darwin-aarch64": { "signature": "<contents of the .sig>", "url": "https://.../Cirquora_aarch64.app.tar.gz" },
    "darwin-x86_64":  { "signature": "...", "url": "..." },
    "windows-x86_64": { "signature": "...", "url": "..." },
    "linux-x86_64":   { "signature": "...", "url": "..." }
  }
}
```

Re-sign every release you want users to be able to update *from* with a Tauri CLI that records the version in the
signature's trusted comment (`requireSignedVersion` rejects signatures without it). Losing the private key means no
further updates can be delivered to installed copies: back it up.

## UI contract

Types, command wrappers and the `cirquora://update` event are in `apps/desktop/ui/src/api/updater.ts`. Event states:
`checking`, `none`, `available {info}`, `downloading {received,total}`, `installing`, `error {message}`.
The UI still has to be wired (Settings -> General: "Check for updates", "Check automatically", channel; an
"Update available" banner with release notes and an "Install and restart" confirmation).

## Verification status

Unit-tested: downgrade / same-version / pre-release rejection, https-only and channel endpoint building, prefs
defaults and corrupt-file fallback, backup contents/rotation/path sanitising. Signature verification and
`requireSignedVersion` are enforced inside the plugin and have **not** been tested here (no key, no release);
before 1.0 run: tampered artifact (flip a byte), manifest pointing an old signed artifact at a higher version, and an
upgrade from the previous release on macOS, Windows and Linux. `docs/security.md` still says "no update checks":
update it when the key is configured (the update check contacts the endpoint; no other data is sent beyond the
plugin's request headers: current version, OS, architecture).
