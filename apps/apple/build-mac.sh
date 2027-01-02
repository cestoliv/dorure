#!/bin/bash
# Builds the macOS release: target/macos/Dorure.dmg, and appcast.xml, in which the installed apps
# find it. The version is that of Cargo.toml.
# DORURE_TEAM_ID signs it with the Developer ID certificate of that team in the keychain. Then
# DORURE_APPLE_ID and DORURE_APPLE_PASSWORD, an app-specific password, notarize it. Without a team,
# the signature is ad hoc, which is enough for a test on this Mac.
# The key of the updates is DORURE_SPARKLE_KEY, or the one of the account "dorure" in the keychain.
set -euo pipefail

cd "$(dirname "$0")/../.."
team=${DORURE_TEAM_ID-}
if [ -n "$team" ]; then
  # Here, and not after a long build.
  : "${DORURE_APPLE_ID:?}" "${DORURE_APPLE_PASSWORD:?}"
fi
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
out=target/macos
rm -rf "$out"
mkdir -p "$out/dmg"

apps/apple/build-core.sh
xcodegen generate --spec apps/apple/project.yml
settings=(MARKETING_VERSION="$version" CURRENT_PROJECT_VERSION="$version")
if [ -n "$team" ]; then
  # Apple notarizes only a hardened app. One with an ad hoc signature could not load Sparkle then.
  settings+=(DEVELOPMENT_TEAM="$team" CODE_SIGN_STYLE=Manual ENABLE_HARDENED_RUNTIME=YES
    "CODE_SIGN_IDENTITY=Developer ID Application")
fi
xcodebuild -quiet -project apps/apple/Dorure.xcodeproj -scheme Dorure -configuration Release \
  -destination 'generic/platform=macOS' -derivedDataPath target/xcode \
  -archivePath "$out/Dorure.xcarchive" "${settings[@]}" archive

if [ -n "$team" ]; then
  # The export also signs the programs inside Sparkle, which the archive does not.
  cat > "$out/export.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>method</key><string>developer-id</string>
  <key>signingStyle</key><string>manual</string>
  <key>signingCertificate</key><string>Developer ID Application</string>
  <key>teamID</key><string>$team</string>
</dict>
</plist>
EOF
  xcodebuild -exportArchive -archivePath "$out/Dorure.xcarchive" -exportPath "$out/dmg" \
    -exportOptionsPlist "$out/export.plist"
  # The export adds its logs.
  find "$out/dmg" -mindepth 1 -maxdepth 1 ! -name Dorure.app -delete
else
  ditto "$out/Dorure.xcarchive/Products/Applications/Dorure.app" "$out/dmg/Dorure.app"
fi
codesign --verify --deep --strict "$out/dmg/Dorure.app"

ln -s /Applications "$out/dmg/Applications"
mkdir "$out/feed"
dmg=$out/feed/Dorure.dmg
hdiutil create -quiet -volname Dorure -srcfolder "$out/dmg" -format ULFO "$dmg"
if [ -n "$team" ]; then
  codesign --sign "Developer ID Application" --timestamp "$dmg"
  xcrun notarytool submit "$dmg" --apple-id "$DORURE_APPLE_ID" --password "$DORURE_APPLE_PASSWORD" \
    --team-id "$team" --wait
  # It fails when Apple refused the app.
  xcrun stapler staple "$dmg"
fi

# After the stapler, which changes the file that this signs.
appcast=(target/xcode/SourcePackages/artifacts/sparkle/Sparkle/bin/generate_appcast
  --download-url-prefix "https://github.com/cestoliv/dorure/releases/download/v$version/"
  -o "$out/appcast.xml" "$out/feed")
if [ -n "${DORURE_SPARKLE_KEY-}" ]; then
  "${appcast[@]}" --ed-key-file - <<< "$DORURE_SPARKLE_KEY"
else
  "${appcast[@]}" --account dorure
fi
# Without a key that fits the one in the app, it only warns.
grep -q 'sparkle:edSignature=' "$out/appcast.xml"
mv "$dmg" "$out/"
echo "$out/Dorure.dmg $out/appcast.xml"
