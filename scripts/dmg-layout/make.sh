#!/usr/bin/env bash
# Makes the two files of the GSpot dmg window, on a CI macOS runner (publik-build.yml, input
# dmg_layout=regenerate, or when they are missing):
#   <out dir>/background.tiff   the background (1x and 2x): an arrow and "Drag GSpot to Applications"
#   <out dir>/DS_Store          the Finder view: window size, icon size, the two icon places, the
#                               background (found by its path .background.tiff on volume "GSpot")
# scripts/make-dmg.sh copies them into every dmg as .DS_Store and .background.tiff, so the release
# Mac makes the dmg with hdiutil only: no Finder window, no AppleScript.
# dmgbuild (pinned) writes the .DS_Store itself; it does not use Finder either.
#
# Usage: scripts/dmg-layout/make.sh <GSpot.app> <out dir>
set -euo pipefail
APP="${1:?GSpot.app}"
OUT="${2:?out dir}"
HERE="$(cd "$(dirname "$0")" && pwd)"
[ -d "$APP/Contents" ] || { echo "Not an app bundle: $APP" >&2; exit 1; }
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
WORK="$(mktemp -d)"
trap 'hdiutil detach "$WORK/mnt" -quiet 2>/dev/null || true; rm -rf "$WORK"' EXIT

echo "==> Background"
swift "$HERE/background.swift" "$WORK/background.png" 1
swift "$HERE/background.swift" "$WORK/background@2x.png" 2
sips -g pixelWidth -g pixelHeight "$WORK/background.png" "$WORK/background@2x.png" | grep -E "pixel|png"

echo "==> dmgbuild"
python3 -m venv "$WORK/venv"
"$WORK/venv/bin/pip" install --quiet --disable-pip-version-check "dmgbuild==1.6.7"
"$WORK/venv/bin/dmgbuild" -s "$HERE/settings.py" -D "app=$APP" -D "background=$WORK/background.png" GSpot "$WORK/layout.dmg"

echo "==> Copy the layout out of the dmg"
mkdir -p "$WORK/mnt"
hdiutil attach -nobrowse -noautoopen -readonly -mountpoint "$WORK/mnt" "$WORK/layout.dmg" >/dev/null
ls -la "$WORK/mnt"
[ -f "$WORK/mnt/.DS_Store" ] || { echo "dmgbuild wrote no .DS_Store" >&2; exit 1; }
[ -f "$WORK/mnt/.background.tiff" ] || { echo "dmgbuild wrote no .background.tiff" >&2; exit 1; }
cp "$WORK/mnt/.DS_Store" "$OUT/DS_Store"
cp "$WORK/mnt/.background.tiff" "$OUT/background.tiff"
hdiutil detach "$WORK/mnt" -quiet
"$WORK/venv/bin/python" - "$OUT/DS_Store" <<'PY'
import sys
from ds_store import DSStore
with DSStore.open(sys.argv[1], "r") as d:
    for e in d:
        v = e.value
        if isinstance(v, dict):
            v = {k: (f"<{len(x)} bytes>" if isinstance(x, bytes) else x) for k, x in v.items()}
        elif isinstance(v, bytes):
            v = f"<{len(v)} bytes>"
        print(f"  {e.filename!r} {e.code.decode()} {v}")
PY
shasum -a 256 "$OUT/DS_Store" "$OUT/background.tiff"
echo "Layout: $OUT/DS_Store, $OUT/background.tiff"
