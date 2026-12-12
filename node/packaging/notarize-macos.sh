#!/bin/sh
# A release's macOS pointman signed with the Developer ID and notarised by Apple (MB-1117), for a download a browser
# quarantines (curl's, install.sh's and Homebrew's aren't, so they run it as it is). Without --submit it's a dry run:
# it says what it would sign and send, and signs nothing, as both go out under the Apple account holder's name.
# Signing changes the binary: run release-files.sh on the folder again after, for install.sh's and the formula's sums.
#   node/packaging/notarize-macos.sh <dist>/pointman-<version>-macos-arm64.tar.gz [--submit]
# POINTMAN_SIGN_IDENTITY: a "Developer ID Application: …" identity [this Mac's first]; NOTARY_KEY_PATH, NOTARY_KEY_ID
# and NOTARY_ISSUER: App Store Connect's API key, as macos/Tools/release.sh takes them.
set -eu
tarball=$1
identity=${POINTMAN_SIGN_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1)}
case $identity in "Developer ID Application:"*) ;; *) echo "no Developer ID Application identity: $identity" >&2; exit 1 ;; esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xzf "$tarball" -C "$tmp"
if [ "${2:-}" != --submit ]; then
    echo "dry run, nothing signed or sent. Now: $(codesign -dv "$tmp/pointman" 2>&1 | grep -E '^Signature' || echo unsigned)"
    echo "would sign: codesign --force --options runtime --timestamp --sign '<the Developer ID>' --identifier ai.pointman.node pointman"
    echo "would send: xcrun notarytool submit pointman.zip --key \$NOTARY_KEY_PATH --key-id \$NOTARY_KEY_ID --issuer \$NOTARY_ISSUER --wait"
    echo "then pack $tarball again"
    exit 0
fi
codesign --force --options runtime --timestamp --sign "$identity" --identifier ai.pointman.node "$tmp/pointman"
codesign --verify --strict --verbose=1 "$tmp/pointman"
ditto -c -k "$tmp/pointman" "$tmp/pointman.zip"
xcrun notarytool submit "$tmp/pointman.zip" --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" --wait
tar -czf "$tarball" -C "$tmp" pointman LICENSE NOTICE
echo "signed and notarised $tarball: run release-files.sh on its folder again"
