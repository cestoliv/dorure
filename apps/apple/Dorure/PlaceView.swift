import DorureCore
import DorureDesign
import SwiftUI

/// The open tasks of a place.
struct PlaceView: View {
  let place: Place
  #if os(macOS)
    @Environment(Navigation.self) private var navigation
  #endif

  var body: some View {
    StoreReader(id: place, read: place.contents) { contents in
      #if os(macOS)
        VStack(spacing: 0) {
          Text(contents.title)
            .textStyle(.title)
            .foregroundStyle(Color.dorure.text)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Spacing.xl)
            .padding(.vertical, Spacing.md)
            .accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("place-title")
          Divider()
          list(contents)
        }
        .onChange(of: contents.tasks.map(\.task.id), initial: true) { navigation.tasks = $1 }
      #else
        list(contents).navigationTitle(contents.title)
      #endif
    }
  }

  @ViewBuilder private func list(_ contents: Place.Contents) -> some View {
    if !contents.tasks.isEmpty {
      TaskList(tasks: contents.tasks)
    } else if contents.isSynced {
      EmptyState(place.icon, place.emptyText, id: "empty-\(place.name)")
    } else {
      LoadingView()
    }
  }
}

private struct TaskList: View {
  let tasks: [TaskView]

  #if os(macOS)
    @Environment(Navigation.self) private var navigation

    var body: some View {
      @Bindable var navigation = navigation
      ScrollViewReader { proxy in
        List(tasks, id: \.task.id, selection: $navigation.task) { TaskRow(task: $0.task) }
          .scrollContentBackground(.hidden)
          // The keys J and K can leave the visible part.
          .onChange(of: navigation.task) { proxy.scrollTo(navigation.task) }
      }
    }
  #else
    var body: some View {
      List(tasks, id: \.task.id) { view in
        NavigationLink(value: Route.task(view.task.id)) { TaskRow(task: view.task) }
          .listRowBackground(Color.dorure.background)
      }
      .listStyle(.plain)
    }
  #endif
}

struct TaskRow: View {
  let task: TodoTask
  /// The comment that matches a search.
  var comment: String?

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.xxs) {
      Text(task.title).textStyle(.body)
      if let comment {
        Text(comment)
          .textStyle(.caption)
          .foregroundStyle(Color.dorure.textSecondary)
          .lineLimit(2)
      }
      if let date = task.dueDate { DueDate(date: date) }
    }
    .accessibilityElement(children: .combine)
  }
}

/// The title and the description of a task.
struct TaskDetail: View {
  let id: Uuid

  var body: some View {
    StoreReader(
      id: id, read: { [id] in try $0.task(id: id).task },
      content: { task in
        ScrollView {
          VStack(alignment: .leading, spacing: Spacing.lg) {
            Text(task.title)
              .textStyle(.title)
              .accessibilityAddTraits(.isHeader)
            if !task.descriptionMd.isEmpty {
              Text(task.descriptionMd).textStyle(.callout)
            }
          }
          .foregroundStyle(Color.dorure.text)
          .textSelection(.enabled)
          .frame(maxWidth: .infinity, alignment: .leading)
          .padding(Spacing.screen)
        }
      })
  }
}
