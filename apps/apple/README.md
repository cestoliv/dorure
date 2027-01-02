# Apple app

One SwiftUI multiplatform project for iOS and macOS. It holds only UI and
platform code. The logic comes from `crates/core` through UniFFI.

- `build-core.sh` builds the Rust core into `DorureKit`. Run it again after a change in
  `crates/core` or `crates/domain`. With `--debug`, it builds faster.
- `DorureKit` is a Swift package with two modules. `DorureCore` is the Rust core.
  `DorureDesign` holds the colours, the text styles, the icons and the emoji.
- `project.yml` describes the app. `xcodegen` makes `Dorure.xcodeproj` from it.

Git ignores the results of `build-core.sh` and `xcodegen`. You need Xcode 26, rustup
and `brew install xcodegen swiftlint`. CI uses XcodeGen 2.49.1 and SwiftLint 0.65.1.

## Commands

Run them in this folder:

```sh
./build-core.sh --debug
xcodegen generate
open Dorure.xcodeproj

swift test --package-path DorureKit
swiftlint --strict
git ls-files -co --exclude-standard -- '*.swift' ':!:**/Generated/**' | xargs swift format lint --strict
```

To build without Xcode, name a simulator or the Mac:

```sh
xcodebuild -project Dorure.xcodeproj -scheme Dorure \
  -destination 'platform=iOS Simulator,name=iPhone 17' -derivedDataPath ../../target/xcode build
xcodebuild -project Dorure.xcodeproj -scheme Dorure \
  -destination 'platform=macOS,arch=arm64' -derivedDataPath ../../target/xcode build
```

To run the app, choose the scheme `Dorure` in Xcode, and a simulator or the Mac. In a debug build,
the environment variable `DORURE_PROFILE` gives the app a store, a Keychain item and settings of
its own, for example for a second account. It can be any name without a slash.

## UI tests

`DorureUITests` runs on iOS and macOS, against a server for tests. Start it from the root of the
repo with `DATABASE_URL`, as the `CLAUDE.md` there says. Give it a free port with `DORURE_LISTEN`:

```sh
DORURE_LISTEN=127.0.0.1:3000 cargo run -p dorure-server --example e2e
```

Then run this here, once for each destination of above:

```sh
TEST_RUNNER_DORURE_E2E_SERVER=http://127.0.0.1:3000 xcodebuild -project Dorure.xcodeproj -scheme Dorure \
  -destination 'platform=iOS Simulator,name=iPhone 17' -derivedDataPath ../../target/xcode test
```

- The tests use the `DORURE_PROFILE` named `test`, so your own account stays as it is. With
  `DORURE_RESET` too, a debug build deletes what the profile keeps, before it starts. On a Mac, only
  empty settings can stay, in `~/Library/Preferences/fr.chevro.dorure.test.plist`.
- With `DORURE_BREAK_STORE`, a debug build writes text over the stores of the profile, before it
  starts, so that they cannot open.
- On a Mac, the tests use the pointer and the keyboard, and macOS asks for your password to enable
  the automation mode. Without an answer, they end with "Timed out while enabling automation mode".
  To stop the question on this Mac, for every checkout, run
  `sudo automationmodetool enable-automationmode-without-authentication` once. The tests still need
  a session that is logged in and unlocked.
- When a test ends with "Test crashed with signal kill", look at the free disk space. macOS can end
  the test runner to free some.

## Signed iOS build

```sh
DORURE_TEAM_ID=AB12CD34EF ./build-ios.sh
```

It writes `target/ios/Dorure.ipa` with a development signature. With `--ad-hoc`, it has a
distribution signature. Add the Apple account of the team to Xcode first, and register your devices.
The script can create the app id, the certificate and the profile at Apple.

`build-mac.sh` builds the DMG for macOS. [RELEASING.md](../../RELEASING.md) has more about both.

## Rules

- Write `Color.dorure.accent`, because `.dorure.accent` does not compile in `foregroundStyle`.
- Use `IconView` for an icon. Use `PhosphorIcon.image` only where SwiftUI takes nothing but an
  `Image`, such as a tab item, because its size is fixed.
- The core throws a `CoreError`. A malformed id or date is another error, so end with a plain
  `catch`.
- Never log a `Session` or an `InvitationLink`, because Swift prints the token in it.
- On iOS 26, SwiftUI gives the identifier of a `Tab` to UIKit too late. `TabIdentifiers` sets it.
- Only `Client.stop()` ends `Client.run()`. To cancel the `Task` has no effect.
- Put the store of the core in a folder of its own, and exclude the folder from backups with
  `isExcludedFromBackup`. SQLite keeps more files next to the store. A copy on another device
  would have the same clock node, and the server could not tell their changes apart.
