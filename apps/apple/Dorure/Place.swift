import DorureCore
import DorureDesign
import SwiftUI

/// Where a list of tasks comes from.
enum Place: Hashable, Sendable {
  case inbox, today, upcoming
  case project(Uuid)

  /// The places that everyone has.
  static let views: [Place] = [.inbox, .today, .upcoming]

  /// For identifiers, such as `empty-inbox`.
  var name: String {
    switch self {
    case .inbox: "inbox"
    case .today: "today"
    case .upcoming: "upcoming"
    case .project: "project"
    }
  }

  /// A project has a name of its own, which `contents` reads.
  var title: String { name.capitalized }

  var icon: PhosphorIcon {
    switch self {
    case .inbox: .tray
    case .today: .calendarCheck
    case .upcoming: .calendarDots
    case .project: .folderSimple
    }
  }

  var emptyText: String {
    switch self {
    case .inbox: "Your Inbox is empty."
    case .today: "Nothing is due today."
    case .upcoming: "Nothing is due after today."
    case .project: "This project has no open tasks."
    }
  }

  struct Contents: Sendable {
    let title: String
    let tasks: [TaskView]
    /// Without it, an empty list only means that the first pull is not done.
    let isSynced: Bool
  }

  func contents(_ client: Client) throws -> Contents {
    var query = TaskQuery(
      workspaceId: nil, projectId: nil, inbox: false, parentTaskId: nil,
      statuses: [.draft, .todo, .inProgress, .error], assigneeId: nil, delegateId: nil,
      dueFrom: nil, dueBy: nil)
    var title = title
    switch self {
    case .inbox: query.inbox = true
    case .today: query.dueBy = day()
    case .upcoming: query.dueFrom = day(inDays: 1)
    case .project(let id):
      query.projectId = id
      title = try client.project(id: id).name
    }
    // Before the tasks, so that a pull in between cannot make the list look empty.
    let isSynced = try !client.workspaces().isEmpty
    return Contents(title: title, tasks: try client.tasks(query: query), isSynced: isSynced)
  }
}

/// A project in its tree.
struct Branch: Identifiable, Hashable, Sendable {
  let project: Project
  let depth: Int
  var id: Uuid { project.id }
}

struct WorkspaceTree: Identifiable, Sendable {
  let workspace: Workspace
  let branches: [Branch]
  var id: Uuid { workspace.id }

  /// The projects of every workspace. An archived one hides its children too.
  static func all(_ client: Client) throws -> [WorkspaceTree] {
    try client.workspaces().map { workspace in
      let projects = try client.projects(workspaceId: workspace.id).filter { $0.archivedAt == nil }
      let children = Dictionary(grouping: projects, by: \.parentId)
      func below(_ parent: Uuid?, depth: Int) -> [Branch] {
        (children[parent] ?? []).flatMap {
          [Branch(project: $0, depth: depth)] + below($0.id, depth: depth + 1)
        }
      }
      return WorkspaceTree(workspace: workspace, branches: below(nil, depth: 0))
    }
  }
}

/// The icon and the name of a project, under its parent.
struct BranchLabel: View {
  let branch: Branch
  @Environment(\.backgroundProminence) private var prominence

  var body: some View {
    HStack(spacing: Spacing.md) {
      icon
      Text(branch.project.name).textStyle(.body)
    }
    // A deep tree must leave space for the name.
    .padding(.leading, CGFloat(min(branch.depth, 6)) * Spacing.xl)
  }

  private var color: Color {
    // The selected row of a Mac has a strong colour of its own.
    if prominence == .increased { return .primary }
    return branch.project.color.flatMap(SwatchColor.init)?.color ?? Color.dorure.textSecondary
  }

  @ViewBuilder private var icon: some View {
    let name = branch.project.icon ?? ""
    if let icon = PhosphorIcon(rawValue: name) {
      IconView(icon).foregroundStyle(color)
    } else if let first = name.unicodeScalars.first, !first.isASCII {
      // An emoji, also one that this version does not have in its picker.
      Text(name).textStyle(.body).accessibilityHidden(true)
    } else {
      IconView(.hash).foregroundStyle(color)
    }
  }
}

/// The days of the core are text, in the calendar that everyone shares and the time zone of the
/// user.
private var dayStyle: Date.ISO8601FormatStyle {
  Date.ISO8601FormatStyle(timeZone: .autoupdatingCurrent).year().month().day()
}

func day(inDays days: Int = 0) -> CivilDate {
  let date = Calendar.autoupdatingCurrent.date(byAdding: .day, value: days, to: .now) ?? .now
  return date.formatted(dayStyle)
}

/// A due date in words, such as "Yesterday".
struct DueDate: View {
  let date: CivilDate
  @Environment(Store.self) private var store
  @Environment(\.backgroundProminence) private var prominence

  var body: some View {
    Text(words)
      .textStyle(.caption)
      .foregroundStyle(color)
      .accessibilityLabel("Due \(words)")
  }

  private var color: Color {
    if prominence == .increased { return .primary }
    // The text of a day sorts like the day.
    if date < store.today { return Color.dorure.error }
    return date == store.today ? Color.dorure.ok : Color.dorure.textSecondary
  }

  private var words: String {
    guard let day = try? Date(date, strategy: dayStyle) else { return date }
    let formatter = DateFormatter()
    formatter.dateStyle = .medium
    formatter.doesRelativeDateFormatting = true
    return formatter.string(from: day)
  }
}
