import DorureCore
import Foundation
import SQLite3
import Testing

private let workspace = "00000000-0000-0000-0000-000000000001"
private let actor = "00000000-0000-0000-0000-000000000002"
private let label = NewLabel(name: "Shop", color: nil, prompt: "", scopeProjectIds: [])

private func context(now: String = "2026-03-01T10:00") -> QuickAddContext {
  QuickAddContext(now: now, projects: [], labels: [], people: [], plain: [])
}

/// A store in a new folder. Nothing listens on the port of its server.
private final class Device: Sendable {
  let client: Client
  private let folder: URL
  private let store: String

  init() throws {
    folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    store = folder.appending(path: "dorure.db").path
    client = try Client.open(path: store, serverUrl: "http://127.0.0.1:1", token: "dct_a")
  }

  deinit { try? FileManager.default.removeItem(at: folder) }

  /// Only a pull adds a workspace, so this writes the row that a pull would write.
  func addWorkspace() {
    var database: OpaquePointer?
    #expect(sqlite3_open(store, &database) == SQLITE_OK)
    let insert = "INSERT INTO actors VALUES ('\(workspace)', '\(actor)')"
    #expect(sqlite3_exec(database, insert, nil, nil, nil) == SQLITE_OK)
    sqlite3_close(database)
  }
}

private final class LabelReader: Listener, @unchecked Sendable {
  private let client: Client
  private(set) var names: [String] = []

  init(_ client: Client) { self.client = client }

  func changed(change _: Change) {
    names = (try? client.labels(workspaceId: workspace).map(\.name)) ?? []
  }
}

@Suite(.timeLimit(.minutes(2)))
struct CoreTests {
  /// Each test has its own. The suite holds it, because the store goes away with it.
  private let device: Device

  init() throws { device = try Device() }

  @Test func parsesALine() throws {
    let added = try parseQuickAdd(input: "Hello Dorure p1 tomorrow", context: context())
    #expect(added.title == "Hello Dorure")
    #expect(added.priority == .p1)
    #expect(added.due == Moment(date: "2026-03-02", time: nil))
  }

  @Test func refusesAWrongClock() {
    #expect {
      try parseQuickAdd(input: "Hello", context: context(now: "tomorrow"))
    } throws: { error in
      guard case CoreError.Refused(code: "invalid", message: _) = error else { return false }
      return true
    }
  }

  @Test func aListenerCanCallTheClient() throws {
    device.addWorkspace()
    let reader = LabelReader(device.client)
    let subscription = device.client.subscribe(listener: reader)
    _ = try device.client.createLabel(workspaceId: workspace, new: label)
    #expect(reader.names == ["Shop"])
    #expect(try device.client.pendingCount() == 1)
    device.client.unsubscribe(subscription: subscription)
  }

  @Test func syncWithoutAServerIsOffline() async throws {
    await #expect {
      try await device.client.sync()
    } throws: { error in
      guard case CoreError.Offline = error else { return false }
      return true
    }
  }

  @Test func signInWithoutAServerIsOffline() async {
    await #expect {
      try await signIn(
        serverUrl: "http://127.0.0.1:1", email: "olive@example.com", password: "a",
        deviceName: "Test")
    } throws: { error in
      guard case CoreError.Offline = error else { return false }
      return true
    }
  }

  @Test func stopEndsRun() async {
    let (results, result) = AsyncStream.makeStream(of: Bool.self)
    // Not a task group: it would wait for `run`, which ignores a cancel, also after the deadline.
    Task { [device] in
      let ended: Void? = try? await device.client.run()
      result.yield(ended != nil)
    }
    // A stop from before the start of `run` is lost, so this repeats it.
    let stops = Task { [device] in
      for _ in 0..<1000 {
        device.client.stop()
        try await Task.sleep(for: .milliseconds(10))
      }
      result.yield(false)
    }
    #expect(await results.first { _ in true } == true)
    stops.cancel()
  }

  /// It is not a `CoreError`, but an app can catch it.
  @Test func aWrongIdIsAnError() throws {
    device.addWorkspace()
    let scoped = NewLabel(name: "Shop", color: nil, prompt: "", scopeProjectIds: ["nope"])
    let calls: [(Client) throws -> Void] = [
      { _ = try $0.task(id: "nope") },
      { _ = try $0.createLabel(workspaceId: "", new: label) },
      // Inside a record too.
      { _ = try $0.createLabel(workspaceId: workspace, new: scoped) },
    ]
    for call in calls {
      #expect {
        try call(device.client)
      } throws: {
        !($0 is CoreError)
      }
    }
    // The client still works.
    _ = try device.client.createLabel(workspaceId: workspace, new: label)
    #expect(try device.client.labels(workspaceId: workspace).map(\.name) == ["Shop"])
  }
}
