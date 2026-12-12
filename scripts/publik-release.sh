#!/usr/bin/env bash
# The whole GSpot release in one command, on the release Mac (docs/updates.md, "Cut a release"):
#
#   scripts/publik-release.sh <version>
#
# Before it: put <version> in src-tauri/tauri.conf.json, src-tauri/Cargo.toml, src-tauri/Cargo.lock
# and ui/package.json, add a "## <version>" section to CHANGELOG.md, commit, push to main.
#
# What it does, for macOS (ONE universal app: Apple silicon and Intel) and Windows x64:
#  1. Checks: on main, clean tree, pushed; the version in every file; higher than the last
#     release; the tag is free; the Developer ID, the notary profile and the update key are there.
#  2. Runs publik-build.yml (unsigned universal Mac app) and windows.yml (installer + its updater
#     .sig, code-signed when the Azure secrets exist, unit tests, e2e) on that commit and waits.
#     A failed windows.yml test job is re-run once (its Edge test is known to be flaky); the build
#     job itself must pass.
#  3. Downloads the unsigned app (arm64 + x86_64) and the installer (checked against the CI checksum).
#  4. scripts/sign-ci-macos.sh: signs the app (inner code first, hardened runtime,
#     src-tauri/Entitlements.plist) with the Developer ID, notarizes and staples it, packs and signs
#     the update bundle from the stapled app, builds the dmg (window layout of src-tauri/dmg),
#     signs, notarizes and staples it.
#  5. Writes latest.json (absolute GitHub URLs; darwin-aarch64 and darwin-x86_64 both name the one
#     universal update bundle) and signs it with the update key (latest.json.sig).
#  6. Uploads everything to a DRAFT release, and runs mac-smoke.yml on the draft twice: on an
#     Apple silicon runner (macos-15) and on an Intel runner (macos-15-intel). Both must pass.
#  7. Downloads the draft back and verifies it: asset list, checksums, the feed and every
#     signature with the app's public key, versions (Info.plist, exe), lipo (x86_64 + arm64),
#     the dmg window layout, codesign, spctl, stapler, the designated requirement against the
#     last release, the publik app token, the Windows signature when windows.yml signed.
#  8. Publishes, then checks the tag and every feed URL.
#
# Run the same command again after a failure: it reuses the CI runs of the commit, the files in
# the work folder and the draft, and goes on from there. For a published release it only runs
# the checks of step 7. It stops before publishing on any failed check (the draft stays), starts
# no app, and prints no secret: the update key goes from the keychain into the signer's
# environment only.
#
# Env: PUBLIK_RELEASE_WORK  work folder (default <repo>/.release/v<version>, git-ignored);
#                           deleted after a successful publish
#      APPLE_SIGNING_IDENTITY, NOTARY_PROFILE (default "publik"), TAURI_CLI
#      UPDATE_KEY_SERVICE   keychain service of the update key (default "publik-update-key",
#                           accounts mann-private and mann-password)
#      PUBLIK_RELEASE_NO_PUBLISH=1  stop after the verify and leave the draft
set -euo pipefail

V="${1:?usage: scripts/publik-release.sh <version>}"
V="${V#v}"
TAG="v$V"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

APP=GSpot
BUNDLE_ID=com.publik.grammarlama
BRANCH=main
IDENTITY="${APPLE_SIGNING_IDENTITY:-Developer ID Application: Mann Bellani (R5R3ZS54LV)}"
TEAM=R5R3ZS54LV
PROFILE="${NOTARY_PROFILE:-publik}"
SERVICE="${UPDATE_KEY_SERVICE:-publik-update-key}"
TOKEN_FILE="$HOME/.publik/gspot-app-token"
WORK="${PUBLIK_RELEASE_WORK:-$ROOT/.release/$TAG}"
# One universal Mac app: the file names say "universal", so publik's page shows "macOS" (not
# "Apple silicon") and the feed lists the same bundle for both Mac processors.
DMG="${APP}_${V}_universal.dmg"
EXE="${APP}_${V}_x64-setup.exe"
TGZ="${APP}_${V}_universal.app.tar.gz"
MAC_ZIP=GSpot-unsigned-universal.app.zip
MAC_ARTIFACT=GSpot-macos-universal-unsigned
# The Intel smoke test of the draft (mac-smoke.yml input "runner").
SMOKE_RUNNERS=(macos-15 macos-15-intel)
ASSETS=("$DMG" "$EXE" "$TGZ" "$TGZ.sig" "$EXE.sig" latest.json latest.json.sig SHA256SUMS.txt)

say() { printf '\n==> %s\n' "$*"; }
ok() { printf '  ok    %s\n' "$*"; }
note() { printf '  note  %s\n' "$*"; }
die() { printf '\nSTOP: %s\n' "$*" >&2; exit 1; }
FAILS=0
bad() { printf '  FAIL  %s\n' "$*"; FAILS=$((FAILS + 1)); }
# expect <description> <command...>: ok when the command succeeds, FAIL otherwise.
expect() { local what="$1"; shift; if "$@"; then ok "$what"; else bad "$what"; fi; }
plist() { /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist"; }
sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
dr() { codesign -d -r- "$1" 2>&1 | sed -n 's/^designated => //p'; }
stapled() { xcrun stapler validate "$1" >/dev/null 2>&1; }
# The processor parts of a Mach-O file, sorted: "arm64 x86_64" for the universal app.
archs() { lipo -archs "$1" 2>/dev/null | tr ' ' '\n' | sort | xargs; }
# Every Mach-O file of an app has an arm64 and an x86_64 part.
all_universal() {
  local f n=0
  while IFS= read -r -d '' f; do
    file -b "$f" | grep -q "Mach-O" || continue
    n=$((n + 1))
    [ "$(archs "$f")" = "arm64 x86_64" ] || { echo "        ${f#"$1/"}: $(archs "$f")"; return 1; }
  done < <(find "$1/Contents" -type f -print0)
  [ "$n" -ge 1 ]
}
# A Windows exe with an Authenticode signature (a certificate table in the PE header).
pe_signed() {
  node -e 'const b = require("fs").readFileSync(process.argv[1]); const pe = b.readUInt32LE(0x3c);
    if (b.toString("latin1", pe, pe + 4) !== "PE\0\0") process.exit(2);
    const opt = pe + 24; const dirs = opt + (b.readUInt16LE(opt) === 0x20b ? 112 : 96);
    process.exit(b.readUInt32LE(dirs + 4 * 8 + 4) > 0 ? 0 : 1);' "$1"
}

[[ "$V" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "the version must be x.y.z, not $V"
for t in gh git node npm xcrun codesign hdiutil security shasum spctl ditto tar unzip file curl; do
  command -v "$t" >/dev/null || die "$t is not installed"
done
gh auth status >/dev/null 2>&1 || die "gh is not logged in"
mkdir -p "$WORK"
# gh for reads and downloads, with retries: the GitHub API limit (5000 calls an hour) is per user
# and other jobs of the same user share it; a 5xx or a dropped connection is retried too.
ghr() {
  local out err i
  for i in $(seq 1 45); do
    if out="$(gh "$@" 2> "$WORK/gh.err")"; then
      [ -z "$out" ] || printf '%s\n' "$out"
      return 0
    fi
    err="$(tr '\n' ' ' < "$WORK/gh.err")"
    case "$err" in
      *"rate limit"* | *"HTTP 5"* | *"timed out"* | *"timeout"* | *"connection"* | *"EOF"* | *"TLS"*) ;;
      *) printf '%s\n' "$err" >&2; return 1 ;;
    esac
    echo "    GitHub API: ${err:0:110}... waiting 90 s (try $i of 45)" >&2
    sleep 90
  done
  printf '%s\n' "$err" >&2
  return 1
}
REPO="$(ghr repo view --json nameWithOwner -q .nameWithOwner)"
BASE_URL="https://github.com/$REPO/releases/download/$TAG/"
STATE="$WORK/state"
touch "$STATE"
get_state() { sed -n "s/^$1=//p" "$STATE" | tail -1; }
set_state() { echo "$1=$2" >> "$STATE"; }

# ---------------------------------------------------------------------------------------------
say "$APP $V: checks"
RELEASE="$(ghr release view "$TAG" -R "$REPO" --json isDraft,targetCommitish 2>/dev/null || true)"
if [ -z "$RELEASE" ]; then RSTATE=none
elif [ "$(node -p 'JSON.parse(process.argv[1]).isDraft' "$RELEASE")" = true ]; then RSTATE=draft
else RSTATE=published; fi
ok "release $TAG: $RSTATE"
PREV_TAG="$(ghr release list -R "$REPO" --exclude-drafts --exclude-pre-releases -L 20 --json tagName -q '.[].tagName' | grep -vx "$TAG" | head -1)"
[ -n "$PREV_TAG" ] || die "no earlier published release"
ok "last published release: $PREV_TAG"
git fetch -q origin "$BRANCH" --tags

if [ "$RSTATE" = published ]; then
  SHA="$(git rev-parse "$TAG^{commit}")"
  note "$TAG is already published: verifying it only"
else
  [ "$(git rev-parse --abbrev-ref HEAD)" = "$BRANCH" ] || die "check out $BRANCH first"
  [ -z "$(git status --porcelain)" ] || die "the working tree is not clean"
  SHA="$(git rev-parse HEAD)"
  [ "$SHA" = "$(git rev-parse "origin/$BRANCH")" ] || die "HEAD is not origin/$BRANCH: push (or pull) first"
  ok "on $BRANCH at ${SHA:0:12}, clean, pushed"
  if git ls-remote --exit-code --tags origin "refs/tags/$TAG" >/dev/null 2>&1; then die "the tag $TAG exists but has no published release"; fi
  ok "tag $TAG is free"
  if [ "$RSTATE" = draft ]; then
    TARGET="$(node -p 'JSON.parse(process.argv[1]).targetCommitish' "$RELEASE")"
    [ "$TARGET" = "$SHA" ] || die "the draft $TAG is for commit $TARGET, not HEAD $SHA: delete the draft or check out that commit"
    ok "resuming the draft $TAG"
  fi
  # The version in every file a bump touches.
  CONF_V="$(node -p 'require("./src-tauri/tauri.conf.json").version')"
  UI_V="$(node -p 'require("./ui/package.json").version')"
  CARGO_V="$(sed -n 's/^version = "\(.*\)"$/\1/p' src-tauri/Cargo.toml | head -1)"
  LOCK_V="$(awk '/^name = "grammarlama"$/ { getline; gsub(/version = |"/, ""); print; exit }' src-tauri/Cargo.lock)"
  for pair in "tauri.conf.json:$CONF_V" "ui/package.json:$UI_V" "Cargo.toml:$CARGO_V" "Cargo.lock:$LOCK_V"; do
    [ "${pair#*:}" = "$V" ] || die "${pair%%:*} has version ${pair#*:}, not $V"
  done
  grep -Eq "^## $V( |$)" CHANGELOG.md || die "CHANGELOG.md has no \"## $V\" section"
  ok "version $V in tauri.conf.json, Cargo.toml, Cargo.lock, ui/package.json and CHANGELOG.md"
  [ "$(printf '%s\n%s\n' "${PREV_TAG#v}" "$V" | sort -V | tail -1)" = "$V" ] && [ "${PREV_TAG#v}" != "$V" ] ||
    die "$V is not higher than the last release ${PREV_TAG#v}"
  ok "$V is higher than ${PREV_TAG#v}"
  security find-identity -v -p codesigning | grep -qF "\"$IDENTITY\"" || die "no signing identity \"$IDENTITY\" in the keychain"
  ok "signing identity: $IDENTITY"
  security find-generic-password -s "$SERVICE" -a mann-private >/dev/null 2>&1 || die "no update key: keychain service $SERVICE, account mann-private"
  ok "update key: keychain item $SERVICE (not read yet)"
  xcrun notarytool history --keychain-profile "$PROFILE" >/dev/null 2>&1 || die "the notary profile \"$PROFILE\" does not work (xcrun notarytool store-credentials)"
  ok "notary profile: $PROFILE"
fi
# The work folder belongs to one commit: files from another commit's builds are never reused.
if [ "$RSTATE" != published ]; then
  if [ -n "$(get_state sha)" ] && [ "$(get_state sha)" != "$SHA" ]; then
    note "the work folder has the builds of $(get_state sha | cut -c1-12): starting it again for ${SHA:0:12}"
    rm -rf "$WORK/in" "$WORK/out" "$WORK/verify" "$WORK/changes.md" "$WORK/feed-notes.txt" "$WORK/release-notes.md"
    : > "$STATE"
  fi
  [ "$(get_state sha)" = "$SHA" ] || set_state sha "$SHA"
fi
FREE_KB="$(df -k "$WORK" | awk 'NR == 2 { print $4 }')"
[ "$FREE_KB" -ge 1500000 ] || die "only $((FREE_KB / 1024)) MB free on the disk of $WORK; the release needs 1.5 GB"
ok "disk: $((FREE_KB / 1024)) MB free"
[ -s "$TOKEN_FILE" ] || die "no $TOKEN_FILE: the app token check needs it"

# The Tauri CLI signs the update files: the repo's, else the locked version in the work folder.
TAURI="${TAURI_CLI:-}"
if [ "$RSTATE" != published ]; then
  for c in "$ROOT/node_modules/.bin/tauri" "$ROOT/ui/node_modules/.bin/tauri" "$WORK/tauri-cli/node_modules/.bin/tauri"; do
    [ -z "$TAURI" ] && [ -x "$c" ] && TAURI="$c"
  done
  if [ -z "$TAURI" ]; then
    CLI_V="$(awk "/^      '@tauri-apps\/cli':\$/ { f = 1; next } f && /version:/ { print \$2; exit }" ui/pnpm-lock.yaml)"
    [ -n "$CLI_V" ] || die "no @tauri-apps/cli version in ui/pnpm-lock.yaml"
    npm install --silent --no-save --no-package-lock --no-audit --no-fund --prefix "$WORK/tauri-cli" "@tauri-apps/cli@$CLI_V" >/dev/null
    TAURI="$WORK/tauri-cli/node_modules/.bin/tauri"
  fi
  ok "Tauri CLI $("$TAURI" --version | awk '{ print $NF }')"
  export TAURI_CLI="$TAURI"
fi

# Runs a command with the update key in its environment. The key is never printed.
with_update_key() {
  if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then "$@"; return; fi
  local key pw
  key="$(security find-generic-password -s "$SERVICE" -a mann-private -w 2>/dev/null)" || die "cannot read the update key"
  pw="$(security find-generic-password -s "$SERVICE" -a mann-password -w 2>/dev/null || true)"
  TAURI_SIGNING_PRIVATE_KEY="$key" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$pw" "$@"
}

# ---------------------------------------------------------------------------------------------
# At most one GitHub API call per 90 s while waiting: other jobs of the user share the limit.
POLL=90
run_field() { ghr run view "$1" -R "$REPO" --json "$2" -q ".$2"; }
# "status conclusion" of a run in one call.
run_state() { ghr run view "$1" -R "$REPO" --json status,conclusion -q '"\(.status) \(.conclusion)"'; }
# The newest workflow_dispatch run of a workflow on $SHA, or nothing.
last_run() {
  ghr run list -R "$REPO" --workflow "$1" --commit "$SHA" --event workflow_dispatch -L 20 \
    --json databaseId,createdAt -q 'sort_by(.createdAt) | reverse | .[0].databaseId // empty'
}
# Starts a workflow on $BRANCH (the extra arguments are -f inputs) and prints the new run's id.
start_run() {
  local wf="$1" before id
  shift
  before="$(ghr run list -R "$REPO" --workflow "$wf" -L 50 --json databaseId -q '.[].databaseId' | sort)"
  gh workflow run "$wf" -R "$REPO" --ref "$BRANCH" "$@" >/dev/null
  sleep 15
  for _ in $(seq 1 10); do
    id="$(ghr run list -R "$REPO" --workflow "$wf" --commit "$SHA" --event workflow_dispatch -L 20 --json databaseId -q '.[].databaseId' |
      sort | comm -13 <(printf '%s\n' "$before") - | tail -1)"
    [ -n "$id" ] && { echo "$id"; return; }
    sleep "$POLL"
  done
  die "$wf did not start"
}
# Waits for a run to complete; its conclusion is then in $RUN_CONCLUSION.
wait_run() {
  local id="$1" t=0 st
  while :; do
    st="$(run_state "$id")"
    [ "${st%% *}" = completed ] && break
    [ $((t % (POLL * 4))) -eq 0 ] && echo "    run $id: ${st%% *} ($((t / 60)) min)"
    sleep "$POLL"; t=$((t + POLL))
    [ "$t" -lt 9000 ] || die "run $id did not finish in 150 minutes"
  done
  RUN_CONCLUSION="${st#* }"
}
# windows.yml may re-run its failed jobs once when its build job passed (the Edge e2e is flaky).
can_rerun() {
  [ "$1" = windows.yml ] && [ "$(get_state "rerun_$2")" != "done" ] &&
    [ "$(ghr run view "$2" -R "$REPO" --json jobs -q '.jobs[] | select(.name == "Build the Windows installer") | .conclusion')" = success ]
}
rerun_failed() {
  echo "    $1 run $2: a test job failed; re-running the failed jobs once" >&2
  set_state "rerun_$2" "done"
  gh run rerun "$2" -R "$REPO" --failed >/dev/null
  sleep 15
}
# A run of the workflow on $SHA that is successful, running, or worth a re-run; else a new one.
ensure_run() {
  local wf="$1" id st=""
  id="$(last_run "$wf")"
  [ -z "$id" ] || st="$(run_state "$id")"
  if [ -n "$id" ] && [ "${st%% *}" = completed ] && [ "${st#* }" != success ]; then
    if can_rerun "$wf" "$id"; then rerun_failed "$wf" "$id"; else id=""; fi
  fi
  if [ -z "$id" ]; then
    id="$(start_run "$wf")"
    echo "    started $wf: https://github.com/$REPO/actions/runs/$id" >&2
  fi
  echo "$id"
}
# Waits for the run; it must end in success (after at most one re-run of failed jobs).
finish_run() {
  local wf="$1" id="$2" conclusion
  wait_run "$id"
  conclusion="$RUN_CONCLUSION"
  if [ "$conclusion" != success ] && can_rerun "$wf" "$id"; then
    rerun_failed "$wf" "$id"
    wait_run "$id"
    conclusion="$RUN_CONCLUSION"
  fi
  [ "$conclusion" = success ] || die "$wf run $id ended with $conclusion: https://github.com/$REPO/actions/runs/$id"
}

IN="$WORK/in"
OUT="$WORK/out"
mkdir -p "$IN" "$OUT"
# windows.yml writes windows-signed.txt into its artifact: "true" when the Azure secrets signed the
# app exe, the uninstaller and the installer.
windows_signed() { [ "$(tr -d '\r\n ' < "$OUT/windows-signed.txt" 2>/dev/null)" = true ]; }
windows_signed_word() { if windows_signed; then echo "signed (Azure Artifact Signing)"; else echo "not signed (no Azure signing secrets)"; fi; }
have_all_assets() {
  local names
  names="$(ghr release view "$TAG" -R "$REPO" --json assets -q '.assets[] | select(.state == "uploaded") | .name' 2>/dev/null | sort)"
  [ "$names" = "$(printf '%s\n' "${ASSETS[@]}" | sort)" ]
}

if [ "$RSTATE" != published ]; then
  say "CI builds of ${SHA:0:12}"
  WIN_RUN="$(ensure_run windows.yml)"
  MAC_RUN="$(ensure_run publik-build.yml)"
  finish_run publik-build.yml "$MAC_RUN"
  ok "publik-build.yml: https://github.com/$REPO/actions/runs/$MAC_RUN"
  finish_run windows.yml "$WIN_RUN"
  ok "windows.yml: https://github.com/$REPO/actions/runs/$WIN_RUN"
  set_state windows_run "$WIN_RUN"
  set_state mac_run "$MAC_RUN"

  if [ "$RSTATE" = draft ] && have_all_assets && [ ! -f "$OUT/$DMG" ]; then
    note "the draft has every file and the work folder has none: verifying the draft"
  else
    say "Download the CI builds"
    [ -f "$OUT/SHA256SUMS-windows.txt" ] || ghr run download "$WIN_RUN" -R "$REPO" -n GSpot-windows-x64 -D "$OUT"
    # PowerShell wrote the checksum file with CRLF line ends.
    (cd "$OUT" && tr -d '\r' < SHA256SUMS-windows.txt | shasum -a 256 -c - >/dev/null) || die "the Windows installer does not match the CI checksum"
    [ -f "$OUT/$EXE" ] && [ -f "$OUT/$EXE.sig" ] || die "the windows.yml artifact has no $EXE and $EXE.sig"
    ok "$EXE and its .sig (checksum as built by CI)"
    note "Windows code signing: $(windows_signed_word)"
    [ -f "$IN/$MAC_ZIP" ] || ghr run download "$MAC_RUN" -R "$REPO" -n "$MAC_ARTIFACT" -D "$IN"
    unzip -p "$IN/$MAC_ZIP" GSpot.app/Contents/Info.plist > "$IN/Info.plist"
    [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$IN/Info.plist")" = "$V" ] || die "the CI app is not version $V"
    unzip -p "$IN/$MAC_ZIP" "GSpot.app/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$IN/Info.plist")" > "$IN/main-binary"
    [ "$(archs "$IN/main-binary")" = "arm64 x86_64" ] || die "the CI app is not universal: $(archs "$IN/main-binary")"
    rm -f "$IN/main-binary"
    ok "$MAC_ZIP (version $V, arm64 + x86_64)"

    say "Sign, notarize and staple the Mac app; update bundle; dmg"
    if [ -f "$OUT/$DMG" ] && [ -f "$OUT/$TGZ" ] && [ -f "$OUT/$TGZ.sig" ]; then
      note "already done in $OUT"
    else
      rm -f "$OUT/$DMG" "$OUT/$TGZ" "$OUT/$TGZ.sig" "$OUT/latest.json" "$OUT/latest.json.sig"
      with_update_key "$ROOT/scripts/sign-ci-macos.sh" "$IN/$MAC_ZIP" "$OUT"
      [ -f "$OUT/$DMG" ] && [ -f "$OUT/$TGZ" ] || die "sign-ci-macos.sh made no $DMG and $TGZ"
    fi

    say "Feed and checksums"
    awk -v v="$V" '$0 ~ "^## " v "( |$)" { f = 1; next } /^## / { f = 0 } f' CHANGELOG.md |
      sed -e '/./,$!d' > "$WORK/changes.md"
    [ -s "$WORK/changes.md" ] || die "the CHANGELOG.md section of $V is empty"
    if [ ! -f "$OUT/latest.json" ]; then
      printf '%s %s: %s\n' "$APP" "$V" "$(sed -n '1p' "$WORK/changes.md")" > "$WORK/feed-notes.txt"
      # The Tauri updater looks for darwin-<arch>-app, then darwin-<arch>: both Mac keys name the
      # one universal bundle (same url, same signature).
      node scripts/updater-latest-json.mjs --version "$V" --base-url "$BASE_URL" \
        --platform "darwin-aarch64=$OUT/$TGZ" --platform "darwin-x86_64=$OUT/$TGZ" --platform "windows-x86_64=$OUT/$EXE" \
        --notes-file "$WORK/feed-notes.txt" --out "$OUT/latest.json"
      rm -f "$OUT/latest.json.sig"
    fi
    if [ ! -f "$OUT/latest.json.sig" ]; then
      with_update_key "$TAURI" signer sign --app-version "$V" "$OUT/latest.json" >/dev/null
    fi
    [ -s "$OUT/latest.json.sig" ] || die "latest.json was not signed"
    ok "latest.json and latest.json.sig"
    (cd "$OUT" && shasum -a 256 "$DMG" "$EXE" "$TGZ" > SHA256SUMS.txt)
    ok "SHA256SUMS.txt"

    say "Draft release $TAG"
    {
      cat "$WORK/changes.md"
      printf '\n## Downloads\n\n| System | File |\n|---|---|\n'
      printf '| macOS 13 or later, Apple silicon and Intel | `%s` (one app for both, signed with a Developer ID, notarized by Apple) |\n' "$DMG"
      if windows_signed; then
        printf '| Windows 10 and 11, x64 | `%s` (code-signed with Azure Artifact Signing) |\n\n' "$EXE"
      else
        printf '| Windows 10 and 11, x64 | `%s` (not code-signed yet) |\n\n' "$EXE"
      fi
      printf '`SHA256SUMS.txt` has the checksums of the dmg, the Windows installer and the macOS update bundle.\n\n'
      printf '## Updates\n\nGSpot 0.2.2 and later install this version themselves after publik approves the release. '
      printf 'Every update is signed with the publik update key, and GSpot checks the signature and the version before it installs anything.\n\n'
      printf '## Update files\n\nThese files are for the updater. You do not need to download them.\n\n'
      printf -- '- `latest.json`: the update feed. publik serves it at `https://publikhq.com/api/updates/gspot/latest.json` after it approves this release. `latest.json.sig` is its signature.\n'
      printf -- '- `%s` and `.sig`: the macOS update for Apple silicon and Intel (the same notarized app as in the dmg).\n' "$TGZ"
      printf -- '- `%s.sig`: the signature of the Windows installer.\n\n' "$EXE"
      if ! windows_signed; then
        printf '## Windows\n\nThe installer is not code-signed yet. Windows SmartScreen can show "Windows protected your PC". Click "More info", then "Run anyway".\n\n'
      fi
      printf '## Built and tested\n\n'
      printf -- '- Windows installer, unit tests and the Windows end-to-end test: https://github.com/%s/actions/runs/%s\n' "$REPO" "$WIN_RUN"
      printf -- '- macOS app (unsigned, then signed and notarized on the release Mac with `scripts/publik-release.sh`): https://github.com/%s/actions/runs/%s\n' "$REPO" "$MAC_RUN"
    } > "$WORK/release-notes.md"
    if [ "$RSTATE" = none ]; then
      (cd "$OUT" && gh release create "$TAG" -R "$REPO" --draft --target "$SHA" --title "$APP $V" \
        --notes-file "$WORK/release-notes.md" "${ASSETS[@]}" >/dev/null)
      RSTATE=draft
      ok "draft created with ${#ASSETS[@]} files"
    else
      DIGESTS="$(ghr release view "$TAG" -R "$REPO" --json assets -q '.assets[] | "\(.name) \(.digest)"')"
      for a in "${ASSETS[@]}"; do
        if printf '%s\n' "$DIGESTS" | grep -qxF "$a sha256:$(sha "$OUT/$a")"; then continue; fi
        gh release upload "$TAG" -R "$REPO" --clobber "$OUT/$a" >/dev/null
        ok "uploaded $a"
      done
      gh release edit "$TAG" -R "$REPO" --notes-file "$WORK/release-notes.md" >/dev/null
      ok "draft up to date"
    fi
  fi

  # The same dmg on an Apple silicon runner and on an Intel runner (both start at once).
  say "mac-smoke.yml on the draft: ${SMOKE_RUNNERS[*]}"
  DMG_DIGEST="$(ghr release view "$TAG" -R "$REPO" --json assets -q ".assets[] | select(.name == \"$DMG\") | .digest")"
  SMOKES=()
  for r in "${SMOKE_RUNNERS[@]}"; do
    SMOKE="$(get_state "smoke_${r}_$DMG_DIGEST")"
    if [ -z "$SMOKE" ] || [ "$(run_field "$SMOKE" conclusion)" != success ]; then
      SMOKE="$(start_run mac-smoke.yml -f "tag=$TAG" -f "runner=$r")"
      echo "    started mac-smoke.yml on $r: https://github.com/$REPO/actions/runs/$SMOKE"
    fi
    SMOKES+=("$r=$SMOKE")
  done
  for pair in "${SMOKES[@]}"; do
    r="${pair%%=*}"
    SMOKE="${pair#*=}"
    if [ "$(get_state "smoke_${r}_$DMG_DIGEST")" != "$SMOKE" ]; then
      wait_run "$SMOKE"
      [ "$RUN_CONCLUSION" = success ] || die "mac-smoke.yml failed on $r with the draft: https://github.com/$REPO/actions/runs/$SMOKE"
      set_state "smoke_${r}_$DMG_DIGEST" "$SMOKE"
    fi
    ok "mac-smoke.yml on $r: https://github.com/$REPO/actions/runs/$SMOKE"
    case "$r" in *intel*) cpu=Intel ;; *) cpu="Apple silicon" ;; esac
    if [ -f "$WORK/release-notes.md" ] && ! grep -q "actions/runs/$SMOKE" "$WORK/release-notes.md"; then
      printf -- '- macOS (%s): a clean GitHub %s runner opens the notarized dmg of this release as a download, passes Gatekeeper, installs and starts the app: https://github.com/%s/actions/runs/%s\n' "$cpu" "$r" "$REPO" "$SMOKE" >> "$WORK/release-notes.md"
      gh release edit "$TAG" -R "$REPO" --notes-file "$WORK/release-notes.md" >/dev/null
    fi
  done
fi

# ---------------------------------------------------------------------------------------------
say "Verify $TAG as published files (downloaded back)"
VER="$WORK/verify"
rm -rf "$VER"
mkdir -p "$VER/prev" "$VER/tgz" "$VER/mnt"
ghr release download "$TAG" -R "$REPO" -D "$VER" --clobber >/dev/null
# The last release's update bundle: universal from the first universal release on, arm64 before.
PREV_TGZ=""
for arch in universal aarch64; do
  f="$VER/prev/${APP}_${PREV_TAG#v}_${arch}.app.tar.gz"
  if ghr release download "$PREV_TAG" -R "$REPO" -p "$(basename "$f")" -D "$VER/prev" --clobber >/dev/null 2>&1; then PREV_TGZ="$f"; break; fi
done
[ -n "$PREV_TGZ" ] || note "$PREV_TAG has no macOS update bundle"
GOT="$(cd "$VER" && find . -maxdepth 1 -type f | sed 's|^\./||' | sort)"
if [ "$GOT" = "$(printf '%s\n' "${ASSETS[@]}" | sort)" ]; then ok "the release has exactly: ${ASSETS[*]}"
else bad "the release has exactly: ${ASSETS[*]}"; echo "        it has: $(echo "$GOT" | tr '\n' ' ')"; fi
expect "SHA256SUMS.txt matches the dmg, the installer and the update bundle" sh -c "cd '$VER' && shasum -a 256 -c SHA256SUMS.txt >/dev/null"
git show "$SHA:src-tauri/tauri.conf.json" > "$VER/tauri.conf.json"
git show "$PREV_TAG:src-tauri/tauri.conf.json" > "$VER/tauri.conf.prev.json"
pubkey_of() { node -p 'require(process.argv[1]).plugins?.updater?.pubkey ?? ""' "$1"; }
if [ -n "$(pubkey_of "$VER/tauri.conf.prev.json")" ]; then
  expect "the update public key is the one $PREV_TAG ships (installed copies trust it)" \
    test "$(pubkey_of "$VER/tauri.conf.json")" = "$(pubkey_of "$VER/tauri.conf.prev.json")"
else
  note "$PREV_TAG has no updater: no public key to compare"
fi
if node scripts/updater-latest-json.mjs --check "$VER/latest.json" --config "$VER/tauri.conf.json" --version "$V" --base-url "$BASE_URL" \
  --platform "darwin-aarch64=$VER/$TGZ" --platform "darwin-x86_64=$VER/$TGZ" --platform "windows-x86_64=$VER/$EXE" 2>&1 | sed 's/^/        /'; then
  ok "latest.json: version $V, darwin-aarch64 + darwin-x86_64 (the universal bundle) + windows-x86_64, absolute URLs, every signature (and latest.json.sig) verifies with the app's public key"
else
  bad "latest.json and its signatures"
fi
expect "latest.json.sig is there" test -s "$VER/latest.json.sig"
expect "Windows installer version resource is $V" node scripts/exe-version.mjs "$VER/$EXE" --expect "$V"
if [ -f "$OUT/SHA256SUMS-windows.txt" ]; then
  expect "Windows installer is the CI build, byte for byte" sh -c 'tr -d "\r" < "$1" | grep -qx "$2  $3"' _ "$OUT/SHA256SUMS-windows.txt" "$(sha "$VER/$EXE")" "$EXE"
fi
# windows.yml checked the signatures of the installer and of the app exe in it (Get-AuthenticodeSignature).
if windows_signed; then
  expect "Windows installer carries an Authenticode signature (windows.yml signed it)" pe_signed "$VER/$EXE"
elif pe_signed "$VER/$EXE"; then
  ok "Windows installer carries an Authenticode signature"
else
  note "Windows installer is not code-signed (no Azure signing secrets)"
fi

# The dmg and the app in it.
SPCTL_DMG="$(spctl -a -vv -t open --context context:primary-signature "$VER/$DMG" 2>&1 || true)"
expect "dmg: Gatekeeper accepts it (Notarized Developer ID)" sh -c 'printf "%s\n" "$1" | grep -q ": accepted" && printf "%s\n" "$1" | grep -q "source=Notarized Developer ID"' _ "$SPCTL_DMG"
expect "dmg: notarization ticket stapled" stapled "$VER/$DMG"
expect "dmg: signed by $IDENTITY" sh -c 'codesign -dvv "$1" 2>&1 | grep -qxF "Authority=$2"' _ "$VER/$DMG" "$IDENTITY"
hdiutil attach -nobrowse -noautoopen -readonly -mountpoint "$VER/mnt" "$VER/$DMG" >/dev/null
trap 'hdiutil detach "$VER/mnt" -quiet 2>/dev/null || true' EXIT
# The dmg window (scripts/make-dmg.sh): the layout files of this commit, and the link.
expect "dmg: window layout (.DS_Store and .background.tiff of src-tauri/dmg at ${SHA:0:12})" sh -c \
  'git show "$1:src-tauri/dmg/DS_Store" | cmp -s - "$2/.DS_Store" && git show "$1:src-tauri/dmg/background.tiff" | cmp -s - "$2/.background.tiff"' _ "$SHA" "$VER/mnt"
expect "dmg: Applications links to /Applications" test "$(readlink "$VER/mnt/Applications")" = /Applications
COPYFILE_DISABLE=1 tar -xzf "$VER/$TGZ" -C "$VER/tgz"
[ -n "$PREV_TGZ" ] && [ -f "$PREV_TGZ" ] && tar -xzf "$PREV_TGZ" -C "$VER/prev"
expect "update bundle: no AppleDouble (._) files" sh -c '! tar -tzf "$1" | grep -q "/\._"' _ "$VER/$TGZ"
PREV_DR=""
PREV_BIN=/nonexistent
if [ -d "$VER/prev/$APP.app" ]; then
  PREV_DR="$(dr "$VER/prev/$APP.app")"
  PREV_BIN="$VER/prev/$APP.app/Contents/MacOS/$(plist "$VER/prev/$APP.app" CFBundleExecutable)"
fi
TOKEN="$(tr -d '[:space:]' < "$TOKEN_FILE")"
for where in "dmg:$VER/mnt/$APP.app" "update bundle:$VER/tgz/$APP.app"; do
  w="${where%%:*}"
  a="${where#*:}"
  info="$(codesign -dvv "$a" 2>&1)"
  expect "$w app: Info.plist version $V" test "$(plist "$a" CFBundleShortVersionString)" = "$V"
  expect "$w app: bundle id $BUNDLE_ID" test "$(plist "$a" CFBundleIdentifier)" = "$BUNDLE_ID"
  expect "$w app: codesign --verify --strict --deep" codesign --verify --strict --deep "$a"
  expect "$w app: $IDENTITY, team $TEAM, hardened runtime" sh -c 'printf "%s\n" "$1" | grep -qxF "Authority=$2" && printf "%s\n" "$1" | grep -qxF "TeamIdentifier=$3" && printf "%s\n" "$1" | grep -q "flags=.*runtime"' _ "$info" "$IDENTITY" "$TEAM"
  expect "$w app: notarization ticket stapled" stapled "$a"
  SPCTL_APP="$(spctl -a -vv -t exec "$a" 2>&1 || true)"
  expect "$w app: Gatekeeper accepts it (Notarized Developer ID)" sh -c 'printf "%s\n" "$1" | grep -q ": accepted" && printf "%s\n" "$1" | grep -q "source=Notarized Developer ID"' _ "$SPCTL_APP"
  expect "$w app: designated requirement as in $PREV_TAG (TCC grants carry over)" test -n "$PREV_DR" -a "$(dr "$a")" = "$PREV_DR"
  BIN="$a/Contents/MacOS/$(plist "$a" CFBundleExecutable)"
  expect "$w app: main binary is universal (lipo -archs: $(lipo -archs "$BIN" 2>/dev/null))" test "$(archs "$BIN")" = "arm64 x86_64"
  expect "$w app: every Mach-O file has an arm64 and an x86_64 part" all_universal "$a"
  expect "$w app: the publik app token is compiled in, as in $PREV_TAG" sh -c \
    'test "$(LC_ALL=C grep -c -a -F "$1" "$2" 2>/dev/null)" -ge 1 && test "$(LC_ALL=C grep -c -a -F "$1" "$3" 2>/dev/null)" -ge 1' _ "$TOKEN" "$BIN" "$PREV_BIN" 2>/dev/null
done
unset TOKEN
CD_DMG="$(codesign -dvvv "$VER/mnt/$APP.app" 2>&1 | sed -n 's/^CDHash=//p')"
CD_TGZ="$(codesign -dvvv "$VER/tgz/$APP.app" 2>&1 | sed -n 's/^CDHash=//p')"
expect "the update bundle is the app of the dmg (CDHash $CD_DMG)" test -n "$CD_DMG" -a "$CD_DMG" = "$CD_TGZ"
echo "  designated requirement: $(dr "$VER/tgz/$APP.app")"
hdiutil detach "$VER/mnt" -quiet
trap - EXIT
if [ "$RSTATE" = draft ]; then
  expect "the draft targets ${SHA:0:12}" test "$(ghr api "repos/$REPO/releases" -q ".[] | select(.tag_name == \"$TAG\") | .target_commitish")" = "$SHA"
fi
if [ "$RSTATE" = draft ]; then [ "$FAILS" -eq 0 ] || die "$FAILS check(s) failed. $TAG stays a draft: fix the cause and run the command again."; fi
[ "$FAILS" -eq 0 ] || die "$FAILS check(s) failed on the published $TAG."
ok "every check passed"

# ---------------------------------------------------------------------------------------------
if [ "$RSTATE" = draft ]; then
  if [ "${PUBLIK_RELEASE_NO_PUBLISH:-0}" = 1 ]; then
    say "Not published (PUBLIK_RELEASE_NO_PUBLISH=1): https://github.com/$REPO/releases (draft $TAG)"
    exit 0
  fi
  say "Publish $TAG"
  gh release edit "$TAG" -R "$REPO" --draft=false --latest >/dev/null
  git fetch -q origin tag "$TAG"
  expect "tag $TAG points at ${SHA:0:12}" test "$(git rev-parse "$TAG^{commit}")" = "$SHA"
  expect "the release is public" test "$(ghr release view "$TAG" -R "$REPO" --json isDraft -q .isDraft)" = false
  for url in $(node -p 'Object.values(require(process.argv[1]).platforms).map((p) => p.url).join("\n")' "$VER/latest.json") "${BASE_URL}latest.json" "${BASE_URL}$DMG"; do
    code="$(curl -s -o /dev/null -L -r 0-0 -w '%{http_code}' "$url")"
    expect "$url answers ($code)" test "$code" = 200 -o "$code" = 206
  done
  [ "$FAILS" -eq 0 ] || die "$FAILS check(s) failed after publishing $TAG: look at https://github.com/$REPO/releases/tag/$TAG"
  rm -rf "$WORK"
  say "Published: https://github.com/$REPO/releases/tag/$TAG"
  echo "publik takes the release in at its next daily intake (10:00 UTC) and then serves its"
  echo "latest.json at https://publikhq.com/api/updates/gspot/latest.json."
else
  rm -rf "$VER"
  say "$TAG is published and passes every check: https://github.com/$REPO/releases/tag/$TAG"
fi
