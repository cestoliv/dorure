# Android app

A native Compose app. It holds only UI and platform code. The logic comes from
`crates/core` through UniFFI.

- `:core` is the Rust core. Gradle builds it with cargo, for arm64-v8a and x86_64, and writes its
  Kotlin API. It has two packages: `fr.chevro.dorure.core` and `fr.chevro.dorure.domain`.
- `:design` holds the colours, the text styles, the icons and the emoji.
- `:app` is the app. `Account` holds the session, the `Client` and the sync. The screens read from
  the `Client` again each time `Account.revision` grows.

You need JDK 17, rustup, the Android SDK 36 with the NDK 27.1.12297006, and
`cargo install cargo-ndk --version 4.1.2 --locked`. Set `ANDROID_HOME`. The linter comes with
`brew install ktlint`, and CI uses 2.0.0.

## Commands

Run them in this folder:

```sh
./gradlew :app:installDebug -PcargoProfile=dev -Pabis=arm64-v8a
./gradlew :core:assembleRelease

./gradlew testDebugUnitTest
./gradlew connectedDebugAndroidTest -PcargoProfile=dev -Pabis=arm64-v8a
./gradlew lint
ktlint
```

`-PcargoProfile=dev` builds the core faster, and `-Pabis` builds only the ABI of your device.
Without them, a build has an optimized core for both. The debug APK has the debug key of your
machine as its signature, and it lands in `app/build/outputs/apk/debug/`. With more than one device, set
`ANDROID_SERIAL`, because Gradle runs the tests on all of them.

A release APK has a signature only with the key of the releases, and only then does the app look for
updates. See [RELEASING.md](../../RELEASING.md).

## Run it against a local server

From the root of the repo, with the Postgres of `CLAUDE.md`:

```sh
cargo run -p dorure-server --example e2e
adb reverse tcp:3000 tcp:3000
```

Then sign in to `http://127.0.0.1:3000`, which is the emulator's way to your machine now. The head of
`crates/server/examples/e2e.rs` has the account. The flows need the same two commands.

## Rules

- Put a screen in `DorureTheme`, and take the colours from `DorureTheme.colors`.
- Use `DorureIcon` for an icon. It grows with the font scale.
- The core throws a `CoreException`. A malformed id or date is another exception, so end with
  `catch (error: Exception)`. In a coroutine, throw a `CancellationException` again.
- Call `Client.run()` and `Client.sync()` on `Dispatchers.IO`. To cancel the coroutine ends them.
- Work that must survive a rotation, such as a sign-up, runs in the scope of `Account`.
- Do not put a password or the link of an invitation in `rememberSaveable`. Android writes it to the
  disk.
- Never open the store of the core with the SQLite of Android while a `Client` has it open. It
  breaks the file.
