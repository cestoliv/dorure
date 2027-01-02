# dorure
Agent-first todo app: Rust backend, CLI and MCP, native iOS, macOS and Android apps

To run the server and create the first account, see "Commands" in
[CLAUDE.md](CLAUDE.md).

The apps have their own instructions: [Apple](apps/apple/README.md) and
[Android](apps/android/README.md).

## Install the apps

Each [release](https://github.com/cestoliv/dorure/releases/latest) has the macOS and Android apps.

- **macOS** (Apple silicon, macOS 15 or later): open `Dorure.dmg` and move Dorure to Applications.
  The app finds its updates and offers to install them. **Check for Updates…** in the app menu looks
  at once.
- **Android** (10 or later): open `Dorure.apk` on the device. The first time, Android asks you to
  allow apps from this source. When the app starts, it offers a newer release. Android then asks you
  to allow apps from Dorure, once.
- **iOS** (18 or later): build it on your Mac, because the file names your devices and the releases
  are public. See "iOS" in [RELEASING.md](RELEASING.md). The app does not look for updates.

To make a release, see [RELEASING.md](RELEASING.md).
