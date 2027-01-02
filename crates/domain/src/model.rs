//! Entities and request bodies, as they travel in JSON.

// In a patch, the outer `Option` says whether the field was sent and the inner
// one whether it is null.
#![allow(clippy::option_option)]

use jiff::{Timestamp, civil::Date};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
#[cfg(feature = "openapi")]
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RecurrenceRule;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Status {
    Draft,
    #[default]
    Todo,
    InProgress,
    Error,
    Cancelled,
    Done,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
            Self::Done => "done",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CloseKind {
    Completed,
    MergedPr,
    Duplicate,
    WontDo,
    Superseded,
    Failed,
}

impl CloseKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::MergedPr => "merged_pr",
            Self::Duplicate => "duplicate",
            Self::WontDo => "wont_do",
            Self::Superseded => "superseded",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LinkKind {
    NextToStart,
    ImplementedBy,
    SupersededBy,
}

impl LinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NextToStart => "next_to_start",
            Self::ImplementedBy => "implemented_by",
            Self::SupersededBy => "superseded_by",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum WorkspaceKind {
    Personal,
    Shared,
}

impl WorkspaceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Shared => "shared",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Role {
    Owner,
    Admin,
    #[default]
    Member,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub enum TokenKind {
    Session,
    Cli,
    Personal,
    Bot,
}

impl TokenKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Cli => "cli",
            Self::Personal => "personal",
            Self::Bot => "bot",
        }
    }
}

/// The `entity_type` of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum EntityKind {
    Workspace,
    Member,
    Bot,
    Project,
    Label,
    Task,
    Link,
    Comment,
    Attachment,
    Run,
}

impl EntityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Member => "member",
            Self::Bot => "bot",
            Self::Project => "project",
            Self::Label => "label",
            Self::Task => "task",
            Self::Link => "link",
            Self::Comment => "comment",
            Self::Attachment => "attachment",
            Self::Run => "run",
        }
    }
}

/// How far a bot is with a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub enum RunState {
    /// In the queue of the bot, or on its way to it.
    Pending,
    /// The bot has it, and has to acknowledge it.
    Delivered,
    Acknowledged,
    /// The task is In progress.
    Active,
    /// The bot asked a question, and waits for the comment of a person.
    AwaitingInput,
    /// The task was closed.
    Done,
    Error,
    /// A person took the task back.
    Cancelled,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Acknowledged => "acknowledged",
            Self::Active => "active",
            Self::AwaitingInput => "awaiting_input",
            Self::Done => "done",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub enum DeliveryStatus {
    Pending,
    Delivered,
    Failed,
    /// It was no longer needed.
    Cancelled,
}

impl DeliveryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CloseReason {
    pub kind: CloseKind,
    pub url: Option<String>,
    pub note: Option<String>,
    pub other_task_id: Option<Uuid>,
}

/// One of the two dates of a task, with its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
// In the order of their names, which is the order of the rows in Postgres.
pub enum TaskDate {
    Due,
    Start,
}

impl TaskDate {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Due => "due",
            Self::Start => "start",
        }
    }
}

/// How a task repeats. When it closes, the server makes the next occurrence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Recurrence {
    /// An RRULE value (RFC 5545), without a DTSTART: FREQ with INTERVAL, BYDAY, BYMONTHDAY and
    /// BYMONTH.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub rule: RecurrenceRule,
    /// "every!": count from the close date.
    #[serde(default)]
    pub from_completion: bool,
    /// The date that the rule gives. The other one keeps its distance. By default the start, and the
    /// due date of a task without a start.
    pub drives: Option<TaskDate>,
    /// The DTSTART, by default that date as it is when the recurrence is written. INTERVAL counts
    /// from it, and it holds the day of a rule that names none. So a later change of the date moves
    /// one occurrence. To move the series, write the recurrence again without an anchor.
    #[serde(default, deserialize_with = "plain_date")]
    pub anchor: Option<Date>,
}

/// It fires once for each date. An all-day date counts from 9:00 in the time zone of the assignee.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Reminder {
    pub relative_to: TaskDate,
    /// From 0 to 527040, which is 366 days.
    pub minutes_before: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub kind: WorkspaceKind,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Project {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub position: String,
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record), uniffi(name = "TodoTask"))]
pub struct Task {
    pub id: Uuid,
    pub workspace_id: Uuid,
    /// `None` for a task in the Inbox.
    pub project_id: Option<Uuid>,
    pub parent_task_id: Option<Uuid>,
    pub title: String,
    pub description_md: String,
    pub priority: i16,
    pub start_date: Option<Date>,
    pub start_time: Option<Timestamp>,
    pub due_date: Option<Date>,
    pub due_time: Option<Timestamp>,
    pub recurrence: Option<Recurrence>,
    /// The same for all the occurrences of a series. The server sets it.
    pub series_id: Option<Uuid>,
    pub reminders: Vec<Reminder>,
    pub status: Status,
    pub close_reason: Option<CloseReason>,
    pub closed_at: Option<Timestamp>,
    pub closed_by: Option<Uuid>,
    pub assignee_id: Uuid,
    pub delegate_id: Option<Uuid>,
    pub label_ids: Vec<Uuid>,
    pub position: String,
    pub created_by: Uuid,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TaskView {
    #[serde(flatten)]
    pub task: Task,
    pub out_of_scope_label_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record), uniffi(name = "TaskLabel"))]
pub struct Label {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub color: Option<String>,
    pub prompt: String,
    pub scope_project_ids: Vec<Uuid>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TaskLink {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub source_task_id: Uuid,
    pub target_task_id: Uuid,
    pub kind: LinkKind,
    pub created_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Comment {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub task_id: Uuid,
    pub author_id: Uuid,
    pub body_md: String,
    pub created_at: Timestamp,
    pub edited_at: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SearchHit {
    pub task: TaskView,
    /// The comment of the task that matches, or `None` when the task itself does.
    pub comment: Option<Comment>,
}

/// A file of a task. Markdown names it as `dorure://attachment/<id>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Attachment {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub task_id: Uuid,
    /// The first comment that named the file.
    pub comment_id: Option<Uuid>,
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub uploaded_by: Uuid,
    pub created_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct AttachmentUpload {
    pub attachment: Attachment,
    /// PUT the bytes here within 15 minutes, with the MIME type as `Content-Type` and exactly
    /// `size_bytes` bytes. Name the file in a text only after that works.
    pub upload_url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct AttachmentDownload {
    pub attachment: Attachment,
    /// It works for 15 minutes. It answers 404 when the upload never finished.
    pub download_url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    /// A server admin, who can invite to the server.
    pub is_admin: bool,
    pub email_verified: bool,
}

/// What a person chose for themselves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Settings {
    /// An IANA name, such as `Europe/Paris`. It decides when a day starts.
    pub time_zone: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct SettingsPatch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub time_zone: Option<String>,
}

/// A person in a workspace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Member {
    /// The actor id, which tasks and comments refer to.
    pub id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub role: Role,
    pub created_at: Timestamp,
    /// Set for a removed member.
    pub deactivated_at: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct MemberPatch {
    pub role: Role,
}

/// A pending invitation to a workspace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Invitation {
    pub id: Uuid,
    pub email: String,
    pub role: Role,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct NewInvitation {
    pub email: String,
    #[serde(default)]
    pub role: Role,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Bot {
    /// The actor id, which tasks and comments refer to.
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    /// With the colour, the avatar. As for a project.
    pub icon: Option<String>,
    pub color: Option<String>,
    /// Without one, the bot only pulls its inbox. Every member can read it, so it is no secret.
    pub webhook_url: Option<String>,
    /// How long the bot has to acknowledge a run.
    pub ack_timeout_minutes: i16,
    pub max_concurrent_runs: i16,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Set for a deleted bot.
    pub deactivated_at: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct NewBot {
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub webhook_url: Option<String>,
    /// From 1 to 60.
    #[serde(default = "five")]
    pub ack_timeout_minutes: i16,
    /// From 1 to 10.
    #[serde(default = "three")]
    pub max_concurrent_runs: i16,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct BotPatch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub color: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    /// Null makes the bot pull its inbox.
    pub webhook_url: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub ack_timeout_minutes: Option<i16>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub max_concurrent_runs: Option<i16>,
}

/// The secrets that sign the webhooks of a bot. It has no `Debug`, so that no log can show them.
#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct BotSecret {
    pub secret: String,
    pub rotated_at: Option<Timestamp>,
    /// It signs too, until `previous_expires_at`.
    pub previous_secret: Option<String>,
    pub previous_expires_at: Option<Timestamp>,
}

/// One try of a bot at a task. A retry is a new run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Run {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub task_id: Uuid,
    pub bot_id: Uuid,
    pub state: RunState,
    /// Why it failed.
    pub error: Option<String>,
    /// The last question of the bot.
    pub question_comment_id: Option<Uuid>,
    /// The answers that the bot proposes.
    pub choices: Vec<String>,
    /// The answer to the last question.
    pub answer_comment_id: Option<Uuid>,
    pub created_at: Timestamp,
    /// When it took one of the slots of the bot. Null in the queue.
    pub dispatched_at: Option<Timestamp>,
    /// When the bot got it, or the last answer.
    pub delivered_at: Option<Timestamp>,
    /// Without an acknowledgement before this, the run fails.
    pub ack_by: Option<Timestamp>,
    pub acknowledged_at: Option<Timestamp>,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct RunView {
    #[serde(flatten)]
    pub run: Run,
    /// From 1. Null outside the queue.
    pub queue_position: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct NewQuestion {
    /// It becomes a comment on the task.
    pub body_md: String,
    /// At most 3.
    #[serde(default)]
    pub choices: Vec<String>,
}

/// One HTTP request of a delivery.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Attempt {
    pub sent_at: Timestamp,
    pub latency_ms: i64,
    /// Null when there was no answer.
    pub status: Option<u16>,
    /// Why there was no answer.
    pub error: Option<String>,
    /// The start of the answer.
    pub response: Option<String>,
}

/// One message to the webhook of a bot, with all its attempts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Delivery {
    /// The `webhook-id`. It is the same for each attempt.
    pub id: Uuid,
    pub bot_id: Uuid,
    /// Null for a test event.
    pub run_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    /// The `type` of the payload.
    pub event: String,
    pub status: DeliveryStatus,
    pub attempts: Vec<Attempt>,
    pub next_attempt_at: Option<Timestamp>,
    /// The body of the last attempt.
    pub body: Option<String>,
    pub created_at: Timestamp,
}

/// What a webhook sends, and what a claim answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Payload {
    /// 1. Another number means that a field changed its meaning or went away.
    pub version: u8,
    pub timestamp: Timestamp,
    pub bot_id: Uuid,
    pub workspace: Workspace,
    #[serde(flatten)]
    pub event: PayloadEvent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub enum PayloadEvent {
    /// The bot can start.
    #[serde(rename = "task.ready")]
    TaskReady(Box<RunContext>),
    /// A person answered the question of the bot.
    #[serde(rename = "task.answered")]
    TaskAnswered(Box<RunContext>),
    #[serde(rename = "test.ping")]
    TestPing,
}

impl PayloadEvent {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TaskReady(_) => "task.ready",
            Self::TaskAnswered(_) => "task.answered",
            Self::TestPing => "test.ping",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct RunContext {
    pub run: Run,
    pub task: Task,
    /// The names of the projects, from the root. Empty in the Inbox.
    pub project_path: Vec<String>,
    /// The labels that apply where the task is, with their prompts.
    pub labels: Vec<Label>,
    pub subtasks: Vec<Task>,
    /// Oldest first.
    pub comments: Vec<PayloadComment>,
    pub links: Vec<PayloadLink>,
    /// The files of the task and its comments. The URLs work for 15 minutes.
    pub attachments: Vec<AttachmentDownload>,
    /// The comment that answers the question of the bot.
    pub answer: Option<Comment>,
    /// The task in the app.
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct PayloadComment {
    #[serde(flatten)]
    pub comment: Comment,
    pub author_name: String,
    pub author_is_bot: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct PayloadLink {
    #[serde(flatten)]
    pub link: TaskLink,
    /// The task at the other end.
    pub other_task: Task,
}

// The types with a password or a secret have no `Debug`, so that no log can show it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct SignUp {
    /// From the link of the invitation.
    pub token: String,
    pub display_name: String,
    pub password: String,
    /// An IANA name, such as `Europe/Paris`. It decides when a day starts.
    pub time_zone: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct SignIn {
    pub email: String,
    pub password: String,
    /// The name of the session in the list of tokens.
    pub device_name: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct SignedIn {
    pub secret: String,
    pub user: User,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct LinkToken {
    /// From the link in the mail.
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct ForgotPassword {
    pub email: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct ResetPassword {
    /// From the link in the mail.
    pub token: String,
    pub password: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct NewServerInvitation {
    pub email: String,
}

/// Whoever the token of the request belongs to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub enum Me {
    User(User),
    Bot {
        id: Uuid,
        name: String,
        workspace_id: Uuid,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Token {
    pub id: Uuid,
    pub kind: TokenKind,
    pub name: String,
    /// The end of the secret, to tell tokens apart.
    pub last_four: String,
    pub created_by: Uuid,
    pub created_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
}

/// The only answer that has the secret. It has no `Debug`, so that no log can show it.
#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct CreatedToken {
    #[serde(flatten)]
    pub token: Token,
    pub secret: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct NewToken {
    pub name: String,
}

/// The answer of a person to a device that asks for a token.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct DeviceAnswer {
    /// Case, spaces and hyphens do not matter.
    pub user_code: String,
    /// False denies the device.
    pub approve: bool,
}

/// Always creates a shared workspace. Sign-up creates the personal one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct NewWorkspace {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct WorkspacePatch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NewProject {
    pub name: String,
    pub parent_id: Option<Uuid>,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub position: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct ProjectPatch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent_id: Option<Option<Uuid>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub color: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub position: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub archived: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NewTask {
    pub title: String,
    /// Without a project and a parent, the task goes to the Inbox.
    pub project_id: Option<Uuid>,
    pub parent_task_id: Option<Uuid>,
    pub description_md: Option<String>,
    #[serde(default = "lowest_priority")]
    pub priority: i16,
    #[serde(default, deserialize_with = "plain_date")]
    pub start_date: Option<Date>,
    #[serde(default, deserialize_with = "stored_time")]
    pub start_time: Option<Timestamp>,
    #[serde(default, deserialize_with = "plain_date")]
    pub due_date: Option<Date>,
    #[serde(default, deserialize_with = "stored_time")]
    pub due_time: Option<Timestamp>,
    /// It needs a start date or a due date.
    pub recurrence: Option<Recurrence>,
    /// At most 10. Without them, a task with a due time gets one at that time.
    pub reminders: Option<Vec<Reminder>>,
    #[serde(default)]
    pub status: Status,
    pub close_reason: Option<CloseReason>,
    pub assignee_id: Option<Uuid>,
    pub delegate_id: Option<Uuid>,
    #[serde(default)]
    pub label_ids: Vec<Uuid>,
    pub position: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct TaskPatch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub title: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    /// Null moves the task to the Inbox.
    pub project_id: Option<Option<Uuid>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent_task_id: Option<Option<Uuid>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub description_md: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub priority: Option<i16>,
    #[serde(
        default,
        deserialize_with = "plain_date",
        skip_serializing_if = "Option::is_none"
    )]
    pub start_date: Option<Option<Date>>,
    #[serde(
        default,
        deserialize_with = "stored_time",
        skip_serializing_if = "Option::is_none"
    )]
    pub start_time: Option<Option<Timestamp>>,
    #[serde(
        default,
        deserialize_with = "plain_date",
        skip_serializing_if = "Option::is_none"
    )]
    pub due_date: Option<Option<Date>>,
    #[serde(
        default,
        deserialize_with = "stored_time",
        skip_serializing_if = "Option::is_none"
    )]
    pub due_time: Option<Option<Timestamp>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    /// Null ends the series with this occurrence.
    pub recurrence: Option<Option<Recurrence>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    /// All the reminders, at most 10.
    pub reminders: Option<Vec<Reminder>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub status: Option<Status>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub close_reason: Option<CloseReason>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub assignee_id: Option<Uuid>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub delegate_id: Option<Option<Uuid>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub label_ids: Option<Vec<Uuid>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub position: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NewLabel {
    pub name: String,
    pub color: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub scope_project_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct LabelPatch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub color: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub prompt: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "openapi", schema(nullable = false))]
    pub scope_project_ids: Option<Vec<Uuid>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NewLink {
    pub kind: LinkKind,
    pub target_task_id: Uuid,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct NewComment {
    pub body_md: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct CommentPatch {
    pub body_md: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct NewAttachment {
    pub file_name: String,
    pub mime_type: String,
    /// At most 100 MiB.
    pub size_bytes: i64,
}

fn lowest_priority() -> i16 {
    4
}

fn five() -> i16 {
    5
}

fn three() -> i16 {
    3
}

/// Runs only when the field is sent, so null reaches `T`. An `Option` takes it as `Some(None)`
/// and any other type refuses it.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Reads YYYY-MM-DD. jiff also reads a full timestamp as a date and drops the offset, which can
/// store the wrong day.
pub(crate) fn iso_date(text: &str) -> Option<Date> {
    text.parse()
        .ok()
        .filter(|date: &Date| text.len() == 10 && date.to_string() == text)
}

/// `T` is the optional date of a new task, or the same inside the outer `Option` of a patch.
fn plain_date<'de, T: From<Option<Date>>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    let Some(text) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None.into());
    };
    iso_date(&text)
        .map(|date| Some(date).into())
        .ok_or_else(|| D::Error::custom("expected a date as YYYY-MM-DD"))
}

/// Postgres stores microseconds and rounds the rest, so the rest is cut off here. A time that is
/// sent again then equals the stored one. `T` is as in `plain_date`.
fn stored_time<'de, T: From<Option<Timestamp>>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    let time = Option::<Timestamp>::deserialize(deserializer)?
        .map(|time| Timestamp::from_microsecond(time.as_microsecond()))
        .transpose()
        .map_err(D::Error::custom)?;
    Ok(time.into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn as_str_is_the_serde_name() {
        macro_rules! check {
            ($($value:expr => $name:literal),* $(,)?) => {$(
                assert_eq!($value.as_str(), $name);
                assert_eq!(serde_json::to_value($value).unwrap(), $name);
            )*};
        }
        check! {
            Status::Draft => "draft",
            Status::Todo => "todo",
            Status::InProgress => "in_progress",
            Status::Error => "error",
            Status::Cancelled => "cancelled",
            Status::Done => "done",
            CloseKind::Completed => "completed",
            CloseKind::MergedPr => "merged_pr",
            CloseKind::Duplicate => "duplicate",
            CloseKind::WontDo => "wont_do",
            CloseKind::Superseded => "superseded",
            CloseKind::Failed => "failed",
            LinkKind::NextToStart => "next_to_start",
            LinkKind::ImplementedBy => "implemented_by",
            LinkKind::SupersededBy => "superseded_by",
            TaskDate::Due => "due",
            TaskDate::Start => "start",
            WorkspaceKind::Personal => "personal",
            WorkspaceKind::Shared => "shared",
            Role::Owner => "owner",
            Role::Admin => "admin",
            Role::Member => "member",
            TokenKind::Session => "session",
            TokenKind::Cli => "cli",
            TokenKind::Personal => "personal",
            TokenKind::Bot => "bot",
            EntityKind::Workspace => "workspace",
            EntityKind::Member => "member",
            EntityKind::Bot => "bot",
            EntityKind::Project => "project",
            EntityKind::Label => "label",
            EntityKind::Task => "task",
            EntityKind::Link => "link",
            EntityKind::Comment => "comment",
            EntityKind::Attachment => "attachment",
            EntityKind::Run => "run",
            RunState::Pending => "pending",
            RunState::Delivered => "delivered",
            RunState::Acknowledged => "acknowledged",
            RunState::Active => "active",
            RunState::AwaitingInput => "awaiting_input",
            RunState::Done => "done",
            RunState::Error => "error",
            RunState::Cancelled => "cancelled",
            DeliveryStatus::Pending => "pending",
            DeliveryStatus::Delivered => "delivered",
            DeliveryStatus::Failed => "failed",
            DeliveryStatus::Cancelled => "cancelled",
        }
    }

    fn refuses<T: serde::de::DeserializeOwned>(body: serde_json::Value) -> bool {
        serde_json::from_value::<T>(body).is_err()
    }

    #[test]
    fn close_reason_refuses_unknown_fields() {
        let reason = json!({ "kind": "completed", "ulr": "https://example.com" });
        assert!(refuses::<NewTask>(
            json!({ "title": "Buy milk", "status": "done", "close_reason": reason })
        ));
        assert!(refuses::<TaskPatch>(
            json!({ "status": "done", "close_reason": reason })
        ));
    }

    #[test]
    fn patch_null_clears_every_nullable_field() {
        let body = json!({
            "project_id": null, "parent_task_id": null, "start_date": null, "start_time": null,
            "due_date": null, "due_time": null, "recurrence": null, "delegate_id": null,
        });
        let patch: TaskPatch = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(patch.project_id, Some(None));
        assert_eq!(patch.parent_task_id, Some(None));
        assert_eq!(patch.start_date, Some(None));
        assert_eq!(patch.start_time, Some(None));
        assert_eq!(patch.due_date, Some(None));
        assert_eq!(patch.due_time, Some(None));
        assert_eq!(patch.recurrence, Some(None));
        assert_eq!(patch.delegate_id, Some(None));
        assert_eq!(serde_json::to_value(patch).unwrap(), body);

        let body = json!({ "parent_id": null, "color": null, "icon": null });
        let patch: ProjectPatch = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(patch.parent_id, Some(None));
        assert_eq!(patch.color, Some(None));
        assert_eq!(patch.icon, Some(None));
        assert_eq!(serde_json::to_value(patch).unwrap(), body);

        let body = json!({ "color": null });
        let patch: LabelPatch = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(patch.color, Some(None));
        assert_eq!(serde_json::to_value(patch).unwrap(), body);
    }

    #[test]
    fn patch_null_is_refused_on_required_fields() {
        for field in [
            "title",
            "description_md",
            "priority",
            "status",
            "close_reason",
            "assignee_id",
            "label_ids",
            "reminders",
            "position",
        ] {
            assert!(refuses::<TaskPatch>(json!({ field: null })), "{field}");
        }
        for field in ["name", "position", "archived"] {
            assert!(refuses::<ProjectPatch>(json!({ field: null })), "{field}");
        }
        for field in ["name", "prompt", "scope_project_ids"] {
            assert!(refuses::<LabelPatch>(json!({ field: null })), "{field}");
        }
        assert!(refuses::<WorkspacePatch>(json!({ "name": null })));
        assert!(refuses::<SettingsPatch>(json!({ "time_zone": null })));
        for field in ["name", "ack_timeout_minutes", "max_concurrent_runs"] {
            assert!(refuses::<BotPatch>(json!({ field: null })), "{field}");
        }
        assert!(refuses::<CommentPatch>(json!({ "body_md": null })));

        // Absent stays fine for all of them.
        for patch in [
            serde_json::to_value(serde_json::from_str::<TaskPatch>("{}").unwrap()),
            serde_json::to_value(serde_json::from_str::<ProjectPatch>("{}").unwrap()),
            serde_json::to_value(serde_json::from_str::<LabelPatch>("{}").unwrap()),
            serde_json::to_value(serde_json::from_str::<WorkspacePatch>("{}").unwrap()),
            serde_json::to_value(serde_json::from_str::<BotPatch>("{}").unwrap()),
        ] {
            assert_eq!(patch.unwrap(), json!({}));
        }
    }

    #[test]
    fn request_dates_are_plain_dates() {
        let date = Some(jiff::civil::date(2026, 3, 1));
        for field in ["start_date", "due_date"] {
            for text in [
                "2026-03-01T23:30:00+02:00",
                "2026-03-01T23:30:00",
                "20260301",
                "20260301T1",
                "-000001-03-01",
                "2026-3-1",
                "2026-02-30",
                "",
            ] {
                assert!(
                    refuses::<NewTask>(json!({ "title": "Buy milk", field: text })),
                    "{field} {text}"
                );
                assert!(
                    refuses::<TaskPatch>(json!({ field: text })),
                    "{field} {text}"
                );
            }
        }
        let body = json!({ "title": "a", "start_date": "2026-03-01", "due_date": "2026-03-01" });
        let task: NewTask = serde_json::from_value(body.clone()).unwrap();
        assert_eq!((task.start_date, task.due_date), (date, date));
        let patch: TaskPatch = serde_json::from_value(body).unwrap();
        assert_eq!((patch.start_date, patch.due_date), (Some(date), Some(date)));

        let body = json!({ "title": "a", "start_date": null });
        let task: NewTask = serde_json::from_value(body).unwrap();
        assert_eq!((task.start_date, task.due_date), (None, None));
    }

    #[test]
    fn patch_absent_and_null_differ() {
        let date = Some(jiff::civil::date(2026, 3, 1));
        for (body, due_date) in [
            (json!({}), None),
            (json!({ "due_date": null }), Some(None)),
            (json!({ "due_date": "2026-03-01" }), Some(date)),
        ] {
            let patch: TaskPatch = serde_json::from_value(body.clone()).unwrap();
            assert_eq!(patch.due_date, due_date);
            assert_eq!(serde_json::to_value(patch).unwrap(), body);
        }
        assert!(serde_json::from_value::<TaskPatch>(json!({ "due": null })).is_err());
    }

    #[test]
    fn new_task_defaults() {
        let task: NewTask = serde_json::from_value(json!({ "title": "Buy milk" })).unwrap();
        assert_eq!(task.priority, 4);
        assert_eq!(task.status, Status::Todo);
        assert_eq!(task.label_ids, Vec::<Uuid>::new());
    }

    #[test]
    fn task_view_reads_a_postgres_row() {
        let id = Uuid::nil();
        let row = json!({
            "id": id, "workspace_id": id, "project_id": id, "title": "Buy milk",
            "description_md": "", "priority": 1, "start_date": "2026-12-31",
            "start_time": "2026-12-31T09:00:00.123456+00:00", "status": "todo", "reminders": [],
            "assignee_id": id, "label_ids": [id], "position": "80", "created_by": id,
            "created_at": "2026-03-01T08:00:00.123456+00:00",
            "updated_at": "2026-03-01T08:00:00.123456+00:00",
            "out_of_scope_label_ids": [id], "deleted_at": null,
        });
        let view: TaskView = serde_json::from_value(row).unwrap();
        assert_eq!(view.task.start_date, Some(jiff::civil::date(2026, 12, 31)));
        let start: Timestamp = "2026-12-31T09:00:00.123456Z".parse().unwrap();
        assert_eq!(view.task.start_time, Some(start));

        let sent = serde_json::to_value(&view).unwrap();
        assert_eq!(sent["title"], "Buy milk");
        assert_eq!(sent["out_of_scope_label_ids"], json!([id]));
        assert_eq!(serde_json::from_value::<TaskView>(sent).unwrap(), view);
    }
}
