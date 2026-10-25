#!/bin/zsh
# Pointman for Mac as one download (James, thread 9927 [11581]): the app with this Mac's node inside, in a DMG.
#   macos/Tools/release.sh [--allow-dirty | --publish]
# 1. builds the app (Release) and the node (node/, release, arm64: the app is Apple silicon only, as iroh's Mac
#    slice is), and puts the node in Pointman.app/Contents/MacOS with its launchd job in Contents/Library/LaunchAgents
#    (macos/Node), which the app registers with SMAppService: one Login Items switch, no script. uv goes beside the
#    node (Contents/MacOS/uv, ~28 MB), Astral's arm64 build of the version node/src/uv.rs pins, checked against the
#    sha-256 it pins there: the node's Python extensions get their Python from it, so a new Mac needs nothing first;
# 2. signs it inside out under the hardened runtime: the frameworks, uv, the node (macos/Node/node.entitlements), then
#    the app (its own entitlements, without get-task-allow), as POINTMAN_SIGN_IDENTITY ("Developer ID Application:
#    …"). With none it signs ad hoc, for tests on this Mac only, and says so;
# 3. notarises and staples the app, then the DMG, with an App Store Connect API key: NOTARY_KEY_ID, NOTARY_ISSUER
#    and NOTARY_KEY_PATH (the .p8). Unset, or signed ad hoc, it says so and skips it;
# 4. makes Pointman-<version>.dmg (the app and a link to Applications), the same as Pointman.dmg for the "latest"
#    link, and their SHA-256s;
# 5. with --publish only, puts them up as the latest release of pointman-ai/pointman-releases (James, thread 9927:
#    GitHub Releases), whose releases/latest/download/Pointman.dmg the site's /download/mac goes to. It refuses
#    before building unless it's committed, signed as Developer ID and notarised, and uploads nothing unless
#    Gatekeeper takes the app and the DMG and both staples validate, so an ad hoc build never becomes the download.
#
# Where: POINTMAN_BUILD_DIR (default ~/Documents/pointman-release.noindex: Spotlight skips it, so a stray
# Pointman.app there isn't what Finder opens) holds the derived data, cargo's target and out/. A release is what's
# committed: with changes in the worktree it stops, unless --allow-dirty.
set -euo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"                     # rustup takes the node's Rust from rust-toolchain.toml here
build=${POINTMAN_BUILD_DIR:-$HOME/Documents/pointman-release.noindex}
out=$build/out
releases=pointman-ai/pointman-releases
allow_dirty=no
publish=no

say() { print -r -- "release: $*"; }
die() { print -r -- "release: $*" >&2; exit 1; }

for a in "$@"; do
    case $a in
        --allow-dirty) allow_dirty=yes ;;
        --publish) publish=yes ;;
        *) die "usage: release.sh [--allow-dirty | --publish]" ;;
    esac
done
if [[ $publish == yes ]]; then      # what a download needs, checked before a 10-minute build
    [[ $allow_dirty == no ]] || die "--publish takes what's committed: not with --allow-dirty"
    [[ ${POINTMAN_SIGN_IDENTITY:-} == "Developer ID Application:"* ]] \
        || die "--publish needs POINTMAN_SIGN_IDENTITY, a Developer ID Application identity"
    [[ -n ${NOTARY_KEY_ID:-} && -n ${NOTARY_ISSUER:-} && -n ${NOTARY_KEY_PATH:-} ]] \
        || die "--publish needs NOTARY_KEY_ID, NOTARY_ISSUER and NOTARY_KEY_PATH: a download is notarised"
    # the active account only: another one signed in with a stale token mustn't stop it
    command -v gh >/dev/null && gh auth status --active --hostname github.com >/dev/null 2>&1 \
        || die "--publish needs gh, signed in to github.com"
    gh repo view "$releases" >/dev/null || die "--publish can't see $releases"
fi

if [[ -n $(git -C "$repo" status --porcelain) ]]; then
    [[ $allow_dirty == yes ]] || die "the worktree has changes: commit them, or pass --allow-dirty for a test build"
    say "building with uncommitted changes (--allow-dirty): a test build, not a release"
fi
commit=$(git -C "$repo" rev-parse --short=8 HEAD)
marketing=$(sed -n 's/^ *MARKETING_VERSION: "\(.*\)"/\1/p' "$repo/macos/project.yml")
[[ -n $marketing ]] || die "no MARKETING_VERSION in macos/project.yml"
number=${POINTMAN_BUILD_NUMBER:-$(date -u +%Y%m%d%H%M)}
version=$marketing-$number

identity=${POINTMAN_SIGN_IDENTITY:-}
if [[ -z $identity ]]; then
    sign_as=-
    timestamp=(--timestamp=none)
    say "no POINTMAN_SIGN_IDENTITY: signing ad hoc. That's for tests on this Mac: another Mac's Gatekeeper refuses it"
else
    [[ $identity == "Developer ID Application:"* ]] \
        || say "warning: $identity isn't a Developer ID Application identity, which Gatekeeper and notarising need"
    sign_as=$identity
    timestamp=(--timestamp)
fi

say "Pointman $version from $commit, in $build"
mkdir -p "$build" "$out"

# ---- the node: release, arm64 (cargo on PATH: rustup's, if the shell's PATH hasn't it)
[[ -x $HOME/.cargo/bin/cargo ]] && path=("$HOME/.cargo/bin" $path)
command -v cargo >/dev/null || die "no cargo: install Rust (rustup) to build the node"
say "building the node (cargo, release, aarch64-apple-darwin)"
CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=$build/cargo \
    cargo build --release --locked --manifest-path "$repo/node/Cargo.toml" --target aarch64-apple-darwin
node_bin=$build/cargo/aarch64-apple-darwin/release/pointman
[[ $(lipo -archs "$node_bin") == arm64 ]] || die "the node isn't arm64: $(lipo -archs "$node_bin")"

# ---- uv: the version and sha-256 node/src/uv.rs pins for aarch64-apple-darwin (one place to change it), from
# Astral's release on GitHub, kept in $build between builds and checked each time
uv_rs=$repo/node/src/uv.rs
uv_version=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";$/\1/p' "$uv_rs")
uv_sha=$(sed -n 's/^ *("aarch64-apple-darwin", "\([0-9a-f]\{64\}\)"),$/\1/p' "$uv_rs")
[[ -n $uv_version && ${#uv_sha} == 64 ]] || die "no uv pin for aarch64-apple-darwin in $uv_rs"
uv_tgz=$build/uv-$uv_version-aarch64-apple-darwin.tar.gz
if [[ ! -f $uv_tgz ]]; then
    say "fetching uv $uv_version (aarch64-apple-darwin)"
    curl -fsSL --retry 3 -o "$uv_tgz.part" \
        "https://github.com/astral-sh/uv/releases/download/$uv_version/uv-aarch64-apple-darwin.tar.gz"
    mv -f "$uv_tgz.part" "$uv_tgz"
fi
if [[ $(shasum -a 256 "$uv_tgz" | cut -d' ' -f1) != $uv_sha ]]; then
    rm -f "$uv_tgz"
    die "uv $uv_version's archive isn't the sha-256 node/src/uv.rs pins ($uv_sha): not used, and removed"
fi
uv_dir=$build/uv-$uv_version
rm -rf "$uv_dir"
mkdir -p "$uv_dir"
tar -xzf "$uv_tgz" -C "$uv_dir" --strip-components 1 uv-aarch64-apple-darwin/uv
[[ $(lipo -archs "$uv_dir/uv") == arm64 ]] || die "uv isn't arm64: $(lipo -archs "$uv_dir/uv")"

# ---- the app: Release, unsigned (signed below, inside out, with the entitlements a release has)
say "building the app (xcodebuild, Release)"
xcodebuild -quiet -project "$repo/macos/MessageBoardMac.xcodeproj" -scheme MessageBoardMac -configuration Release \
    -destination 'generic/platform=macOS' -derivedDataPath "$build/dd" \
    CODE_SIGNING_ALLOWED=NO CURRENT_PROJECT_VERSION="$number" build
built=$build/dd/Build/Products/Release/Pointman.app
[[ -d $built ]] || die "no $built after the build"

app=$out/Pointman.app
rm -rf "$app"
ditto "$built" "$app"
mkdir -p "$app/Contents/Library/LaunchAgents"
cp "$repo/macos/Node/ai.aurelio.pointman.node.plist" "$app/Contents/Library/LaunchAgents/"
plutil -lint -s "$app/Contents/Library/LaunchAgents/ai.aurelio.pointman.node.plist"
ditto "$node_bin" "$app/Contents/MacOS/pointman-node"
ditto "$uv_dir/uv" "$app/Contents/MacOS/uv"

# ---- signing, inside out: what's in Frameworks, uv and the node, then the app
sign() { codesign --force --options runtime $timestamp --sign "$sign_as" "$@"; }
for f in "$app"/Contents/Frameworks/*(N) "$app"/Contents/PlugIns/*(N); do
    sign "$f"
done
sign --identifier uv "$app/Contents/MacOS/uv"
sign --identifier pointman-node --entitlements "$repo/macos/Node/node.entitlements" "$app/Contents/MacOS/pointman-node"
sign --entitlements "$repo/macos/MessageBoardMac/MessageBoardMac.entitlements" "$app"
codesign --verify --strict --deep --verbose=1 "$app"
ents=$(codesign -d --entitlements - --xml "$app" 2>/dev/null)
[[ $ents != *get-task-allow* ]] || die "the app's signature has get-task-allow: notarising refuses it"

# ---- notarising: the app, stapled, then the DMG
notary=(--key "${NOTARY_KEY_PATH:-}" --key-id "${NOTARY_KEY_ID:-}" --issuer "${NOTARY_ISSUER:-}")
notarise=no
if [[ $sign_as == - ]]; then
    say "not notarising: an ad hoc signature can't be"
elif [[ -z ${NOTARY_KEY_ID:-} || -z ${NOTARY_ISSUER:-} || -z ${NOTARY_KEY_PATH:-} ]]; then
    say "not notarising: set NOTARY_KEY_ID, NOTARY_ISSUER and NOTARY_KEY_PATH (macos/README.md, \"Releases\")"
else
    notarise=yes
fi
submit() {   # notarytool's answer, or its log and a stop
    local answer id
    # NOTARY_WAIT_WRAP, when set, is a command the wait runs under, its stdout notarytool's alone: mac-m4's ship sets
    # `sh ~/Documents/loupe-heavy.sh idle loupe-ship --`, so its build lane is free while Apple checks (MB-636)
    answer=$(${=NOTARY_WAIT_WRAP:-} xcrun notarytool submit "$1" $notary --wait --output-format json)
    id=$(print -r -- "$answer" | plutil -extract id raw -o - -)
    if [[ $(print -r -- "$answer" | plutil -extract status raw -o - -) != Accepted ]]; then
        xcrun notarytool log "$id" $notary >&2 || true
        die "notarising $1 wasn't accepted (submission $id)"
    fi
    say "notarised $(basename "$1") (submission $id)"
}
if [[ $notarise == yes ]]; then
    ditto -c -k --keepParent "$app" "$build/Pointman.zip"
    submit "$build/Pointman.zip"
    xcrun stapler staple "$app"
fi

# ---- the DMG: the app and a link to Applications, to drag it onto
dmg=$out/Pointman-$version.dmg
stage=$build/dmg
rm -rf "$stage" "$dmg"
mkdir -p "$stage"
ditto "$app" "$stage/Pointman.app"
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -volname Pointman -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
rm -rf "$stage"
if [[ $sign_as != - ]]; then
    codesign --force $timestamp --sign "$sign_as" "$dmg"
fi
if [[ $notarise == yes ]]; then
    submit "$dmg"
    xcrun stapler staple "$dmg"
fi
# and as Pointman.dmg, the name a release's "latest" link needs (releases/latest/download/Pointman.dmg, which the
# site's /download/mac goes to): the same file, linked
ln -f "$dmg" "$out/Pointman.dmg"
(cd "$out" && shasum -a 256 "${dmg:t}" > "${dmg:t}.sha256" && shasum -a 256 Pointman.dmg > Pointman.dmg.sha256)

signed_as=${identity:-ad hoc}
notarised=$([[ $notarise == yes ]] && print "notarised and stapled" || print "not notarised")
say "made ${dmg:t} ($signed_as; $notarised)"
say "  $dmg, and as $out/Pointman.dmg"
say "  sha-256 $(cut -d' ' -f1 < "$dmg.sha256")"

# ---- publishing (--publish): only what another Mac's Gatekeeper takes, as the latest release
[[ $publish == yes ]] || exit 0
[[ $sign_as != - && $notarise == yes ]] || die "not publishing: it isn't signed as Developer ID and notarised"
spctl -a -vv -t exec "$app" || die "not publishing: Gatekeeper refuses the app"
spctl -a -vv -t open --context context:primary-signature "$dmg" || die "not publishing: Gatekeeper refuses the DMG"
xcrun stapler validate "$app" || die "not publishing: the app's staple doesn't validate"
xcrun stapler validate "$dmg" || die "not publishing: the DMG's staple doesn't validate"
gh release create "mac-$version" --repo "$releases" --latest --title "Pointman for Mac $version" \
    --notes "Pointman for Mac $version, from https://github.com/pointman-ai/pointman/commit/$commit: signed as Developer ID, notarised and stapled. SHA-256 $(cut -d' ' -f1 < "$dmg.sha256")." \
    "$dmg" "$out/Pointman.dmg" "$dmg.sha256" "$out/Pointman.dmg.sha256"
say "published mac-$version: https://github.com/$releases/releases/latest/download/Pointman.dmg"
