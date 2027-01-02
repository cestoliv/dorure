import Combine
import DorureDesign
import SwiftUI

@main
struct DorureApp: App {
  @State private var account: Account

  init() {
    #if DEBUG
      // Before the account, which reads the profile.
      Profile.resetIfAsked()
      Profile.breakStoresIfAsked()
    #endif
    account = Account()
  }

  var body: some Scene {
    #if os(macOS)
      // One window, because the whole app is one account.
      Window("Dorure", id: "main") { RootView(account: account) }
        .defaultSize(width: 980, height: 640)
        .commands {
          UpdateCommands()
          GoCommands()
        }
    #else
      WindowGroup { RootView(account: account) }
    #endif
  }
}

private struct RootView: View {
  let account: Account
  @Environment(\.scenePhase) private var scenePhase

  var body: some View {
    content
      .environment(account)
      .tint(Color.dorure.accent)
      .task { await account.start() }
  }

  @ViewBuilder private var content: some View {
    switch account.phase {
    case .busy:
      ProgressView()
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color.dorure.background)
    case .signedOut:
      LoginView(account: account)
    case .signedIn(let store):
      shell
        .environment(store)
        // Nothing on screen outlives its account.
        .id(ObjectIdentifier(store))
        .task { await store.followNetwork() }
        .onChange(of: scenePhase) {
          if scenePhase == .active { store.wake() }
        }
        .onReceive(dayChanges) { _ in store.updateToday() }
    }
  }

  private var shell: some View {
    #if os(macOS)
      MacShell()
    #else
      PhoneShell()
    #endif
  }

  private var dayChanges: some Publisher<Notification, Never> {
    let center = NotificationCenter.default
    return center.publisher(for: .NSCalendarDayChanged)
      .merge(with: center.publisher(for: .NSSystemTimeZoneDidChange))
      .receive(on: DispatchQueue.main)
  }
}
