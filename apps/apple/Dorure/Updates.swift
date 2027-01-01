#if os(macOS)
  import Sparkle
  import SwiftUI

  /// Sparkle looks for a new release once a day, and when the person asks for it.
  struct UpdateCommands: Commands {
    /// `nil` in a debug build, because an update would replace it.
    private static let sparkle: SPUStandardUpdaterController? = {
      #if DEBUG
        nil
      #else
        SPUStandardUpdaterController(
          startingUpdater: true, updaterDelegate: nil, userDriverDelegate: nil)
      #endif
    }()

    private let updater = Self.sparkle?.updater

    var body: some Commands {
      CommandGroup(after: .appInfo) {
        if let updater {
          Button("Check for Updates…") { updater.checkForUpdates() }
        }
      }
    }
  }
#endif
