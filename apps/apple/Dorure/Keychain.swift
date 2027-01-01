import DorureCore
import Foundation
import Security

/// Holds the session. On macOS, it is the login Keychain, because the data protection Keychain
/// refuses an app with an ad hoc signature.
enum Keychain {
  struct Failure: LocalizedError {
    let status: OSStatus

    var errorDescription: String? {
      let reason = SecCopyErrorMessageString(status, nil) as String? ?? "error \(status)"
      return "The Keychain failed: \(reason)"
    }
  }

  /// The core gives no `Codable` type.
  private struct Stored: Codable {
    let serverUrl, token, userId, email, displayName: String
    let isAdmin, emailVerified: Bool
  }

  private static var item: [CFString: Any] {
    [kSecClass: kSecClassGenericPassword, kSecAttrService: Profile.id, kSecAttrAccount: "session"]
  }

  static func read() throws -> Session? {
    var query = item
    query[kSecReturnData] = true
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = result as? Data else {
      throw Failure(status: status)
    }
    let stored = try JSONDecoder().decode(Stored.self, from: data)
    return Session(
      serverUrl: stored.serverUrl, token: stored.token,
      user: User(
        id: stored.userId, email: stored.email, displayName: stored.displayName,
        isAdmin: stored.isAdmin, emailVerified: stored.emailVerified))
  }

  static func save(_ session: Session) throws {
    let user = session.user
    let stored = Stored(
      serverUrl: session.serverUrl, token: session.token, userId: user.id, email: user.email,
      displayName: user.displayName, isAdmin: user.isAdmin, emailVerified: user.emailVerified)
    var new = item
    new[kSecValueData] = try JSONEncoder().encode(stored)
    new[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlock
    try delete()
    let status = SecItemAdd(new as CFDictionary, nil)
    guard status == errSecSuccess else { throw Failure(status: status) }
  }

  static func delete() throws {
    let status = SecItemDelete(item as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw Failure(status: status)
    }
  }
}
