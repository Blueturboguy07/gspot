#!/usr/bin/env bash
# Opens a GSpot dmg in Finder the way a user does and takes a screenshot of the window
# (<out dir>/dmg-window.png). CI runners ONLY (publik-build.yml, mac-smoke.yml): it opens a
# Finder window, so never run it on a desk Mac.
#
# Usage: scripts/dmg-layout/check.sh <GSpot.dmg> <out dir>
set -euo pipefail
DMG="${1:?GSpot.dmg}"
OUT="${2:?out dir}"
[ -n "${CI:-}" ] || { echo "Refusing: this opens a Finder window. Run it on a CI runner only." >&2; exit 1; }
mkdir -p "$OUT"
MNT=/Volumes/GSpot
[ ! -e "$MNT" ] || { echo "$MNT exists already" >&2; exit 1; }
hdiutil attach -noautoopen -readonly -mountpoint "$MNT" "$DMG" >/dev/null
trap 'hdiutil detach "$MNT" -force -quiet 2>/dev/null || true' EXIT
ls -la "$MNT" | tee "$OUT/dmg-root.txt"
ok=1
for f in .DS_Store .background.tiff GSpot.app Applications; do
  if [ -e "$MNT/$f" ]; then echo "ok    $f"; else echo "FAIL  no $f in the dmg"; ok=0; fi
done
[ "$(readlink "$MNT/Applications")" = /Applications ] && echo "ok    Applications -> /Applications" || { echo "FAIL  Applications link"; ok=0; }
open "$MNT"
sleep 6
screencapture -x "$OUT/dmg-window.png" || echo "screencapture failed"
[ "$ok" = 1 ] || exit 1
echo "Screenshot: $OUT/dmg-window.png"
