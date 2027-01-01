#if os(macOS)
  import DorureCore
  import DorureDesign
  import SwiftUI

  /// Jumps to a view, a project or a task.
  struct Palette: View {
    @Environment(Navigation.self) private var navigation
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    @State private var text = ""
    @State private var choice = 0
    /// What is on screen. It can still be for the text before the last letter.
    @State private var shown = Found(text: "", entries: [])
    @FocusState private var isFocused: Bool

    fileprivate enum Entry: Hashable, Sendable {
      case view(Place)
      case project(Branch, workspace: String)
      case task(TodoTask)
    }

    private struct Found: Equatable, Sendable {
      let text: String
      let entries: [Entry]
    }

    /// For the keys, which must not open what an older text found.
    private var entries: [Entry] { shown.text == text ? shown.entries : [] }

    /// In the dark, the window behind has almost the usual colour.
    private var background: Color {
      scheme == .dark ? Color.dorure.chip : Color.dorure.background
    }

    var body: some View {
      VStack(spacing: 0) {
        TextField("Go to a view, a project or a task", text: $text)
          .textFieldStyle(.plain)
          .textStyle(.body)
          .padding(Spacing.xl)
          .focused($isFocused)
          .onKeyPress(.downArrow) { move(by: 1) }
          .onKeyPress(.upArrow) { move(by: -1) }
          .onSubmit { if entries.indices.contains(choice) { open(entries[choice]) } }
          .accessibilityIdentifier("palette-field")
        Divider()
        StoreReader(
          id: text, read: { [text] in Found(text: text, entries: try Self.entries($0, text)) },
          // The list would blink with each letter.
          keeps: { !$0.entries.isEmpty }, background: background, content: results)
      }
      .frame(width: 520, height: 380)
      .background(background)
      .onExitCommand { dismiss() }
      .onAppear { isFocused = true }
      .onChange(of: text) { choice = 0 }
    }

    @ViewBuilder private func results(_ found: Found) -> some View {
      ZStack {
        if found.entries.isEmpty {
          EmptyState(.magnifyingGlass, "Nothing matches.")
        } else {
          ScrollViewReader { proxy in
            // By entry, so that a click never lands on another one that took its place.
            List(Array(found.entries.enumerated()), id: \.element) { index, entry in
              Button {
                open(entry)
              } label: {
                EntryLabel(entry: entry)
                  .frame(maxWidth: .infinity, alignment: .leading)
                  .contentShape(.rect)
              }
              .buttonStyle(.plain)
              .listRowSeparator(.hidden)
              .listRowBackground(
                RoundedRectangle(cornerRadius: Radius.sm)
                  .fill(index == choice ? Color.dorure.accentSoft : .clear)
              )
              .accessibilityAddTraits(index == choice ? .isSelected : [])
            }
            .scrollContentBackground(.hidden)
            .onChange(of: choice) {
              if entries.indices.contains(choice) { proxy.scrollTo(entries[choice]) }
            }
            // The choice is the first one again, but the list stays where it was.
            .onChange(of: found.text) { proxy.scrollTo(found.entries.first) }
          }
        }
      }
      .onChange(of: found, initial: true) { shown = found }
      // After a failed read, Return must not open what is gone from the screen.
      .onDisappear { shown = Found(text: "", entries: []) }
    }

    private func move(by step: Int) -> KeyPress.Result {
      choice = min(max(choice + step, 0), max(entries.count - 1, 0))
      return .handled
    }

    private func open(_ entry: Entry) {
      switch entry {
      case .view(let place): navigation.place = place
      case .project(let branch, _): navigation.place = .project(branch.id)
      case .task(let task): navigation.open(task)
      }
      dismiss()
    }

    nonisolated private static func entries(_ client: Client, _ text: String) throws -> [Entry] {
      func matches(_ name: String) -> Bool { text.isEmpty || name.localizedStandardContains(text) }
      let views = Place.views.filter { matches($0.title) }.map(Entry.view)
      let projects = try WorkspaceTree.all(client).flatMap { tree in
        tree.branches.filter { matches($0.project.name) }
          .map { Entry.project($0, workspace: tree.workspace.name) }
      }
      // A task comes once more for each comment that matches.
      var seen = Set<Uuid>()
      let tasks = try client.search(text: text, limit: 30).map(\.task.task)
        .filter { seen.insert($0.id).inserted }.map(Entry.task)
      return views + projects + tasks
    }
  }

  private struct EntryLabel: View {
    let entry: Palette.Entry

    var body: some View {
      HStack(spacing: Spacing.md) {
        switch entry {
        case .view(let place):
          IconView(place.icon).foregroundStyle(Color.dorure.textSecondary)
          Text(place.title).textStyle(.body)
        case .project(let branch, let workspace):
          BranchLabel(branch: Branch(project: branch.project, depth: 0))
          Text(workspace).textStyle(.caption).foregroundStyle(Color.dorure.textSecondary)
        case .task(let task):
          IconView(.checkCircle).foregroundStyle(Color.dorure.textSecondary)
          Text(task.title).textStyle(.body)
        }
      }
      .foregroundStyle(Color.dorure.text)
      .lineLimit(1)
      .accessibilityElement(children: .combine)
    }
  }
#endif
