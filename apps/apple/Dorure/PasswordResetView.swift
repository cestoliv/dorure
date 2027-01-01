import DorureCore
import DorureDesign
import SwiftUI

/// Asks the server for the mail with a link. The link opens a page of the server.
struct PasswordResetView: View {
  /// What the person types here stays on the login screen.
  @Bindable var account: Account
  @State private var attempt = Attempt()
  @State private var isSent = false
  @FocusState private var focus: Field?

  private enum Field { case server, email }

  var body: some View {
    FormPage(title: "Reset your password") {
      LabeledField("Server") {
        TextField("Server", text: $account.server, prompt: Text(verbatim: "dorure.example.com"))
          .addressInput(.server)
          .focused($focus, equals: .server)
          .accessibilityIdentifier("forgot-server")
      }
      LabeledField("Email") {
        TextField("Email", text: $account.email, prompt: Text(verbatim: ""))
          .addressInput(.email)
          .submitLabel(.send)
          .focused($focus, equals: .email)
          .accessibilityIdentifier("forgot-email")
      }
      if isSent {
        Text(sent)
          .textStyle(.callout)
          .foregroundStyle(Color.dorure.textSecondary)
          .onAppear { AccessibilityNotification.Announcement(sent).post() }
          .accessibilityIdentifier("forgot-sent")
      } else {
        ErrorText(attempt.error).accessibilityIdentifier("forgot-error")
        MainButton("Send the link", isBusy: attempt.isBusy, action: send)
          .disabled(!isComplete)
          .accessibilityIdentifier("forgot-submit")
      }
    }
    .onSubmit {
      if focus == .server { focus = .email } else { send() }
    }
  }

  private var sent: String {
    """
    If this address has an account, it gets a mail with a link. Open the link to choose a new \
    password, then sign in here.
    """
  }

  private var isComplete: Bool { !account.server.isEmpty && !account.email.isEmpty }

  private func send() {
    guard isComplete, !isSent else { return }
    attempt.start {
      try await forgotPassword(serverUrl: account.server, email: account.email)
      isSent = true
    }
  }
}
