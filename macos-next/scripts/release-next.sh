#!/bin/zsh
# release-next: Pointman for Mac as a download, a signed, notarised and stapled DMG. It never publishes anything.
#
#   macos-next/scripts/release-next.sh [--submit]
#
# Without --submit it's a dry run: the app is built and its bundle made, signed ad hoc, and it says what --submit would
# sign and send. With it, the app and the DMG are signed with the Developer ID and sent to Apple's notary service, both
# under the Apple account holder's name.
# 1. builds the app from the checkout's commit (release, arm64), which has to be committed;
# 2. makes the bundle with install-next.sh, so a download is the app that installs here, except that CFBundleVersion is
#    the build's number (UTC yyyyMMddHHmm, which releases are compared by) and PointmanCommit the commit;
# 3. signs it under the hardened runtime with Pointman.entitlements, notarises and staples it;
# 4. makes Pointman-Next-<marketing>-<build>.dmg (the app and a link to Applications), signs, notarises and staples it,
#    writes its .sha256, and checks both as another Mac's Gatekeeper would.
#
# POINTMAN_BUILD_DIR: cargo's target and out/ [~/Library/Caches/pointman-next-release]
# POINTMAN_BUILD_NUMBER: the build's number, to make one again [now]
# POINTMAN_SIGN_IDENTITY: a "Developer ID Application: …" identity [this Mac's first]
# NOTARY_KEY_PATH, NOTARY_KEY_ID, NOTARY_ISSUER: App Store Connect's API key, for --submit
set -euo pipefail

next=${0:A:h:h}
repo=${next:h}
build=${${POINTMAN_BUILD_DIR:-$HOME/Library/Caches/pointman-next-release}:A}
out=$build/out
submit=no
say() { print -r -- "release-next: $*"; }
die() { print -ru2 -- "release-next: STOPPED: $*"; exit 1; }

for a in "$@"; do
  case $a in
    --submit) submit=yes ;;
    -h|--help) sed -n '2,21p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) print -u2 "release-next: what's $a? (--help)"; exit 2 ;;
  esac
done

# ---- what it needs, before a long build
[[ -z $(git -C "$repo" status --porcelain) ]] || die "the checkout has changes: a release is what's committed"
commit=$(git -C "$repo" rev-parse HEAD)
number=${POINTMAN_BUILD_NUMBER:-$(date -u +%Y%m%d%H%M)}
[[ $number =~ '^[0-9]{12}$' ]] || die "the build's number is yyyyMMddHHmm, not $number"
identity=${POINTMAN_SIGN_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)}
if [[ $submit == yes ]]; then
  [[ $identity == "Developer ID Application:"* ]] || die "no Developer ID Application identity on this Mac"
  [[ -n ${NOTARY_KEY_ID:-} && -n ${NOTARY_ISSUER:-} && -f ${NOTARY_KEY_PATH:-} ]] \
    || die "--submit needs NOTARY_KEY_ID, NOTARY_ISSUER and NOTARY_KEY_PATH"
fi

# ---- the app. The paths it was built in are left out of it: panics keep file and line, not this Mac's folders
say "building ${commit[1,9]} as $number, in $build"
mkdir -p "$out"
export MACOSX_DEPLOYMENT_TARGET=13.0   # install-next.sh's LSMinimumSystemVersion
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$repo=/pointman"
cargo=(cargo)
[[ -x $HOME/vel29/vel63-build.sh ]] && cargo=("$HOME/vel29/vel63-build.sh")   # one build at a time on that Mac
(cd "$next" && $cargo build --release --locked -p pointman-next --target-dir "$build/target")
bin=$build/target/release/pointman-next
[[ $(lipo -archs "$bin") == arm64 ]] || die "the app isn't arm64 alone: $(lipo -archs "$bin")"
others=$(otool -L "$bin" | tail -n +2 | awk '{print $1}' | grep -vE '^(/usr/lib|/System)/' || true)
[[ -z $others ]] || die "it needs libraries other Macs don't have: $others"

# ---- the bundle: install-next.sh stages it in out/.staging, and touches nothing that's installed
"$next/scripts/install-next.sh" --bin "$bin" --rev "$number" --app "$out/Pointman.app" --sign adhoc
app=$out/.staging/Pointman.app
plist=$app/Contents/Info.plist
plutil -insert PointmanCommit -string "$commit" "$plist"
marketing=$(plutil -extract CFBundleShortVersionString raw "$plist")
[[ $(plutil -extract CFBundleVersion raw "$plist") == "$number" ]] || die "the bundle's build isn't $number"
name=Pointman-Next-$marketing-$number.dmg
dmg=$out/$name

if [[ $submit == no ]]; then
  codesign --force --sign - "$app"   # sealed again: its Info.plist changed
  say "dry run: $app is signed ad hoc, for this Mac only. Nothing was sent, and no DMG made. --submit would:"
  say "  sign it as ${identity:-(no Developer ID Application identity here)}, hardened runtime, Pointman.entitlements"
  say "  notarise and staple it, then the same for $name"
  exit 0
fi

# ---- signed, notarised and stapled: the app, then the DMG it's in
notary=(--key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER")
notarise() {   # $1 what's sent, $2 where its log is kept
  local answer id state
  answer=$(xcrun notarytool submit "$1" $notary --wait --output-format json) || true
  id=$(print -r -- "$answer" | plutil -extract id raw -o - -) || die "notarytool didn't take ${1:t}: $answer"
  state=$(print -r -- "$answer" | plutil -extract status raw -o - -)
  xcrun notarytool log "$id" $notary "$2" || true
  [[ $state == Accepted ]] || die "Apple didn't accept ${1:t} ($state, submission $id): $2"
  say "notarised ${1:t} (submission $id)"
}
codesign --force --options runtime --timestamp --entitlements "$next/app/resources/Pointman.entitlements" --sign "$identity" "$app"
codesign --verify --deep --strict --verbose=2 "$app"
rm -f "$build/Pointman.zip"
ditto -c -k --keepParent "$app" "$build/Pointman.zip"
notarise "$build/Pointman.zip" "$out/$name.app-notary.json"
rm -f "$build/Pointman.zip"
xcrun stapler staple "$app"

stage=$build/dmg
rm -rf "$stage" "$dmg"
mkdir -p "$stage"
ditto "$app" "$stage/Pointman.app"
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -volname Pointman -srcfolder "$stage" -fs HFS+ -format UDZO "$dmg"
rm -rf "$stage"
codesign --force --timestamp --sign "$identity" "$dmg"
notarise "$dmg" "$out/$name.notary.json"
xcrun stapler staple "$dmg"
(cd "$out" && shasum -a 256 "$name" > "$name.sha256")

# ---- as another Mac's Gatekeeper sees them
spctl -a -vv -t exec "$app"
spctl -a -vv -t open --context context:primary-signature "$dmg"
xcrun stapler validate "$app"
xcrun stapler validate "$dmg"
say "made $dmg from $commit. Not published"
say "sha-256 $(cut -d' ' -f1 < "$dmg.sha256")"
