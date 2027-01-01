# Releasing

A version tag starts `.github/workflows/release.yml`. It builds the signed macOS and
Android apps and publishes them in one GitHub release. The release appears only when it has every
file.

1. In a pull request, set the new `version` in `Cargo.toml` and run `cargo check`, which updates
   `Cargo.lock`. The apps take their version from there. It has three numbers, and the last two go
   up to 99.
2. After the merge, tag the commit of `main`:

   ```sh
   git fetch && git tag v0.1.1 origin/main && git push origin v0.1.1
   ```

3. Wait for the release: `gh run watch`. When the stapler fails, Apple refused the macOS app. Then
   `xcrun notarytool log <id>` gives the reason, and the id is in the log of the job.
4. Build and install the iOS app. See iOS.

The installed macOS and Android apps offer the latest release. To take one back, publish a higher
version, because an app never goes to a lower one.

## iOS

The iOS app contains the identifiers of your registered devices, and everyone can download the files
of a public repository. So never add `Dorure.ipa` to a release or to the artifacts of a workflow.

1. Once, add the Apple account of the team in the settings of Xcode, connect the device and turn on
   its Developer Mode.
2. Build the app, and install it over USB or over the same Wi-Fi:

   ```sh
   DORURE_TEAM_ID=AB12CD34EF apps/apple/build-ios.sh
   xcrun devicectl list devices
   xcrun devicectl device install app --device <name> \
     target/ios/Dorure.xcarchive/Products/Applications/Dorure.app
   ```

For an update, run step 2 again. Your tasks stay.

## Setup

Do this once. The commands run at the root of the repo.

### Apple

1. At <https://developer.apple.com/account/resources/certificates>, create a **Developer ID
   Application** certificate. Open it, so that it lands in your login keychain.
2. In Keychain Access, select it with its private key and export it as `certificates.p12` with a
   password.
3. At <https://account.apple.com>, create an app-specific password for the notary service.
4. Store them:

   ```sh
   gh variable set APPLE_TEAM_ID --body AB12CD34EF
   base64 -i certificates.p12 | gh secret set APPLE_CERTIFICATES
   gh secret set APPLE_CERTIFICATES_PASSWORD
   gh secret set APPLE_ID
   gh secret set APPLE_APP_PASSWORD
   rm certificates.p12
   ```

### Updates of the macOS app

The app takes only updates that are signed with the key whose public half is in
`apps/apple/Mac-Info.plist`. The private half is in the login keychain of the Mac that made it, under
the account `dorure`. Keep a copy, because without it no installed app can update. The tools come
with a build of the app:

```sh
target/xcode/SourcePackages/artifacts/sparkle/Sparkle/bin/generate_keys --account dorure -x sparkle.key
gh secret set SPARKLE_KEY < sparkle.key
rm sparkle.key
```

### Android

Create the key of the releases, with the same password for both questions. Keep a copy of the file
and the password, because Android refuses an update that has another key.

```sh
keytool -genkeypair -keystore release.keystore -alias dorure -keyalg RSA -keysize 4096 \
  -validity 36500 -dname CN=Dorure
base64 -i release.keystore | gh secret set ANDROID_KEYSTORE
gh secret set ANDROID_KEYSTORE_PASSWORD
```

## Build a release on your Mac

```sh
apps/apple/build-mac.sh                        # without a team: an ad hoc signature, for a test
DORURE_KEYSTORE=/path/to/release.keystore DORURE_KEYSTORE_PASSWORD=… \
  apps/android/gradlew -p apps/android --no-configuration-cache assembleRelease
```

Only a release build of the macOS app looks for updates, and only an APK that has the key of the
releases.
