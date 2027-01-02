import XCTest

private let server =
  ProcessInfo.processInfo.environment["DORURE_E2E_SERVER"] ?? "http://127.0.0.1:3000"

private let password = "correct horse battery"

/// Against the server of `crates/server/examples/e2e.rs`. Olive has no tasks there.
@MainActor
final class ShellTests: XCTestCase {
  private let app = XCUIApplication()

  override func setUp() async throws {
    continueAfterFailure = false
    app.launchEnvironment["DORURE_PROFILE"] = "test"
    launchWithoutAccount()
  }

  #if os(macOS)
    override func tearDown() async throws {
      // The session and the store would stay on the Mac of the developer.
      app.terminate()
      launchWithoutAccount()
      waitFor("login-submit")
      app.terminate()
    }
  #endif

  func testSignsInAndMovesBetweenTabs() {
    signIn()
    waitForToday()
    for place in ["inbox", "upcoming", "today"] {
      go(to: place)
      waitFor("empty-\(place)")
    }
    #if os(iOS)
      go(to: "search")
      XCTAssert(app.searchFields.firstMatch.waitForExistence(timeout: 10))
      go(to: "browse")
      waitFor("browse-licences")
      findTabs()
    #endif
  }

  func testAWrongPasswordShowsTheError() {
    signIn(password: "wrong horse battery")
    waitFor("login-error")
    XCTAssertEqual(element("login-email").value as? String, "olive@example.com")
    XCTAssertEqual(element("login-server").value as? String, server)
  }

  func testAnInvitationMakesAnAccount() async throws {
    let link = try await invitation()
    press("login-invitation")
    type(link, into: "invitation-link")
    press("invitation-continue")
    // Without encryption, the scheme shows.
    XCTAssert(app.staticTexts["For the server \(server)"].waitForExistence(timeout: 10))
    type("Ada", into: "invitation-name")
    type(password, into: "invitation-new-password")
    press("invitation-sign-up")
    waitForToday()
  }

  func testStaysSignedInAfterARelaunch() {
    signIn()
    waitForToday()
    app.terminate()
    app.launch()
    waitFor("empty-today")
    #if os(iOS)
      // SwiftUI alone loses the identifiers here.
      findTabs()
      go(to: "inbox")
      waitFor("empty-inbox")
      findTabs()
    #endif
  }

  func testSignsOut() {
    signIn()
    waitForToday()
    signOut()
    waitFor("login-submit")
    // It would say that the data is still there.
    XCTAssertFalse(element("login-error").exists)
    app.terminate()
    app.launch()
    waitFor("login-submit")
  }

  func testKeepsTheDataWhenTheSessionEnds() async throws {
    let account = try await accountWithTasks(1)
    signIn(email: account.email)
    waitForToday()
    go(to: "inbox")
    XCTAssert(app.cells.staticTexts["Errand 1"].waitForExistence(timeout: 30))

    try await account.endOtherSessions()
    // The server tells the app about it, and the app finds that its session is gone.
    try await account.addTask("Errand 2")
    waitFor("login-error")
    XCTAssert(app.staticTexts["Your session ended. Sign in again."].exists)
    XCTAssertEqual(element("login-email").value as? String, account.email)

    // Without a sync, the task can only come from the store of the first session.
    addTeardownBlock { try await post("/e2e/up") }
    try await post("/e2e/down")
    type(password, into: "login-password")
    press("login-submit")
    waitForToday()
    go(to: "inbox")
    XCTAssert(app.cells.staticTexts["Errand 1"].waitForExistence(timeout: 10))
    XCTAssertFalse(app.cells.staticTexts["Errand 2"].exists)
    try await post("/e2e/up")
    XCTAssert(app.cells.staticTexts["Errand 2"].waitForExistence(timeout: 60))
  }

  func testDeletesAStoreThatCannotOpen() {
    signIn()
    waitForToday()
    app.terminate()
    app.launchEnvironment["DORURE_BREAK_STORE"] = "1"
    app.launch()
    waitFor("login-error")
    press("login-delete-data")
    press("delete-data-confirm")
    XCTAssert(element("login-delete-data").waitForNonExistence(timeout: 10))
    XCTAssertFalse(element("login-error").exists)
    type(password, into: "login-password")
    press("login-submit")
    waitForToday()
  }

  func testAsksForAMailToResetThePassword() {
    type(server, into: "login-server")
    press("login-forgot")
    waitFor("forgot-server")
    XCTAssertEqual(element("forgot-server").value as? String, server)
    type("olive@example.com", into: "forgot-email")
    press("forgot-submit")
    waitFor("forgot-sent")
    XCTAssertFalse(element("forgot-submit").exists)
    #if os(iOS)
      app.navigationBars.buttons.firstMatch.tap()
    #else
      app.toolbars.buttons.firstMatch.click()
    #endif
    waitFor("login-submit")
    XCTAssertEqual(element("login-server").value as? String, server)
    XCTAssertEqual(element("login-email").value as? String, "olive@example.com")
  }

  #if os(iOS)
    func testShowsWhenItIsOffline() async throws {
      signIn()
      waitForToday()
      addTeardownBlock { try await post("/e2e/up") }
      try await post("/e2e/down")
      // A return to the app syncs at once.
      XCUIDevice.shared.press(.home)
      // Not `.runningBackground`, because the system can suspend the app first.
      let hasLeft = expectation(
        for: NSPredicate { app, _ in (app as? XCUIApplication)?.state != .runningForeground },
        evaluatedWith: app)
      await fulfillment(of: [hasLeft], timeout: 10)
      app.activate()
      waitFor("offline-banner")
      try await post("/e2e/up")
      XCTAssert(element("offline-banner").waitForNonExistence(timeout: 60))
    }

    private func findTabs() {
      for tab in ["inbox", "today", "upcoming", "search", "browse"] { waitFor("tab-\(tab)") }
    }
  #endif

  #if os(macOS)
    func testGoesToAPlaceWithThePalette() {
      signIn()
      waitForToday()
      app.typeKey("k", modifierFlags: .command)
      type("upc", into: "palette-field")
      XCTAssert(app.buttons["Upcoming"].waitForExistence(timeout: 10))
      app.typeKey(.return, modifierFlags: [])
      waitFor("empty-upcoming")
      XCTAssertFalse(element("palette-field").exists)
    }

    func testTheKeysKeepTheChoiceInSight() async throws {
      signIn(email: try await accountWithTasks(30).email)
      waitForToday()
      go(to: "inbox")
      XCTAssert(app.cells.staticTexts["Errand 1"].waitForExistence(timeout: 30))
      for _ in 0..<25 { app.typeKey("j", modifierFlags: []) }
      XCTAssert(app.cells.staticTexts["Errand 25"].isHittable)

      // The first letters find every task, and the next one starts at the top again.
      app.typeKey("k", modifierFlags: .command)
      type("erra", into: "palette-field")
      let first = app.buttons["Errand 1"]
      XCTAssert(first.waitForExistence(timeout: 10))
      for _ in 0..<25 { app.typeKey(.downArrow, modifierFlags: []) }
      XCTAssertFalse(first.isHittable)
      element("palette-field").typeText("n")
      let isBack = expectation(for: NSPredicate(format: "isHittable == true"), evaluatedWith: first)
      await fulfillment(of: [isBack], timeout: 10)
    }
  #endif

  // MARK: Steps

  /// Only this launch deletes what the last test left. A later one in the same test keeps it.
  private func launchWithoutAccount() {
    app.launchEnvironment["DORURE_RESET"] = "1"
    app.launch()
    app.launchEnvironment["DORURE_RESET"] = nil
  }

  private func signIn(
    email: String = "olive@example.com", password: String = password
  ) {
    type(server, into: "login-server")
    type(email, into: "login-email")
    type(password, into: "login-password")
    press("login-submit")
  }

  private func waitForToday() {
    waitFor("empty-today")
    closePasswordSheet()
  }

  /// iOS offers to save the password, and its sheet covers the tab bar. It comes a moment after the
  /// sign-in, and not on every simulator.
  private func closePasswordSheet() {
    #if os(iOS)
      let notNow = app.buttons["Not Now"]
      if notNow.waitForExistence(timeout: 5) {
        notNow.tap()
        // The sheet can miss a tap while it slides in.
        if !notNow.waitForNonExistence(timeout: 5) { notNow.tap() }
        XCTAssert(notNow.waitForNonExistence(timeout: 10))
      }
    #endif
  }

  private func signOut() {
    #if os(iOS)
      go(to: "browse")
    #else
      press("sidebar-account")
    #endif
    press("browse-sign-out")
    press("sign-out-confirm")
  }

  private func go(to place: String) {
    #if os(iOS)
      press("tab-\(place)")
    #else
      press("sidebar-\(place)")
    #endif
  }

  private func element(_ id: String) -> XCUIElement {
    app.descendants(matching: .any).matching(identifier: id).firstMatch
  }

  private func waitFor(_ id: String, line: UInt = #line) {
    XCTAssert(element(id).waitForExistence(timeout: 30), "no \(id)", line: line)
  }

  private func press(_ id: String, line: UInt = #line) {
    waitFor(id, line: line)
    #if os(iOS)
      element(id).tap()
    #else
      element(id).click()
    #endif
  }

  private func type(_ text: String, into id: String, line: UInt = #line) {
    press(id, line: line)
    element(id).typeText(text)
  }
}

// MARK: Server

/// The fields that the tests read from any answer.
private struct Answer: Decodable {
  let link, email, secret, id, name: String?
}

private func invitation() async throws -> String {
  let answer = try JSONDecoder().decode(Answer.self, from: await post("/e2e/invitation"))
  return try XCTUnwrap(answer.link)
}

/// An account of its own, and a session in it that is not the one of the app.
private struct Account {
  let email, secret, workspace: String

  func addTask(_ title: String) async throws {
    try await post("/v1/workspaces/\(workspace)/tasks", ["title": title], secret)
  }

  func endOtherSessions() async throws {
    let tokens = try await send("GET", "/v1/tokens", token: secret)
    for token in try JSONDecoder().decode([Answer].self, from: tokens) where token.name != "test" {
      try await send("DELETE", "/v1/tokens/\(XCTUnwrap(token.id))", token: secret)
    }
  }
}

/// Not Olive, because she needs empty lists.
private func accountWithTasks(_ count: Int) async throws -> Account {
  let link = try await invitation()
  let token = try XCTUnwrap(link.split(separator: "#").last)
  let user = try await post(
    "/v1/auth/sign-up",
    [
      "token": String(token), "display_name": "Ada", "password": password, "time_zone": "UTC",
    ])
  let email = try XCTUnwrap(JSONDecoder().decode(Answer.self, from: user).email)
  let session = try await post(
    "/v1/auth/sign-in", ["email": email, "password": password, "device_name": "test"])
  let secret = try XCTUnwrap(JSONDecoder().decode(Answer.self, from: session).secret)
  let workspaces = try await send("GET", "/v1/workspaces", token: secret)
  let workspace = try XCTUnwrap(JSONDecoder().decode([Answer].self, from: workspaces).first?.id)
  let account = Account(email: email, secret: secret, workspace: workspace)
  for number in 1...count { try await account.addTask("Errand \(number)") }
  return account
}

@discardableResult
private func post(
  _ path: String, _ body: [String: String]? = nil, _ token: String? = nil
) async throws -> Data {
  try await send("POST", path, body, token: token)
}

@discardableResult
private func send(
  _ method: String, _ path: String, _ body: [String: String]? = nil, token: String? = nil
) async throws -> Data {
  var request = URLRequest(url: try XCTUnwrap(URL(string: server + path)))
  request.httpMethod = method
  if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
  if let body {
    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
    request.httpBody = try JSONEncoder().encode(body)
  }
  let (data, response) = try await URLSession.shared.data(for: request)
  let status = (response as? HTTPURLResponse)?.statusCode ?? 0
  XCTAssert((200..<300).contains(status), "\(path) answered \(status)")
  return data
}
