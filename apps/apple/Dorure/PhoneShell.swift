#if os(iOS)
  import DorureCore
  import DorureDesign
  import SwiftUI

  /// What a list can open.
  enum Route: Hashable {
    case place(Place)
    case task(Uuid)
  }

  struct PhoneShell: View {
    @State private var selected = Item.today

    private enum Item: String, CaseIterable {
      case inbox, today, upcoming, search, browse

      var icon: PhosphorIcon {
        switch self {
        case .inbox: .tray
        case .today: .calendarCheck
        case .upcoming: .calendarDots
        case .search: .magnifyingGlass
        case .browse: .squaresFour
        }
      }

      var selectedIcon: PhosphorIcon {
        switch self {
        case .inbox: .trayFill
        case .today: .calendarCheckFill
        case .upcoming: .calendarDotsFill
        case .search: .magnifyingGlassFill
        case .browse: .squaresFourFill
        }
      }
    }

    var body: some View {
      TabView(selection: $selected) {
        ForEach(Item.allCases, id: \.self) { item in
          Tab(value: item) {
            NavigationStack {
              screen(item).navigationDestination(for: Route.self) { route in
                switch route {
                case .place(let place): PlaceView(place: place)
                case .task(let id): TaskDetail(id: id).navigationBarTitleDisplayMode(.inline)
                }
              }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) { OfflineBanner() }
            .background(TabIdentifiers(names: Item.allCases.map { "tab-\($0.rawValue)" }))
          } label: {
            Label {
              Text(item.rawValue.capitalized)
            } icon: {
              (item == selected ? item.selectedIcon : item.icon).image
            }
          }
          .accessibilityIdentifier("tab-\(item.rawValue)")
        }
      }
    }

    @ViewBuilder private func screen(_ item: Item) -> some View {
      switch item {
      case .inbox: PlaceView(place: .inbox)
      case .today: PlaceView(place: .today)
      case .upcoming: PlaceView(place: .upcoming)
      case .search: SearchView()
      case .browse: BrowseView()
      }
    }
  }

  /// SwiftUI gives the identifiers of the tabs to UIKit too late on iOS 26, when the tab bar has made
  /// its buttons already. So this does it before.
  private struct TabIdentifiers: UIViewRepresentable {
    let names: [String]

    func makeUIView(context _: Context) -> UIView { Probe(names: names) }
    func updateUIView(_: UIView, context _: Context) {}

    private final class Probe: UIView {
      private let names: [String]

      init(names: [String]) {
        self.names = names
        super.init(frame: .zero)
      }

      @available(*, unavailable)
      required init?(coder _: NSCoder) { fatalError("not in a storyboard") }

      override func didMoveToWindow() {
        super.didMoveToWindow()
        let parents = sequence(first: self as UIResponder, next: \.next)
        let bar = parents.lazy.compactMap { $0 as? UITabBarController }.first?.tabBar
        for (item, name) in zip(bar?.items ?? [], names) { item.accessibilityIdentifier = name }
      }
    }
  }
#endif
