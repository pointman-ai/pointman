#!/bin/zsh
# Archive the iPhone/iPad app on Aurelio Inc.'s team and upload it to TestFlight (MB-119).
#
#   ios/Tools/testflight/testflight.sh <key_id> <issuer_id> <team_id>
#
# The App Store Connect API key is ~/.appstoreconnect/private_keys/AuthKey_<key_id>.p8; it signs in
# xcodebuild, so no Xcode account is needed. It must be an **Admin** key: an App Manager key can't use
# Apple's cloud-managed distribution certificate, and the export fails with "Cloud signing permission error"
# (13 Oct). The team needs at least one device registered (asc.py has none to add; Xcode's archive fails
# with "Your team has no devices" otherwise). The build number is the time, so each upload is new.
# The app record (ai.pointman.ios) must exist in App Store Connect: the API can't make it. asc.py beside
# this registers the bundle id, lists builds and makes the testers' group.
set -euo pipefail
KID=$1 ISS=$2 TEAM=$3
KEY=~/.appstoreconnect/private_keys/AuthKey_$KID.p8
[[ -f $KEY ]] || { echo "no key at $KEY" >&2; exit 1; }
HERE=${0:A:h}
ROOT=${HERE:h:h:h}
OUT=~/Library/Caches/pointman-testflight/$(date -u +%Y%m%d%H%M)
mkdir -p $OUT
AUTH=(-allowProvisioningUpdates -authenticationKeyPath "$KEY" -authenticationKeyID "$KID" -authenticationKeyIssuerID "$ISS")
sed "s/TEAM_ID/$TEAM/" $HERE/ExportOptions.plist > $OUT/export.plist
xcodebuild -project $ROOT/ios/MessageBoard.xcodeproj -scheme MessageBoard -configuration Release \
  -destination generic/platform=iOS -archivePath $OUT/Pointman.xcarchive \
  DEVELOPMENT_TEAM=$TEAM CURRENT_PROJECT_VERSION=$(date -u +%Y%m%d%H%M) "${AUTH[@]}" archive
xcodebuild -exportArchive -archivePath $OUT/Pointman.xcarchive -exportOptionsPlist $OUT/export.plist \
  -exportPath $OUT/export "${AUTH[@]}"
echo "uploaded: $OUT"
