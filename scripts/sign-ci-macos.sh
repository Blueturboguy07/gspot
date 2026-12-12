#!/usr/bin/env bash
# Sign, notarize and package the unsigned GSpot.app that the publik-build workflow makes
# (artifact GSpot-macos-universal-unsigned: one app for Apple silicon and Intel). Nothing opens a
# window: codesign, notarytool, stapler and hdiutil only, so it is safe on a Mac someone is using.
#
# Usage: scripts/sign-ci-macos.sh <GSpot-unsigned-universal.app.zip> <out dir>
# Env:   NOTARY_PROFILE (notarytool keychain profile, default "publik"),
#        APPLE_SIGNING_IDENTITY (default: the Developer ID below),
#        TAURI_SIGNING_PRIVATE_KEY(+_PASSWORD) or the "publik-update-key" keychain item
#        (scripts/updater-pack-macos.sh; SKIP_UPDATER=1 skips the update bundle).
# Out:   <out dir>/GSpot_<version>_<arch>.dmg (signed, notarized, stapled; the app inside too),
#        <out dir>/GSpot_<version>_<arch>.app.tar.gz + .sig (the same stapled app, for the updater;
#        see docs/updates.md). <arch> comes from the main binary: "universal" for arm64 + x86_64
#        (the release build), "aarch64" or "x64" for a one-processor build.
#        The dmg window has the layout of src-tauri/dmg (scripts/make-dmg.sh).
set -euo pipefail
ZIP="${1:?unsigned app zip}"
OUT="${2:?out dir}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IDENTITY="${APPLE_SIGNING_IDENTITY:-Developer ID Application: Mann Bellani (R5R3ZS54LV)}"
PROFILE="${NOTARY_PROFILE:-publik}"
case "$IDENTITY" in "Developer ID Application:"*) ;; *) echo "Refusing: '$IDENTITY' is not a Developer ID Application identity." >&2; exit 1;; esac
mkdir -p "$OUT"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

notarize() {
  local file="$1" log="$WORK/notary.log"
  xcrun notarytool submit "$file" --keychain-profile "$PROFILE" --wait 2>&1 | tee "$log"
  grep -q "status: Accepted" "$log" || { echo "Notarization of $(basename "$file") was not accepted." >&2; exit 1; }
}

ditto -x -k "$ZIP" "$WORK/x"
APP="$WORK/x/GSpot.app"
[ -d "$APP" ] || { echo "No GSpot.app in $ZIP" >&2; exit 1; }
VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")"
MAIN="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$APP/Contents/Info.plist")"
# The same names as scripts/updater-pack-macos.sh gives the update bundle.
case "$(lipo -archs "$APP/Contents/MacOS/$MAIN")" in
  arm64) ARCH=aarch64 ;;
  x86_64) ARCH=x64 ;;
  *) ARCH=universal ;;
esac
echo "==> GSpot $VERSION ($(lipo -archs "$APP/Contents/MacOS/$MAIN")): signing with $IDENTITY"
# Inner code first (any Mach-O file in the bundle other than the main executable: a helper, a
# dylib), then the app itself. GSpot has one executable, so this loop normally signs nothing.
find "$APP/Contents" -type f ! -path "$APP/Contents/MacOS/$MAIN" -print0 | while IFS= read -r -d '' f; do
  if file -b "$f" | grep -q "Mach-O"; then
    echo "    inner code: ${f#"$APP/"}"
    codesign --force --options runtime --timestamp --sign "$IDENTITY" "$f"
  fi
done
# Same as the Tauri bundler: hardened runtime, the (empty) entitlements, a timestamp.
codesign --force --options runtime --timestamp --entitlements "$ROOT/src-tauri/Entitlements.plist" --sign "$IDENTITY" "$APP"
codesign --verify --strict --deep --verbose=2 "$APP"

echo "==> Notarizing the app"
ditto -c -k --keepParent "$APP" "$WORK/GSpot.zip"
notarize "$WORK/GSpot.zip"
xcrun stapler staple "$APP"

# The update bundle is the stapled app itself, so an update keeps the Developer ID identity.
if [ "${SKIP_UPDATER:-0}" != 1 ]; then
  echo "==> Update bundle"
  "$ROOT/scripts/updater-pack-macos.sh" "$APP" "$OUT"
fi

echo "==> Building the dmg"
DMG="$OUT/GSpot_${VERSION}_${ARCH}.dmg"
"$ROOT/scripts/make-dmg.sh" "$APP" "$DMG"
codesign --force --sign "$IDENTITY" --timestamp "$DMG"
echo "==> Notarizing the dmg"
notarize "$DMG"
xcrun stapler staple "$DMG"

echo "==> Checks (no launch)"
xcrun stapler validate "$DMG"
spctl -a -vv -t open --context context:primary-signature "$DMG"
MNT="$WORK/mnt"
mkdir -p "$MNT"
hdiutil attach -nobrowse -noautoopen -readonly -mountpoint "$MNT" "$DMG" >/dev/null
xcrun stapler validate "$MNT/GSpot.app"
spctl -a -vv -t exec "$MNT/GSpot.app"
codesign -dvv "$MNT/GSpot.app" 2>&1 | grep -E "Authority=Developer ID Application|flags=|TeamIdentifier"
hdiutil detach "$MNT" -quiet
shasum -a 256 "$DMG"
echo "Dmg: $DMG"
