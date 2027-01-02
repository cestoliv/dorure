#!/bin/bash
# Builds the signed iOS app, target/ios/Dorure.ipa. It runs on the devices that the team registered.
# With --ad-hoc, it has a distribution signature in place of a development one.
# Xcode makes the certificate and the profile at Apple when they are missing, so it needs an Apple
# account of the team in its settings.
set -euo pipefail

case "${1-}" in
  "") method=debugging ;;
  --ad-hoc) method=release-testing ;;
  *) echo "usage: $0 [--ad-hoc]" >&2; exit 2 ;;
esac
team=${DORURE_TEAM_ID:?"set it to the id of the Apple team, such as AB12CD34EF"}

cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
out=target/ios
rm -rf "$out"
mkdir -p "$out"

apps/apple/build-core.sh
xcodegen generate --spec apps/apple/project.yml
xcodebuild -project apps/apple/Dorure.xcodeproj -scheme Dorure -configuration Release \
  -destination 'generic/platform=iOS' -derivedDataPath target/xcode \
  -archivePath "$out/Dorure.xcarchive" -allowProvisioningUpdates DEVELOPMENT_TEAM="$team" \
  MARKETING_VERSION="$version" CURRENT_PROJECT_VERSION="$version" archive

cat > "$out/export.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>method</key><string>$method</string>
  <key>signingStyle</key><string>automatic</string>
  <key>teamID</key><string>$team</string>
</dict>
</plist>
EOF
xcodebuild -exportArchive -archivePath "$out/Dorure.xcarchive" -exportPath "$out" \
  -exportOptionsPlist "$out/export.plist" -allowProvisioningUpdates
echo "$out/Dorure.ipa"
