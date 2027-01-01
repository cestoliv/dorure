import DorureCore
import DorureDesign
import SwiftUI

/// Makes an account or joins a workspace with the link of an invitation.
struct InvitationView: View {
  @Environment(Account.self) private var account
  @Environment(\.dismiss) private var dismiss
  @State private var link = ""
  @State private var invitation: InvitationLink?
  @State private var name = ""
  @State private var newPassword = ""
  @State private var email = ""
  @State private var password = ""
  @State private var attempt = Attempt()
  /// Whether the last attempt was to join. Its error belongs in that form.
  @State private var joins = false
  @FocusState private var focus: Field?

  private enum Field { case link, name, newPassword, email, password }

  var body: some View {
    FormPage(title: "Use an invitation") {
      if let invitation {
        Text("For the server \(host(invitation))")
          .textStyle(.body)
          .foregroundStyle(Color.dorure.textSecondary)
        signUpForm
        Divider().padding(.vertical, Spacing.md)
        joinForm
      } else {
        linkForm
      }
    }
    .onSubmit {
      switch focus {
      case .link: readLink()
      case .name: focus = .newPassword
      case .newPassword: signUp()
      case .email: focus = .password
      case .password: join()
      case nil: break
      }
    }
    .navigationBarBackButtonHidden(attempt.isBusy)
  }

  @ViewBuilder private var linkForm: some View {
    LabeledField("Link of the invitation") {
      TextField(
        "Link of the invitation", text: $link,
        prompt: Text(verbatim: "https://dorure.example.com/invitation#…")
      )
      .addressInput(.server)
      .submitLabel(.continue)
      .focused($focus, equals: .link)
      .accessibilityIdentifier("invitation-link")
    }
    errorText
    MainButton("Continue", isBusy: attempt.isBusy, action: readLink)
      .disabled(link.isEmpty)
      .accessibilityIdentifier("invitation-continue")
  }

  @ViewBuilder private var signUpForm: some View {
    FormTitle("Create an account")
    LabeledField("Name") {
      TextField("Name", text: $name, prompt: Text(verbatim: ""))
        .textContentType(.name)
        .submitLabel(.next)
        .focused($focus, equals: .name)
        .accessibilityIdentifier("invitation-name")
    }
    LabeledField("Password, 12 characters or more") {
      SecureField(
        "Password, 12 characters or more", text: $newPassword, prompt: Text(verbatim: "")
      )
      .textContentType(.newPassword)
      .submitLabel(.go)
      .focused($focus, equals: .newPassword)
      .accessibilityIdentifier("invitation-new-password")
    }
    if !joins { errorText }
    MainButton("Create an account", isBusy: attempt.isBusy, action: signUp)
      .disabled(name.isEmpty || newPassword.isEmpty)
      .accessibilityIdentifier("invitation-sign-up")
  }

  @ViewBuilder private var joinForm: some View {
    FormTitle("I have an account")
    LabeledField("Email") {
      TextField("Email", text: $email, prompt: Text(verbatim: ""))
        .addressInput(.email)
        .focused($focus, equals: .email)
        .accessibilityIdentifier("invitation-email")
    }
    LabeledField("Password") {
      SecureField("Password", text: $password, prompt: Text(verbatim: ""))
        .textContentType(.password)
        .submitLabel(.go)
        .focused($focus, equals: .password)
        .accessibilityIdentifier("invitation-password")
    }
    if joins { errorText }
    // The second choice, so it is not filled.
    Button(action: join) {
      Text("Sign in and join").textStyle(.bodyStrong).frame(maxWidth: .infinity, minHeight: 24)
    }
    .buttonStyle(.bordered)
    .controlSize(.large)
    .disabled(email.isEmpty || password.isEmpty || attempt.isBusy)
    .accessibilityIdentifier("invitation-join")
  }

  private var errorText: some View {
    ErrorText(attempt.error).accessibilityIdentifier("invitation-error")
  }

  /// With the port and the path, because a host can have more than one server. `http` shows, because
  /// the password then travels without encryption.
  private func host(_ invitation: InvitationLink) -> String {
    invitation.serverUrl.replacing(/^https:\/\//, with: "")
  }

  private func readLink() {
    attempt.start { invitation = try parseInvitation(link: link) }
  }

  private func signUp() {
    guard let invitation, !name.isEmpty, !newPassword.isEmpty else { return }
    joins = false
    attempt.start {
      try await account.signUp(invitation, name: name, password: newPassword)
      // The login screen says what is missing, when the app is not signed in now.
      dismiss()
    }
  }

  private func join() {
    guard let invitation, !email.isEmpty, !password.isEmpty else { return }
    joins = true
    attempt.start { try await account.join(invitation, email: email, password: password) }
  }
}

private struct FormTitle: View {
  private let text: LocalizedStringKey

  init(_ text: LocalizedStringKey) { self.text = text }

  var body: some View {
    Text(text).textStyle(.title).accessibilityAddTraits(.isHeader)
  }
}
