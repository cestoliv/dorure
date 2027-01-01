#if os(iOS)
  import DorureCore
  import DorureDesign
  import SwiftUI

  struct SearchView: View {
    @State private var text = ""

    var body: some View {
      StoreReader(
        id: text, read: { [text] in try $0.search(text: text, limit: 50) },
        // The list would blink with each letter.
        keeps: { !$0.isEmpty },
        content: { hits in
          if !hits.isEmpty {
            List(hits, id: \.self) { hit in
              NavigationLink(value: Route.task(hit.task.task.id)) {
                TaskRow(task: hit.task.task, comment: hit.comment?.bodyMd)
              }
              .listRowBackground(Color.dorure.background)
            }
            .listStyle(.plain)
          } else if text.isEmpty {
            EmptyState(.magnifyingGlass, "Search in tasks and comments.")
          } else {
            EmptyState(.magnifyingGlass, "No task or comment matches.")
          }
        }
      )
      .navigationTitle("Search")
      .searchable(text: $text, placement: .navigationBarDrawer(displayMode: .always))
    }
  }
#endif
