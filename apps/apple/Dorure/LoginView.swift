import DorureDesign
import SwiftUI

/// One request at a time, and the error of the last one.
@MainActor @Observable
final class Attempt {
  private(set) var isBusy = false
  private(set) var error: String?

  func start(_ work: @escaping @MainActor () async throws -> Void) {
    // Before any wait, so a double tap or a Return sends nothing more.
    guard !isBusy else { return }
    isBusy = true
    error = nil
    Task {
      do {
        try await work()
      } catch {
        self.error = message(for: error)
      }
      isBusy = false
    }
  }
}

struct LoginView: View {
  @Bindable var account: Account
  @State private var password = ""
  @State private var attempt = Attempt()
  @State private var showsInvitation = false
  @State private var asksToDelete = false
  @FocusState private var focus: Field?

  private enum Field { case server, email, password }

  var body: some View {
    NavigationStack {
      FormPage(title: "Sign in to Dorure") {
        LabeledField("Server") {
          TextField("Server", text: $account.server, prompt: Text(verbatim: "dorure.example.com"))
            .addressInput(.server)
            .focused($focus, equals: .server)
            .accessibilityIdentifier("login-server")
        }
        LabeledField("Email") {
          TextField("Email", text: $account.email, prompt: Text(verbatim: ""))
            .addressInput(.email)
            .focused($focus, equals: .email)
            .accessibilityIdentifier("login-email")
        }
        LabeledField("Password") {
          SecureField("Password", text: $password, prompt: Text(verbatim: ""))
            .textContentType(.password)
            .submitLabel(.go)
            .focused($focus, equals: .password)
            .accessibilityIdentifier("login-password")
        }
        ErrorText(attempt.error ?? account.notice).accessibilityIdentifier("login-error")
        if account.brokenUser != nil { deleteButton }
        MainButton("Sign in", isBusy: attempt.isBusy, action: signIn)
          .disabled(!isComplete)
          .accessibilityIdentifier("login-submit")
        Group {
          NavigationLink("Forgot your password?") { PasswordResetView(account: account) }
            .accessibilityIdentifier("login-forgot")
          Button("I have an invitation") {
            // The sign-in after a sign-up can leave a newer message in the account.
            attempt = Attempt()
            showsInvitation = true
          }
          .accessibilityIdentifier("login-invitation")
        }
        .buttonStyle(.borderless)
        .foregroundStyle(Color.dorure.accent)
        .disabled(attempt.isBusy)
        .frame(maxWidth: .infinity)
      }
      .onSubmit {
        switch focus {
        case .server: focus = .email
        case .email: focus = .password
        default: signIn()
        }
      }
      .navigationDestination(isPresented: $showsInvitation) { InvitationView() }
    }
  }

  private var deleteButton: some View {
    Button("Delete the data on this device…", role: .destructive) { asksToDelete = true }
      .buttonStyle(.borderless)
      .foregroundStyle(Color.dorure.error)
      .disabled(attempt.isBusy)
      .accessibilityIdentifier("login-delete-data")
      .confirmationDialog(
        "Delete the data on this device?", isPresented: $asksToDelete, titleVisibility: .visible
      ) {
        Button("Delete", role: .destructive) {
          attempt.start { await account.deleteBrokenStore() }
        }
        .accessibilityIdentifier("delete-data-confirm")
      } message: {
        Text(
          """
          Changes that are not on the server yet will be lost. When the device is full, free some \
          space first.
          """)
      }
  }

  private var isComplete: Bool {
    ![account.server, account.email, password].contains("")
  }

  private func signIn() {
    guard isComplete else { return }
    attempt.start { try await account.signIn(password: password) }
  }
}

/// A large title over fields, in one column.
struct FormPage<Content: View>: View {
  let title: LocalizedStringKey
  @ViewBuilder let content: Content

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: Spacing.xl) {
        Text(title)
          .textStyle(.largeTitle)
          .accessibilityAddTraits(.isHeader)
          .padding(.bottom, Spacing.md)
        content
      }
      .foregroundStyle(Color.dorure.text)
      .frame(maxWidth: 400)
      .padding(Spacing.screen)
      .padding(.top, Spacing.xxl)
      .frame(maxWidth: .infinity)
    }
    .scrollDismissesKeyboard(.interactively)
    .background(Color.dorure.background)
  }
}

/// The label stays visible above the field, also when the field has text.
struct LabeledField<Input: View>: View {
  private let label: LocalizedStringKey
  private let input: Input

  init(_ label: LocalizedStringKey, @ViewBuilder input: () -> Input) {
    self.label = label
    self.input = input()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.xs) {
      Text(label)
        .textStyle(.subhead)
        .foregroundStyle(Color.dorure.textSecondary)
        .accessibilityHidden(true)
      input
        // macOS would read the example, or nothing.
        .accessibilityLabel(label)
        .textFieldStyle(.plain)
        .textStyle(.body)
        .padding(.horizontal, Spacing.lg)
        .padding(.vertical, Spacing.md)
        .frame(minHeight: 44)
        .background(Color.dorure.surface, in: .rect(cornerRadius: Radius.md))
    }
  }
}

struct ErrorText: View {
  private let text: String?

  init(_ text: String?) { self.text = text }

  var body: some View {
    if let text {
      Text(text)
        .textStyle(.callout)
        .foregroundStyle(Color.dorure.error)
        .onChange(of: text, initial: true) {
          AccessibilityNotification.Announcement(text).post()
        }
    }
  }
}

struct MainButton: View {
  private let label: LocalizedStringKey
  private let isBusy: Bool
  private let action: () -> Void
  @Environment(\.isEnabled) private var isEnabled

  init(_ label: LocalizedStringKey, isBusy: Bool, action: @escaping () -> Void) {
    self.label = label
    self.isBusy = isBusy
    self.action = action
  }

  var body: some View {
    Button(action: action) {
      Text(label)
        .textStyle(.bodyStrong)
        // The button keeps its size while it waits.
        .opacity(isBusy ? 0 : 1)
        .overlay {
          if isBusy { ProgressView().controlSize(.small).tint(Color.dorure.onAccent) }
        }
        .foregroundStyle(isEnabled ? Color.dorure.onAccent : Color.dorure.textSecondary)
        .frame(maxWidth: .infinity, minHeight: 24)
    }
    .buttonStyle(.borderedProminent)
    .controlSize(.large)
  }
}

enum AddressKind { case server, email }

extension View {
  /// For text that is not prose: no capitals and no corrections.
  func addressInput(_ kind: AddressKind) -> some View {
    autocorrectionDisabled()
      .textContentType(kind == .server ? .URL : .username)
      .submitLabel(.next)
      #if os(iOS)
        .textInputAutocapitalization(.never)
        .keyboardType(kind == .server ? .URL : .emailAddress)
      #endif
  }
}
