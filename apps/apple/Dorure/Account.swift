import DorureCore
import Foundation
import Observation

#if os(iOS)
  import UIKit
#else
  import SystemConfiguration
#endif

/// Where this copy of the app keeps its account.
enum Profile {
  #if DEBUG
    /// UI tests give one, so that they never touch the account of the developer.
    private static let name = {
      let name = ProcessInfo.processInfo.environment["DORURE_PROFILE"] ?? ""
      // With `..`, a reset could delete the folder of the real account.
      precondition(!name.contains("/"), "DORURE_PROFILE cannot contain a slash")
      return name
    }()
  #endif

  /// The bundle id, and the name of the profile in a debug build.
  static let id: String = {
    let bundle = Bundle.main.bundleIdentifier ?? "fr.chevro.dorure"
    #if DEBUG
      if !name.isEmpty { return "\(bundle).\(name)" }
    #endif
    return bundle
  }()

  static var defaults: UserDefaults {
    id == Bundle.main.bundleIdentifier ? .standard : UserDefaults(suiteName: id) ?? .standard
  }

  private static let folder = URL.applicationSupportDirectory.appending(
    component: id, directoryHint: .isDirectory)

  /// The store of a user. Each one has a folder, so two accounts never mix.
  static func store(of userId: Uuid) -> URL {
    folder.appending(
      components: "accounts", userId, "dorure.db", directoryHint: .notDirectory)
  }

  #if DEBUG
    /// Deletes all that the profile keeps, when a UI test asks with `DORURE_RESET`. Without a name,
    /// this would be the real account.
    static func resetIfAsked() {
      guard !name.isEmpty, ProcessInfo.processInfo.environment["DORURE_RESET"] != nil else {
        return
      }
      try? FileManager.default.removeItem(at: folder)
      try? Keychain.delete()
      defaults.removePersistentDomain(forName: id)
    }

    /// Writes text over the stores of the profile, when a UI test asks with `DORURE_BREAK_STORE`.
    static func breakStoresIfAsked() {
      guard !name.isEmpty, ProcessInfo.processInfo.environment["DORURE_BREAK_STORE"] != nil else {
        return
      }
      let accounts = folder.appending(component: "accounts")
      // Also the files next to a store, because SQLite can read it from them. A folder refuses it.
      for path in FileManager.default.subpaths(atPath: accounts.path) ?? [] {
        try? Data("This is not a store.".utf8).write(to: accounts.appending(path: path))
      }
    }
  #endif
}

/// Who is signed in on this device.
@MainActor @Observable
final class Account {
  enum Phase {
    /// Opens the store at launch, or signs out.
    case busy
    case signedOut
    case signedIn(Store)
  }

  private(set) var phase = Phase.busy
  /// Why the login screen is there, when the person did not ask for it.
  private(set) var notice: String?
  /// The user whose store did not open. The login screen offers to delete it.
  private(set) var brokenUser: Uuid?
  /// What sign-out would lose. Not `nil` while the app asks.
  var signOutQuestion: String?
  /// The last ones stay filled in.
  var server = Profile.defaults.string(forKey: "server") ?? ""
  var email = Profile.defaults.string(forKey: "email") ?? ""

  /// Opens the account of the last launch.
  func start() async {
    guard case .busy = phase else { return }
    do {
      let session = try await Task.detached { () -> Session? in
        guard let session = try Keychain.read() else { return nil }
        // On iOS, the Keychain survives an uninstall.
        guard FileManager.default.fileExists(atPath: Profile.store(of: session.user.id).path) else {
          try Keychain.delete()
          return nil
        }
        return session
      }.value
      if let session {
        enter(session, try await openStore(of: session))
      } else {
        phase = .signedOut
      }
    } catch {
      notice = message(for: error)
      phase = .signedOut
    }
  }

  func signIn(password: String) async throws {
    notice = nil
    try await keep(
      DorureCore.signIn(
        serverUrl: server, email: email, password: password, deviceName: deviceName))
  }

  func join(_ invitation: InvitationLink, email: String, password: String) async throws {
    try await keep(
      DorureCore.join(
        invitation: invitation, email: email, password: password, deviceName: deviceName))
  }

  /// Throws only when there is no new account. When the sign-in after it fails, the login screen
  /// has to say why, because the invitation works once.
  func signUp(_ invitation: InvitationLink, name: String, password: String) async throws {
    let user = try await DorureCore.signUp(
      invitation: invitation, displayName: name, password: password,
      timeZone: TimeZone.autoupdatingCurrent.identifier)
    server = invitation.serverUrl
    email = user.email
    do {
      try await signIn(password: password)
    } catch {
      notice = message(for: error)
    }
  }

  func askToSignOut() async {
    guard case .signedIn(let store) = phase else { return }
    let unsent = try? await store.read { try $0.pendingCount() }.get()
    signOutQuestion =
      switch unsent {
      case 0: "This deletes the data of Dorure on this device. The server keeps it."
      case 1: "1 change is not on the server yet. It will be lost."
      case .some(let count): "\(count) changes are not on the server yet. They will be lost."
      case nil: "Changes that are not on the server yet will be lost."
      }
  }

  func signOut() async {
    guard case .signedIn(let store) = phase else { return }
    phase = .busy
    notice = nil
    await store.stop()
    await deleteData(of: store.user.id)
    phase = .signedOut
    revoke(store.client)
  }

  /// Deletes the store that did not open, so that the next sign-in makes a new one.
  func deleteBrokenStore() async {
    guard let userId = brokenUser else { return }
    notice = nil
    await deleteData(of: userId)
    if notice == nil { brokenUser = nil }
  }

  /// Leaves the reason in `notice` when it fails.
  private func deleteData(of userId: Uuid) async {
    do {
      try await Task.detached {
        // The store first. The next start drops a session without a store, but the next sign-in
        // would send the changes of a store that is still there.
        let store = Result {
          let folder = Profile.store(of: userId).deletingLastPathComponent()
          // It is gone already when only the Keychain failed the last time.
          guard FileManager.default.fileExists(atPath: folder.path) else { return }
          try FileManager.default.removeItem(at: folder)
        }
        // Also when the store stays, because the person is signed out.
        let session = Result {
          // A store that did not open can be of another user than the session.
          if let kept = try? Keychain.read(), kept.user.id != userId { return }
          try Keychain.delete()
        }
        try store.get()
        try session.get()
      }.value
    } catch {
      notice = "Dorure could not delete its data on this device. \(error.localizedDescription)"
    }
  }

  private func openStore(of session: Session) async throws -> Client {
    do {
      let client = try await Task.detached { try open(session) }.value
      // Here, because a sign-in can still fail after it, and this store is fine.
      brokenUser = nil
      return client
    } catch CoreError.Storage(let message) {
      let error = CoreError.Storage(message: message)
      brokenUser = session.user.id
      // The login screen explains its button, also after a try on the screen of an invitation.
      notice = Dorure.message(for: error)
      throw error
    }
  }

  private func keep(_ session: Session) async throws {
    let client: Client
    do {
      client = try await openStore(of: session)
      try await Task.detached { try Keychain.save(session) }.value
    } catch {
      // Nobody will use this session. The store on disk can be what failed, so this needs none.
      if let client = try? Client.open(
        path: ":memory:", serverUrl: session.serverUrl, token: session.token)
      {
        revoke(client)
      }
      throw error
    }
    server = session.serverUrl
    email = session.user.email
    Profile.defaults.set(server, forKey: "server")
    Profile.defaults.set(email, forKey: "email")
    enter(session, client)
  }

  private func enter(_ session: Session, _ client: Client) {
    let store = Store(user: session.user, client: client)
    notice = nil
    signOutQuestion = nil
    phase = .signedIn(store)
    Task {
      let sessionEnded = await store.run()
      // After a sign-out, this store is not the one of the account any more.
      guard sessionEnded, case .signedIn(let current) = phase, current === store else { return }
      // The store stays, because it can hold changes that the server does not have.
      try? await Task.detached { try Keychain.delete() }.value
      notice = "Your session ended. Sign in again."
      phase = .signedOut
    }
  }

  /// Best effort. Nobody waits for it, because the server can be out of reach. It needs only the
  /// token that the client has in memory, not the store.
  private func revoke(_ client: Client) {
    Task { try? await client.signOut() }
  }

  /// What the list of sessions on the server shows.
  private var deviceName: String {
    #if os(macOS)
      // `Host` can wait for the network.
      SCDynamicStoreCopyComputerName(nil, nil) as String? ?? "Mac"
    #else
      UIDevice.current.name
    #endif
  }
}

/// Opening can migrate the store, so call it away from the main actor.
private func open(_ session: Session) throws -> Client {
  let store = Profile.store(of: session.user.id)
  var folder = store.deletingLastPathComponent()
  try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
  // A copy on another device would have the same clock node.
  var values = URLResourceValues()
  values.isExcludedFromBackup = true
  try folder.setResourceValues(values)
  return try Client.open(path: store.path, serverUrl: session.serverUrl, token: session.token)
}

/// An error in words for a person.
func message(for error: any Error) -> String {
  guard let error = error as? CoreError else { return error.localizedDescription }
  return switch error {
  case .Refused(code: _, let message): message.prefix(1).uppercased() + message.dropFirst() + "."
  case .Unauthorized: "Your session ended. Sign in again."
  case .Offline: "The server does not answer. Check its address and your connection."
  case .Server: "The server has a problem. Try again later."
  case .Storage(let message): "Dorure could not use its data on this device: \(message)."
  case .NotFound: "It does not exist any more."
  }
}
