import DorureCore
import DorureDesign
import SwiftUI

#if os(iOS)
  /// The projects of every workspace, then the account.
  struct BrowseView: View {
    @Environment(Account.self) private var account
    @Environment(Store.self) private var store
    @State private var showsLicences = false
    @State private var found: Found<[WorkspaceTree]>?

    var body: some View {
      List {
        Group {
          projects
          // Outside what the read gives, because a person with a broken store must be able to leave.
          Section("Account") {
            VStack(alignment: .leading) {
              Text(store.user.displayName)
                .textStyle(.bodyStrong)
                .foregroundStyle(Color.dorure.text)
              Text(store.user.email)
                .textStyle(.caption)
                .foregroundStyle(Color.dorure.textSecondary)
            }
            .accessibilityElement(children: .combine)
            Button("Licences") { showsLicences = true }
              .accessibilityIdentifier("browse-licences")
            Button("Sign out", role: .destructive) { Task { await account.askToSignOut() } }
              .foregroundStyle(Color.dorure.error)
              .accessibilityIdentifier("browse-sign-out")
              .signOutDialog(account)
          }
        }
        .listRowBackground(Color.dorure.background)
      }
      .listStyle(.plain)
      .scrollContentBackground(.hidden)
      .background(Color.dorure.background)
      .reading(0, into: $found, read: WorkspaceTree.all)
      .navigationTitle("Browse")
      .sheet(isPresented: $showsLicences) { LicencesView() }
    }

    @ViewBuilder private var projects: some View {
      switch found?.result {
      case .success(let trees) where !trees.isEmpty:
        ForEach(trees) { tree in
          Section(tree.workspace.name) {
            if tree.branches.isEmpty {
              Text("No projects").textStyle(.body).foregroundStyle(Color.dorure.textSecondary)
            }
            ForEach(tree.branches) { branch in
              NavigationLink(value: Route.place(.project(branch.id))) {
                BranchLabel(branch: branch).foregroundStyle(Color.dorure.text)
              }
            }
          }
        }

      case .failure(let error):
        Text(message(for: error)).textStyle(.body).foregroundStyle(Color.dorure.textSecondary)
      default:
        ProgressView().frame(maxWidth: .infinity).accessibilityLabel("Loading")
      }
    }
  }
#endif

extension View {
  func signOutDialog(_ account: Account) -> some View {
    confirmationDialog(
      "Sign out of Dorure?",
      isPresented: Binding(
        get: { account.signOutQuestion != nil },
        set: { if !$0 { account.signOutQuestion = nil } }),
      titleVisibility: .visible,
      presenting: account.signOutQuestion
    ) { _ in
      Button("Sign out", role: .destructive) { Task { await account.signOut() } }
        .accessibilityIdentifier("sign-out-confirm")
    } message: {
      Text($0)
    }
  }
}
