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

## Rules

- Write `Color.dorure.accent`, because `.dorure.accent` does not compile in `foregroundStyle`.
- Use `IconView` for an icon. Use `PhosphorIcon.image` only where SwiftUI takes nothing but an
  `Image`, such as a tab item, because its size is fixed.
- The core throws a `CoreError`. A malformed id or date is another error, so end with a plain
  `catch`.
- Only `Client.stop()` ends `Client.run()`. To cancel the `Task` has no effect.
- Put the store of the core in a folder of its own, and exclude the folder from backups with
  `isExcludedFromBackup`. SQLite keeps more files next to the store. A copy on another device
  would have the same clock node, and the server could not tell their changes apart.
