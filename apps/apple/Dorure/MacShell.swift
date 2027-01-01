#if os(macOS)
  import DorureCore
  import DorureDesign
  import SwiftUI

  /// What the window shows. The keys, the menu and the palette change it too.
  @MainActor @Observable
  final class Navigation {
    var place = Place.today {
      didSet {
        guard place != oldValue else { return }
        task = nil
        tasks = []
      }
    }
    var task: Uuid?
    /// The list on screen, in order.
    var tasks: [Uuid] = []
    var showsPalette = false
    var columns = NavigationSplitViewVisibility.all
    /// When the person pressed G, which waits for the letter of a view.
    @ObservationIgnored private var pressedG: Date?

    func open(_ task: TodoTask) {
      place = task.projectId.map(Place.project) ?? .inbox
      self.task = task.id
    }

    /// Returns whether the key does something here.
    func press(_ key: String) -> Bool {
      let afterG = pressedG.map { Date.now.timeIntervalSince($0) < 1.5 } ?? false
      pressedG = nil
      switch key {
      case "i" where afterG: place = .inbox
      case "t" where afterG: place = .today
      case "u" where afterG: place = .upcoming
      case "g": pressedG = .now
      case "j": move(by: 1)
      case "k": move(by: -1)
      case "m": columns = columns == .all ? .doubleColumn : .all
      default: return false
      }
      return true
    }

    private func move(by step: Int) {
      guard !tasks.isEmpty else { return }
      guard let index = task.flatMap(tasks.firstIndex) else {
        task = step > 0 ? tasks.first : tasks.last
        return
      }
      task = tasks[min(max(index + step, 0), tasks.count - 1)]
    }
  }

  struct MacShell: View {
    @State private var navigation = Navigation()

    var body: some View {
      NavigationSplitView(columnVisibility: $navigation.columns) {
        Sidebar().navigationSplitViewColumnWidth(min: 200, ideal: 232)
      } content: {
        PlaceView(place: navigation.place)
          .safeAreaInset(edge: .bottom, spacing: 0) {
            // The sidebar has it, but not while it is hidden.
            if navigation.columns != .all { OfflineBanner() }
          }
          .navigationSplitViewColumnWidth(min: 280, ideal: 380)
      } detail: {
        if let task = navigation.task {
          TaskDetail(id: task)
        } else {
          EmptyState(.checkCircle, "Choose a task to read it here.")
            .background(Color.dorure.background)
        }
      }
      // The list has its own title.
      .toolbar(removing: .title)
      .sheet(isPresented: $navigation.showsPalette) { Palette() }
      .environment(navigation)
      .focusedSceneValue(navigation)
      .background(KeyReader(press: navigation.press))
    }
  }

  private struct Sidebar: View {
    @Environment(Account.self) private var account
    @Environment(Store.self) private var store
    @Environment(Navigation.self) private var navigation
    @State private var showsLicences = false

    var body: some View {
      StoreReader(id: 0, read: WorkspaceTree.all) { trees in
        List(selection: selection) {
          ForEach(Place.views, id: \.self) { place in
            HStack(spacing: Spacing.md) {
              SidebarIcon(icon: place.icon)
              Text(place.title).textStyle(.body)
            }
            .accessibilityElement(children: .combine)
            .tag(place)
            .accessibilityIdentifier("sidebar-\(place.name)")
          }
          ForEach(trees) { tree in
            Section(tree.workspace.name) {
              if tree.branches.isEmpty {
                Text("No projects")
                  .foregroundStyle(Color.dorure.textSecondary)
                  .selectionDisabled()
              }
              ForEach(tree.branches) { BranchLabel(branch: $0).tag(Place.project($0.id)) }
            }
          }
        }
        .scrollContentBackground(.hidden)
      }
      .safeAreaInset(edge: .top, spacing: 0) { searchButton }
      .safeAreaInset(edge: .bottom, spacing: 0) {
        VStack(spacing: 0) {
          OfflineBanner()
          accountMenu
        }
        .background(Color.dorure.background)
      }
      .signOutDialog(account)
      .sheet(isPresented: $showsLicences) { LicencesView() }
    }

    /// A click on the empty space clears the selection of a list, but there is always a place.
    private var selection: Binding<Place?> {
      Binding(get: { navigation.place }, set: { if let place = $0 { navigation.place = place } })
    }

    private var searchButton: some View {
      Button {
        navigation.showsPalette = true
      } label: {
        HStack(spacing: Spacing.sm) {
          IconView(.magnifyingGlass, size: 14)
          Text("Search")
          Spacer()
          Text("⌘K").accessibilityHidden(true)
        }
        .textStyle(.caption)
        .foregroundStyle(Color.dorure.textSecondary)
        .padding(.horizontal, Spacing.md)
        .frame(minHeight: 28)
        .background(Color.dorure.surface, in: .rect(cornerRadius: Radius.sm))
        .contentShape(.rect)
      }
      .buttonStyle(.plain)
      .padding(.horizontal, Spacing.lg)
      .padding(.vertical, Spacing.md)
      .background(Color.dorure.background)
      .accessibilityIdentifier("sidebar-search")
    }

    private var accountMenu: some View {
      Menu {
        Text(store.user.email)
        Button("Licences") { showsLicences = true }.accessibilityIdentifier("browse-licences")
        Button("Sign out…") { Task { await account.askToSignOut() } }
          .accessibilityIdentifier("browse-sign-out")
      } label: {
        HStack(spacing: Spacing.md) {
          IconView(.userCircle)
          Text(store.user.displayName).textStyle(.body)
          Spacer()
          IconView(.caretUpDown, size: 14)
        }
        .foregroundStyle(Color.dorure.text)
        .contentShape(.rect)
      }
      .menuStyle(.button)
      .buttonStyle(.plain)
      .padding(Spacing.lg)
      .accessibilityIdentifier("sidebar-account")
    }
  }

  /// By default, a sidebar makes an icon too faint.
  private struct SidebarIcon: View {
    let icon: PhosphorIcon
    @Environment(\.backgroundProminence) private var prominence

    var body: some View {
      IconView(icon)
        .foregroundStyle(prominence == .increased ? .primary : Color.dorure.text)
    }
  }

  struct GoCommands: Commands {
    /// `nil` while nobody is signed in.
    @FocusedValue(Navigation.self) private var navigation

    var body: some Commands {
      CommandMenu("Go") {
        Group {
          item(.inbox, "1")
          item(.today, "2")
          item(.upcoming, "3")
          Divider()
          Button("Search…") { navigation?.showsPalette = true }.keyboardShortcut("k")
        }
        .disabled(navigation == nil)
      }
    }

    private func item(_ place: Place, _ key: KeyEquivalent) -> some View {
      Button(place.title) { navigation?.place = place }.keyboardShortcut(key)
    }
  }

  /// Gives the plain letters of the window to `press`. `onKeyPress` needs a focused view, and there
  /// is none after a click on an empty list.
  private struct KeyReader: NSViewRepresentable {
    let press: (String) -> Bool

    func makeNSView(context _: Context) -> KeyView { KeyView() }
    func updateNSView(_ view: KeyView, context _: Context) { view.press = press }

    final class KeyView: NSView {
      var press: ((String) -> Bool)?
      private var monitor: Any?

      override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        guard window != nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
          self?.takes(event) == true ? nil : event
        }
      }

      private func takes(_ event: NSEvent) -> Bool {
        // A sheet is another window, and its keys are its own.
        guard let window, event.window === window, window.attachedSheet == nil,
          event.modifierFlags.isDisjoint(with: [.command, .control, .option]),
          (window.firstResponder as? NSText)?.isEditable != true,
          let key = event.charactersIgnoringModifiers?.lowercased()
        else { return false }
        return press?(key) ?? false
      }
    }
  }
#endif
