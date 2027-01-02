# CLAUDE.md

Dorure is an agent-first todo app: a Rust backend, CLI and MCP server, and
native apps for iOS, macOS and Android. It is self-hosted.

The Todoist epic "Dorure V1" (`6jHM3wfmvfHmv8QF`) is the source of these
decisions. It also names the approved mockups and the research reports. Read it
before you start a task. When a decision changes, update the epic and this file
together.

## Layout

```
crates/domain    shared types and pure rules, no I/O and no async code
crates/server    axum 0.8, sqlx 0.9, Postgres 18 migrations
crates/core      client shared with Swift and Kotlin through UniFFI, and used by the CLI:
                 HTTP client, offline sync engine, SQLite store, quick-add parser
crates/cli       the `dorure` binary
crates/mcp       the MCP server
crates/design    writes the Swift and Kotlin files of `design`
apps/apple       one SwiftUI multiplatform project for iOS and macOS
apps/android     Compose
design           colours, text styles, icons and emoji, shared by the apps
e2e/flows        one Argent flow per feature, shared by the apps
```

All business logic lives in Rust. The apps hold only UI and platform code.

Packages are named `dorure-<folder>`, because a package named `core` collides
with Rust's own `core`.

## Commands

GitHub Actions is off for now, so a pull request has no checks to wait for. Run these checks
locally, and those of the apps that you change. A pull request merges only when all of them
pass. `.github/workflows/ci.yml` has the full list. To turn it on again, run
`gh workflow enable ci`.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo nextest run --workspace --all-features --locked
cargo deny --locked check
```

To install the two cargo tools, run `brew install cargo-nextest cargo-deny`.
`rust-toolchain.toml` pins the toolchain, and rustup installs it on first use.

Every crate needs `[lints] workspace = true` in its `Cargo.toml`. A test checks
it.

The server and core tests need Postgres 18 and `DATABASE_URL`. Each test gets its own
database. CI starts one. Locally, run:

```sh
docker run -d --name dorure-pg -p 127.0.0.1:5432:5432 \
  -e POSTGRES_HOST_AUTH_METHOD=trust -e POSTGRES_DB=dorure postgres:18
export DATABASE_URL=postgres://postgres@127.0.0.1:5432/dorure
```

The attachment tests also need Garage, at `DORURE_S3_ENDPOINT`, by default
`http://127.0.0.1:3900`. The keys are for tests only. From the root of the repo, run:

```sh
docker run -d --name dorure-garage -p 127.0.0.1:3900:3900 \
  -v "$PWD/crates/server/tests/garage.toml:/etc/garage.toml:ro" \
  -e GARAGE_DEFAULT_ACCESS_KEY=GK00000000000000000000000000000000 \
  -e GARAGE_DEFAULT_SECRET_KEY=0000000000000000000000000000000000000000000000000000000000000000 \
  -e GARAGE_DEFAULT_BUCKET=dorure \
  dxflrs/garage:v2.5.0 /garage server --single-node --default-bucket
```

The server needs eight variables, and does not start without them. Locally, it uses
the Garage above, and a container catches its mails and shows them at
`http://127.0.0.1:8025`:

```sh
docker run -d -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 axllent/mailpit
export DATABASE_URL=postgres://postgres@127.0.0.1:5432/dorure
export DORURE_PUBLIC_URL=http://127.0.0.1:3000
export DORURE_SMTP_URL=smtp://127.0.0.1:1025
export DORURE_MAIL_FROM='Dorure <dorure@example.com>'
export DORURE_S3_ENDPOINT=http://127.0.0.1:3900
export DORURE_S3_BUCKET=dorure
export DORURE_S3_ACCESS_KEY_ID=GK00000000000000000000000000000000
export DORURE_S3_SECRET_ACCESS_KEY=0000000000000000000000000000000000000000000000000000000000000000
cargo run -p dorure-server
```

To use the shared dev bucket in place of the local Garage, load the S3 variables of
`.env`, which `wt` copies into each new worktree: `set -a; . ./.env; set +a`. Do not
load it before the tests, because they need the local Garage.

It migrates the database and listens on `DORURE_LISTEN`, by default
`127.0.0.1:3000`. The OpenAPI document is at `/v1/openapi.json`. Webhooks to private and
loopback addresses fail unless `DORURE_WEBHOOK_PRIVATE` is `true`. Set it only when you
trust every owner and admin of a workspace, because they can then reach the network of
the server. A remote mail
server needs `smtps://` or `?tls=required` in `DORURE_SMTP_URL`, because plain
`smtp://` sends the password unencrypted. `DORURE_S3_ENDPOINT` is the URL at which
the clients reach S3. `DORURE_S3_REGION` is `garage` by default.

For the first account, run `cargo run -p dorure-server -- invite <email>` with the
same variables. It prints a sign-up link that makes a server admin. For an address
that has an account, it makes that account a server admin.

### Apps

`apps/apple/README.md`, `apps/android/README.md` and `design/README.md` have the
commands and rules of each part. Read the one that you work on. In short:

```sh
apps/apple/build-core.sh --debug      # the Rust core for Swift, after each change of it
cargo run -p dorure-design            # after a change in design, then commit the result
```

Gradle builds the Rust core for Kotlin by itself.

- `crates/domain` and `crates/core` export real types to Swift and Kotlin with the cargo
  feature `uniffi`. There are no mirror types.
- Some names differ in the apps, because the platforms use them: `Task` is `TodoTask`,
  `Label` is `TaskLabel`, the sync `Error` is `CoreError` (`CoreException` in Kotlin), the
  quick-add `Context` is `QuickAddContext`, and `parse` is `parseQuickAdd`.
- An app gets its `Session` from `sign_in` or `join` in `crates/core/src/account.rs`, which also has
  `sign_up`, `forgot_password` and `parse_invitation`. Never log a `Session` or an `InvitationLink`,
  because Swift and Kotlin print the token in it.
- `Client::is_offline` says that the last sync failed because of the network or the server, and
  `Client::is_broken` because of the local store. `Change.connection` says that one of them changed.
  An ended session is neither, and only an answer of the server itself ends one.
- An id, a date and a time are strings in the apps. A malformed one is an error that the app
  can catch, but not a `CoreError`.
- When you add a public function to `Client`, export it and add its name to
  `crates/core/tests/bindings.rs`.
- A project stores the Phosphor name of its icon (`device-mobile`) or the emoji itself, and
  the name of its colour (`cobalt`). Never rename or remove one. An app that does not know
  a name shows a fallback.
- To add an icon, follow "Icons" in `design/README.md`.
- After a change of `Cargo.lock` or a new library in an app, follow "Licences" there.

### Flows

A flow is a test in `e2e/flows` that runs unchanged on iOS and Android, with Argent. It
needs Node 24, and the server for UI tests, which makes its own database next to the one in
`DATABASE_URL`:

```sh
DORURE_LISTEN=127.0.0.1:3000 cargo run -p dorure-server --example e2e
```

Install the app on a running simulator or emulator. For an emulator, also run
`adb reverse tcp:3000 tcp:3000`. Then:

```sh
npm ci
npm run e2e -- --device <UDID or serial> --var SERVER=http://127.0.0.1:3000
```

`SERVER` has this value by default. This runs every flow. A failed step leaves a screenshot in
`target/e2e`, but Argent can miss it on Android. Always name the device, because Argent picks
any running one without it, also a phone.

- Select by `id`, not by role. Argent gives some views a wrong role on iOS. The id is the
  `accessibilityIdentifier` in Swift and the `testTag` in Kotlin, with the same text.
- A flow has no steps for one platform. Put what only one system shows, such as the sheet that
  offers to save a password, under `when:`.
- When a simulator starts without the accessibility settings of Argent, an iOS sheet that offers to
  save a password makes every step fail with "com.apple.SafariViewService is the foreground app".
  A flow that signs in starts the app again to drop the sheet, as `shell.yaml` does. To start a
  simulator with the settings, use `npx --no-install argent run boot-device --udid <UDID>`. Add
  `--force` when it already runs.
- To run one flow, use `npx --no-install argent e2e run e2e/flows/<feature>.yaml --device <id>`.
  `argent e2e check <file>` finds mistakes without a device.
- Use the Argent of the repo, not a global one. Each installation has its own tool server,
  so versions do not disturb each other.
- `.mcp.json` gives the same Argent to Claude Code. To write a flow, read its skill
  `argent-create-e2e` with the tool `get-skill`. The recorder saves to `.argent/e2e`, so move
  the file to `e2e/flows`.

## Product decisions

### Domain

- A workspace is personal or shared. Its roles are owner, admin and member. Each
  user gets a personal workspace at sign-up and can create more.
- Projects nest at any depth. A project has a colour and an icon, from the
  shared Phosphor set or an emoji. There are no sections.
- A task without a project is in the Inbox.
- A task has a title, a Markdown description with inline attachments, a priority
  from P1 to P4, a due date, a start date, labels, subtasks at any depth,
  comments and typed links.

### Attachments

- A file belongs to a task. People and bots can upload and download.
- The client declares the name, the MIME type and the size, and then sends the bytes
  straight to S3 with a presigned URL. No bytes pass through the server.
- The URL signs the size and the type, so S3 refuses anything else. There is no call
  to finish an upload. A download of a file whose upload never finished answers 404.
- Both URLs last 15 minutes. A download is always saved, never shown by the browser.
- Markdown names a file as `dorure://attachment/<id>`. A client writes the reference
  only after the upload works. A reference that matches nothing is plain text.
- The first comment that names a file of its task takes it, through REST or sync. The
  file stays with it when an edit removes the reference.
- A file goes out of reach with its task, but not with its comment. Its bytes stay in
  S3.
- Devices hold no attachments and no runs, and a pull does not name them.

### Statuses

- The statuses are Draft, Todo, In progress, Error, Cancelled and Done.
- The database refuses a Done or Cancelled task that has no close reason.
- A close reason is a kind, an optional URL and an optional note. The kinds are
  Completed, Merged PR, Duplicate, Won't do, Superseded and Failed.
- Duplicate and Superseded require the other task and create the link.

### Links

- The link types are `next_to_start`, `implemented_by` and `superseded_by`.
- Done and Cancelled both start the follow-ups. A follow-up starts only when it is
  a Draft and all its predecessors are closed.

### Labels

- A label is workspace-wide, or scoped to projects and their children.
- Each label carries a prompt. No project can override it.
- An out-of-scope label stays on the task, greyed out. Its prompt is not sent.

### Assignee and delegate

- The assignee is always a human and defaults to the creator.
- The delegate is an optional bot.
- A bot gets a task when all of these are true: it is the delegate, the task is
  Todo, the start date has come, and every `next_to_start` predecessor is closed.

### Bots

- A bot belongs to one workspace. It has a name, an avatar (an icon or emoji, and a
  colour, as for a project), a webhook URL and tokens.
- Delivery uses signed webhooks (Standard Webhooks) and a pull inbox.
- A bot acknowledges within 5 minutes, from 1 to 60 for each bot. It runs 3 concurrent
  tasks by default, from 1 to 10, and the queue is visible. Retries last about 45
  minutes, with 7 attempts. Then the task goes to Error and the user gets a push.
- A run is one try of a bot at a task. `Write::commit` calls `runs::settle`, so every
  write makes the runs follow the tasks. A task that a bot can start always has one
  open run. A retry is a new run.
- A run takes a slot when it goes out or when the bot claims it. It keeps the slot until
  it ends, also while it waits for a person. After the acknowledgement there is no
  deadline.
- The next comment of a person answers a question. The bot gets the same run again, as
  `task.answered`, with a new deadline. An acknowledgement
  counts only when the bot can have the answer: an attempt is on its way, or got no reply.
  Before that, it is for an older message. A comment that a device wrote before
  the question is no answer.
- `worker::tick` does all that needs no request. It takes the time as an argument, so a
  test moves the clock. It must not commit when nothing is due, because each commit
  wakes it.
- Every member and bot can read the webhook URL, so it must hold no secret.
- The database holds the signing secret in plain text, because the server signs with it.
  After a rotation, both secrets sign for 24 hours.
- The server keeps each webhook with its attempts for 30 days. Its id is the `webhook-id`,
  the same for each attempt.
- A deleted bot stays in the list, with `deactivated_at`. Its open tasks lose their
  delegate.
- The payload is versioned and carries the full context. A new field keeps the version.
- A bot can comment, set In progress or Error, create subtasks and follow-ups,
  close with a reason, and ask a question ("waiting for you").
- A bot changes only the tasks it is the delegate of or made. There it can set In
  progress or Error, close, and add subtasks and follow-ups. By default, their assignee is
  the one of the task they come from. A bot sets a delegated task In progress only
  when it has the open run. Anywhere in its workspace, a bot can read, comment, edit its
  own comments and attach files.
- Admins and owners manage bots and their tokens. Removing an admin does not revoke
  the bot tokens they made. The token list names who made each one.
- A bot cannot delete or change settings. An agent can still use the
  machine-wide CLI with the admin token to help configure things.

### Recurrence

- Rules use RRULE. A series has one open occurrence at a time.
- `RecurrenceRule` in `crates/domain/src/recurrence.rs` reads and expands a rule: DAILY, WEEKLY,
  MONTHLY and YEARLY with INTERVAL, BYDAY (also `2TU` and `-1FR`), BYMONTHDAY (also -1) and BYMONTH.
  The API refuses any other rule. Do not use the `rrule` crate, because it needs chrono.
- A recurrence has an anchor, the DTSTART, and the date that the rule gives: start or due. So a
  later change of a date moves one occurrence and not the series. Start and due keep their distance,
  and a time stays the same on the clock.
- A plain MONTHLY or YEARLY on a day that a month lacks takes the last day of the month. An explicit
  BYMONTHDAY=31 skips the month, as in RFC 5545.
- Closing an occurrence creates the next one, on the next rule date after the
  scheduled date. It skips past dates.
- "every!" counts from the close date.
- Done and Cancelled both make the next occurrence. It is a Todo with the same fields, labels, place,
  people and reminders, but without the comments, links and files. A delete ends the series.
- The next occurrence gets a copy of the subtasks at every depth, all open again, with their dates as
  far from it as before. The links that put them in order come too, so a later step is a Draft again. A
  copy for a bot never starts before an occurrence that has a start date. Otherwise, a copy without one
  starts on its own due date or on that of the occurrence, whichever comes first. These stay behind: a subtask that repeats, one that
  closed as Duplicate or Superseded, and one that a bot made.
- Opening the last occurrence again deletes the next one when nobody touched it. Otherwise the
  opened task leaves the series.
- Only the server makes an occurrence. A device gets it with the next pull.
- Without a start date, a bot gets an occurrence on its due date. Otherwise it would close one after
  the other without end. For the same reason, the start after an "every!" is at least the day after
  the close.

### Reminders

- A reminder is a number of minutes before the start or the due date. A task has at most 10. A due time
  gets one at that time by default, and an empty list means none.
- An all-day date counts from 9:00 in the time zone of the assignee.
- `worker::tick` fires it as a `task.reminded` event without an actor. It fires once for each date
  and time. A moment that is past when someone writes the dates or the reminders is silent. One that
  passes while the server is down fires later. A closed task does not remind.

### Time zone

- Each user has an IANA time zone. Sign-up requires it, and `/v1/me/settings` reads and changes it. The
  one of the assignee decides when a day starts.
- An app gives the zone of the device to `Client::set_time_zone`. The next sync sends it before the
  queue, and only when this device did not send the same one last. So the zone follows the device that
  moved last. A new store sends it too, so a sign-in on a device counts as a move.
- The server has its own list of zones, from jiff.

### Sync

- The apps are offline-first. A client writes each operation locally first, and
  the server puts the operations in one order.
- Conflicts use hybrid logical clocks, and the last write wins per field.
- The full action history is kept, and a losing value stays in it.
- The server rejects tree cycles.
- A WebSocket tells clients to pull.
- The endpoints are `POST /v1/sync/push`, `GET /v1/sync/pull` and `GET /v1/sync/ws`, for
  people only. The cursor of a pull is opaque.
- The server runs each operation through the same write function as REST, once per
  operation id. A new write route needs a `Command` when it must work offline.
- Fields that only make sense together share one clock, as in `clock_of`: `start`, `due`,
  `status` with its close reason, and `parent`. A REST write always wins.
- An operation that breaks a rule is rejected on its own, and the next ones go on. The
  device takes it out of the view and keeps it in `rejections()` until the user
  dismisses it.
- A delete wins over newer edits. The text of a lost or late edit stays in the history, in
  an `overridden` event.
- A synced task drops labels that no longer exist.
- On a device, `base` is the last row of the server and `view` is that row with the queue
  on top. The apps read only `view`. Core repeats the rules of the server, so change both
  together. The property test in `crates/core/tests/sync.rs` compares them.
- The SQLite file holds the JSON of domain types. When such a type gets a new required
  field, add a migration in `crates/core/src/sync/store.rs`. Queued commands must stay
  readable.
- `Client::sync`, `Client::run`, `Client::sign_out` and the async functions of `account` need a
  tokio runtime with timers and network. The other functions of `Client` need none.
- Each account has its own SQLite file. Workspaces, members and bots change online only.
- Search uses Postgres full-text on the server and SQLite FTS5 on devices. `GET /v1/search`
  covers every workspace of the caller, also for a bot.
- Both searches match the same way: every piece between spaces must be in one task or in one
  comment. Punctuation separates words, and the words of one piece are next to each other, in
  order. The end of a piece can be missing. Accents and case do not matter. Change `full_text` in
  `crates/core/src/sync/query.rs` and `crates/server/src/routes/search.rs` together.
- The migration creates the `unaccent` extension. The owner of the database can do that. For
  another user, create the extension first.

### Auth

- People sign in with email and password (argon2id). Email verification and
  reset by email exist. Sign-up is by invitation only.
- An owner invites to a shared workspace. A server admin invites to the server. An
  invitation is for one address, works once and lasts 7 days. An address gets one
  invitation mail a minute.
- The CLI uses the OAuth device flow.
- All tokens are opaque and the server stores only their hash. The kinds are session
  (`dst_`), CLI (`dct_`), personal (`dpt_`) and bot (`dbt_`). Sessions and CLI tokens
  end after 90 days without use. The others last until someone revokes them.
- A personal token has all the rights of its user, except that only a session can
  create personal tokens and approve devices.
- A password reset revokes every token of the user and the invitations they made. Bot
  tokens stay.
- A route in a workspace names its level through its extractor in `auth.rs`:
  `Anyone` (members and bots), `Person` (members), `Admin` (admins and owners) or
  `Owner`. Only owners invite, change members and delete the workspace.
- A workspace keeps at least one owner. A removed member stays in the member list, and
  their tasks stay theirs, but they get no new ones.

### Infrastructure

- The server runs with Docker Compose. It uses the host's existing reverse proxy
  and backups.
- Mail goes through the existing self-hosted mail server.
- Attachments live in Garage S3 with presigned URLs, up to 100 MiB per file.
- Push goes through APNs (`.p8` key) and FCM.

### Quality

- Rust: clippy pedantic, rustfmt, nextest and cargo-deny.
- Apple: swiftlint and swift-format. Android: ktlint.
- Every app task needs Rust unit tests, XCUITest or Compose UI tests, and one
  shared Argent flow that runs on the iOS Simulator and the Android emulator. Its
  PR shows light and dark screenshots of both platforms.

### Distribution

- No app store. Every release goes to GitHub Releases, except the iOS app. A tag `v<version>`
  makes it, and `RELEASING.md` has the steps. The version comes from `Cargo.toml` only.
- The installed apps look at the latest release of GitHub, so one release has the files of
  them all, and it appears only when it is complete. Never rename `appcast.xml`.
- iOS: a signed build that the owner makes on their Mac, without an update check. It never goes to a
  release or an artifact, because it names their devices and the repo is public.
- macOS: a signed, notarized DMG with Sparkle 2.
- Android: a signed APK. When it starts, but not on a return to it, the app looks for a
  newer release and offers to install it.
- CLI: cargo-dist and axoupdater.

### Design

- The approved mockups are the reference for every screen. The epic lists the
  chosen variant of each one.
- The "Waiting for you" filter chip exists on iOS and Android.
- Android quick add docks to the keyboard. Android dynamic colour is off.

## Platform parity rule

The iOS/macOS task and the Android task of one feature share one acceptance list
and one Argent flow, `e2e/flows/<feature>.yaml`.

- The task that lands first writes the flow. The other task reuses it unchanged.
- The owner merges the Apple PR first.
- The Android task holds the `next:` line for both tasks of the next feature.
- Each feature task opens with a guard that checks that the previous pair is
  closed.
