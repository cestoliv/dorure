import DorureCore
import DorureDesign
import Network
import SwiftUI

/// The data of the account that is signed in.
@MainActor @Observable
final class Store {
  let user: User
  let client: Client
  /// Goes up with each change of the data.
  private(set) var revision = 0
  private(set) var isOffline = false
  /// Whether the last sync could not use the store.
  private(set) var isBroken = false
  /// The day of the user, like `2026-12-31`.
  private(set) var today = day()
  @ObservationIgnored private var isRunning = false
  @ObservationIgnored private var isStopped = false

  init(user: User, client: Client) {
    self.user = user
    self.client = client
    _ = client.subscribe(listener: Relay(store: self))
    client.setTimeZone(name: TimeZone.autoupdatingCurrent.identifier)
  }

  /// Syncs until `stop`. Returns whether the session ended.
  func run() async -> Bool {
    guard !isStopped else { return false }
    isRunning = true
    defer { isRunning = false }
    do {
      try await client.run()
    } catch CoreError.Unauthorized {
      return true
    } catch {}
    return false
  }

  /// Returns when nothing syncs any more.
  func stop() async {
    isStopped = true
    while isRunning {
      // Again and again, because a stop from before the start of `client.run` is lost.
      client.stop()
      try? await Task.sleep(for: .milliseconds(10))
    }
  }

  func wake() {
    updateToday()
    client.wake()
  }

  /// Wakes the client when the network changes. The first path is the one that it has already.
  func followNetwork() async {
    for await _ in NWPathMonitor().dropFirst() { client.wake() }
  }

  func updateToday() {
    client.setTimeZone(name: TimeZone.autoupdatingCurrent.identifier)
    let new = day()
    if new != today { today = new }
  }

  /// Reads away from the main actor, because a pull can hold the store for a while.
  func read<T: Sendable>(
    _ work: @escaping @Sendable (Client) throws -> T
  ) async -> Result<T, any Error> {
    let client = client
    return await Task.detached { Result { try work(client) } }.value
  }

  fileprivate func refresh(connection: Bool) {
    if connection {
      isOffline = client.isOffline()
      isBroken = client.isBroken()
    } else {
      revision += 1
    }
  }
}

/// Brings the changes to the main actor. They come from any thread.
private final class Relay: Listener {
  private weak let store: Store?

  init(store: Store) { self.store = store }

  func changed(change: Change) {
    Task { @MainActor [weak store] in store?.refresh(connection: change.connection) }
  }
}

/// What a read found, and for what.
struct Found<Value: Sendable> {
  let id: AnyHashable
  let result: Result<Value, any Error>
}

extension View {
  /// Puts what `read` finds into `found`, and reads again after each change. `id` is what `read`
  /// depends on, apart from the store.
  func reading<Value>(
    _ id: AnyHashable, into found: Binding<Found<Value>?>,
    read: @escaping @Sendable (Client) throws -> Value
  ) -> some View {
    modifier(Reading(id: id, read: read, found: found))
  }
}

private struct Reading<Value: Sendable>: ViewModifier {
  let id: AnyHashable
  let read: @Sendable (Client) throws -> Value
  @Binding var found: Found<Value>?
  @Environment(Store.self) private var store

  func body(content: Content) -> some View {
    content.task(id: [id, store.revision, store.today]) {
      let result = await store.read(read)
      if !Task.isCancelled { found = Found(id: id, result: result) }
    }
  }
}

/// A whole screen of what `read` finds.
struct StoreReader<Value: Sendable, Content: View>: View {
  let id: AnyHashable
  let read: @Sendable (Client) throws -> Value
  /// Which values stay on screen until the read for a new id ends.
  var keeps: (Value) -> Bool = { _ in false }
  var background = Color.dorure.background
  @ViewBuilder let content: (Value) -> Content
  @State private var found: Found<Value>?

  var body: some View {
    ZStack {
      switch current {
      case nil: LoadingView()
      case .success(let value): content(value)
      case .failure(let error): EmptyState(.warningCircle, message(for: error))
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(background)
    .reading(id, into: $found, read: read)
  }

  /// What another id found is not an answer for this one.
  private var current: Result<Value, any Error>? {
    guard let found else { return nil }
    if found.id == id { return found.result }
    guard case .success(let value) = found.result, keeps(value) else { return nil }
    return found.result
  }
}

struct LoadingView: View {
  @State private var isSlow = false

  var body: some View {
    ZStack {
      if isSlow {
        ProgressView()
          .accessibilityLabel("Loading")
          .accessibilityIdentifier("loading")
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .task {
      // Most reads end before this, and a flash would only distract.
      try? await Task.sleep(for: .milliseconds(200))
      isSlow = true
    }
  }
}

struct EmptyState: View {
  private let icon: PhosphorIcon
  private let text: String
  private let id: String

  init(_ icon: PhosphorIcon, _ text: String, id: String = "") {
    self.icon = icon
    self.text = text
    self.id = id
  }

  var body: some View {
    // It scrolls, because the largest text can need more than the screen.
    GeometryReader { space in
      ScrollView {
        VStack(spacing: Spacing.lg) {
          IconView(icon, size: 36).foregroundStyle(Color.dorure.textTertiary)
          Text(text)
            .textStyle(.body)
            .foregroundStyle(Color.dorure.textSecondary)
            .multilineTextAlignment(.center)
        }
        .accessibilityElement(children: .combine)
        // Here, because the scroll view around it is not one element.
        .accessibilityIdentifier(id)
        .padding(Spacing.xxl)
        .frame(maxWidth: .infinity, minHeight: space.size.height)
      }
      .scrollBounceBehavior(.basedOnSize)
    }
  }
}

/// Says why the last sync failed. At the bottom, so that the rows do not move.
struct OfflineBanner: View {
  @Environment(Store.self) private var store

  var body: some View {
    // First, because the other text promises that the changes are safe.
    if store.isBroken {
      banner("Dorure cannot save on this device. Check its free space.", id: "storage-banner")
    } else if store.isOffline {
      banner("Offline. Your changes stay on this device.", id: "offline-banner")
    }
  }

  private func banner(_ text: LocalizedStringKey, id: String) -> some View {
    HStack(spacing: Spacing.md) {
      IconView(.warningCircle, size: 16, relativeTo: .caption)
      Text(text).textStyle(.caption)
    }
    .foregroundStyle(Color.dorure.onInverse)
    .padding(.horizontal, Spacing.lg)
    .padding(.vertical, Spacing.md)
    .frame(maxWidth: .infinity)
    // A shape, because a plain colour would also fill the space behind the tab bar.
    .background(Color.dorure.inverse, in: .rect(cornerRadius: Radius.md))
    .padding(.horizontal, Spacing.lg)
    .padding(.vertical, Spacing.sm)
    .accessibilityElement(children: .combine)
    .accessibilityIdentifier(id)
  }
}
