#!/usr/bin/env bash
# Sign (Developer ID, hardened runtime), notarize and staple a Cirquora .app and its DMG. macOS only.
# Secrets are never stored here: everything comes from the environment (or your keychain profile).
#
#   Required:
#     APP_PATH                path to Cirquora.app (e.g. <target>/release/bundle/macos/Cirquora.app)
#     SIGN_IDENTITY           "Developer ID Application: Name (TEAMID)" (or its SHA-1) from `security find-identity -v -p codesigning`
#   Notarization credentials, ONE of:
#     NOTARY_PROFILE          name of a profile created once with `xcrun notarytool store-credentials`
#     APPLE_ID + APPLE_TEAM_ID + APPLE_APP_PASSWORD   (app-specific password)
#   Optional:
#     DMG_PATH                existing DMG to sign + notarize + staple (otherwise a plain one is built from the stapled app)
#     ENTITLEMENTS            default: scripts/macos/entitlements.plist
#     KEYCHAIN                keychain holding the identity (CI: a temporary keychain you imported the .p12 into)
#     DRY_RUN=1               print the commands and only run local checks
set -euo pipefail
[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 2; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
: "${APP_PATH:?set APP_PATH to Cirquora.app}"
: "${SIGN_IDENTITY:?set SIGN_IDENTITY (Developer ID Application: ...)}"
ENTITLEMENTS="${ENTITLEMENTS:-$HERE/entitlements.plist}"
[ -d "$APP_PATH" ] || { echo "no such app: $APP_PATH" >&2; exit 2; }
[ -f "$ENTITLEMENTS" ] || { echo "no entitlements: $ENTITLEMENTS" >&2; exit 2; }
DRY="${DRY_RUN:-0}"
run() { echo "+ $*"; [ "$DRY" = 1 ] || "$@"; }

KC=(); [ -n "${KEYCHAIN:-}" ] && KC=(--keychain "$KEYCHAIN")
if [ -n "${NOTARY_PROFILE:-}" ]; then
  NOTARY=(--keychain-profile "$NOTARY_PROFILE")
elif [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_PASSWORD:-}" ]; then
  NOTARY=(--apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD")
else
  echo "set NOTARY_PROFILE or APPLE_ID+APPLE_TEAM_ID+APPLE_APP_PASSWORD" >&2; exit 2
fi
BUILD_DMG=0
if [ -z "${DMG_PATH:-}" ]; then BUILD_DMG=1; DMG_PATH="$(dirname "$APP_PATH")/../dmg/Cirquora-signed.dmg"; fi
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT

# 1. Sign nested code first (inside-out), then the bundle. Never use --deep for signing.
while IFS= read -r f; do
  run codesign --force --timestamp --options runtime --sign "$SIGN_IDENTITY" "${KC[@]}" "$f"
done < <(find "$APP_PATH/Contents" \( -name '*.dylib' -o -name '*.framework' -o -path '*/Contents/MacOS/*' \) ! -path "$APP_PATH/Contents/MacOS/$(basename "$APP_PATH" .app)" 2>/dev/null)
run codesign --force --timestamp --options runtime --entitlements "$ENTITLEMENTS" --sign "$SIGN_IDENTITY" "${KC[@]}" "$APP_PATH"
run codesign --verify --deep --strict --verbose=2 "$APP_PATH"

# 2. Notarize the app (zip), staple the ticket to the .app.
run ditto -c -k --keepParent "$APP_PATH" "$WORK/app.zip"
run xcrun notarytool submit "$WORK/app.zip" "${NOTARY[@]}" --wait
run xcrun stapler staple "$APP_PATH"

# 3. Build the DMG from the stapled app, sign, notarize, staple it.
if [ "$BUILD_DMG" = 1 ]; then
  mkdir -p "$WORK/stage" "$(dirname "$DMG_PATH")"
  run ditto "$APP_PATH" "$WORK/stage/$(basename "$APP_PATH")"
  run ln -s /Applications "$WORK/stage/Applications"
  run rm -f "$DMG_PATH"
  run hdiutil create -volname Cirquora -srcfolder "$WORK/stage" -ov -format UDZO "$DMG_PATH"
fi
run codesign --force --timestamp --sign "$SIGN_IDENTITY" "${KC[@]}" "$DMG_PATH"
run xcrun notarytool submit "$DMG_PATH" "${NOTARY[@]}" --wait
run xcrun stapler staple "$DMG_PATH"

# 4. Final Gatekeeper assessment (what a user's Mac does on first open).
run spctl --assess --type execute --verbose=2 "$APP_PATH"
run spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG_PATH"
run xcrun stapler validate "$DMG_PATH"
echo "done: $APP_PATH and $DMG_PATH"
