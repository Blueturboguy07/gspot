#!/usr/bin/env bash
# Builds the GSpot dmg around an app: the app, a link to /Applications, and the window layout of
# src-tauri/dmg (background with the arrow and "Drag GSpot to Applications", icon places).
# hdiutil only: no Finder window, no AppleScript, so it is safe on a Mac someone is using.
# scripts/sign-ci-macos.sh calls it; publik-build.yml calls it to check the window on a runner.
#
# Usage: scripts/make-dmg.sh <GSpot.app> <out.dmg>
# The layout files come from scripts/dmg-layout/make.sh (CI). The volume name must stay "GSpot":
# the .DS_Store finds the background through it.
set -euo pipefail
APP="${1:?GSpot.app}"
DMG="${2:?out.dmg}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
LAYOUT="$ROOT/src-tauri/dmg"
[ -d "$APP/Contents" ] || { echo "Not an app bundle: $APP" >&2; exit 1; }
for f in DS_Store background.tiff; do
  [ -s "$LAYOUT/$f" ] || { echo "No $LAYOUT/$f: run publik-build.yml with dmg_layout=regenerate and commit its files." >&2; exit 1; }
done
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/GSpot.app"
ln -s /Applications "$STAGE/Applications"
cp "$LAYOUT/DS_Store" "$STAGE/.DS_Store"
cp "$LAYOUT/background.tiff" "$STAGE/.background.tiff"
rm -f "$DMG"
hdiutil create -volname "GSpot" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
echo "Dmg: $DMG"
