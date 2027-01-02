//! What travels between a device and the sync endpoints, and the clock that orders it.

use std::{fmt, str::FromStr};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
#[cfg(feature = "openapi")]
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    Bot, Comment, CommentPatch, EntityKind, Label, LabelPatch, Member, NewComment, NewLabel,
    NewLink, NewProject, NewTask, Project, ProjectPatch, Task, TaskLink, TaskPatch, Workspace,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("expected 16 lowercase hex digits, and for a full clock a hyphen and a uuid")]
pub struct InvalidClock;

/// The time of a hybrid logical clock: unix milliseconds in the high 48 bits, then a counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
#[cfg_attr(feature = "openapi", derive(ToSchema), schema(value_type = String))]
pub struct HlcTime(pub u64);

impl HlcTime {
    /// When a device made a change, for the times that the server sets later.
    pub fn moment(self) -> Timestamp {
        let millis = i64::try_from(self.0 >> 16).unwrap_or(i64::MAX);
        Timestamp::from_millisecond(millis).unwrap_or(Timestamp::MAX)
    }
}

impl fmt::Display for HlcTime {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl FromStr for HlcTime {
    type Err = InvalidClock;

    fn from_str(text: &str) -> Result<Self, InvalidClock> {
        u64::from_str_radix(text, 16)
            .map(Self)
            .ok()
            // The parser also takes capitals, a sign and fewer digits, which would not sort.
            .filter(|time| time.to_string() == text)
            .ok_or(InvalidClock)
    }
}

/// A hybrid logical clock. Its text sorts like the clock itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Hlc {
    /// As in `HlcTime`.
    pub time: u64,
    /// The client that made the change. It settles a tie.
    pub node: Uuid,
}

impl Hlc {
    /// The time of the next change on a device whose last one was at `last`. A full counter carries
    /// into the milliseconds.
    pub fn tick(last: u64, now: Timestamp) -> u64 {
        let now = u64::try_from(now.as_millisecond()).unwrap_or_default() << 16;
        last.saturating_add(1).max(now)
    }
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}-{}", HlcTime(self.time), self.node)
    }
}

impl FromStr for Hlc {
    type Err = InvalidClock;

    fn from_str(text: &str) -> Result<Self, InvalidClock> {
        let (time, node) = text.split_once('-').ok_or(InvalidClock)?;
        let HlcTime(time) = time.parse()?;
        let node = node.parse().map_err(|_| InvalidClock)?;
        Some(Self { time, node })
            .filter(|clock| clock.to_string() == text)
            .ok_or(InvalidClock)
    }
}

macro_rules! text {
    ($($type:ident),*) => {$(
        impl From<$type> for String {
            fn from(value: $type) -> Self {
                value.to_string()
            }
        }

        impl TryFrom<String> for $type {
            type Error = InvalidClock;

            fn try_from(text: String) -> Result<Self, InvalidClock> {
                text.parse()
            }
        }
    )*};
}
text!(HlcTime, Hlc);

/// The clock of a field. Fields that only make sense together share one.
pub fn clock_of(field: &str) -> &str {
    match field {
        "start_date" | "start_time" => "start",
        "due_date" | "due_time" => "due",
        "status" | "close_reason" => "status",
        "project_id" | "parent_task_id" | "parent_id" => "parent",
        _ => field,
    }
}

/// One write of a device. The device makes the ids.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub enum Command {
    CreateProject {
        id: Uuid,
        fields: NewProject,
    },
    UpdateProject {
        id: Uuid,
        fields: ProjectPatch,
    },
    DeleteProject {
        id: Uuid,
    },
    CreateTask {
        id: Uuid,
        fields: NewTask,
    },
    UpdateTask {
        id: Uuid,
        fields: TaskPatch,
    },
    DeleteTask {
        id: Uuid,
    },
    CreateLabel {
        id: Uuid,
        fields: NewLabel,
    },
    UpdateLabel {
        id: Uuid,
        fields: LabelPatch,
    },
    DeleteLabel {
        id: Uuid,
    },
    /// `task_id` is the source of the link.
    CreateLink {
        id: Uuid,
        task_id: Uuid,
        fields: NewLink,
    },
    /// Names the link by what it joins, because the server can hold it under another id.
    DeleteLink {
        task_id: Uuid,
        fields: NewLink,
    },
    CreateComment {
        id: Uuid,
        task_id: Uuid,
        fields: NewComment,
    },
    UpdateComment {
        id: Uuid,
        fields: CommentPatch,
    },
    DeleteComment {
        id: Uuid,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Operation {
    /// A repeated id does nothing and gets the first answer again.
    pub id: Uuid,
    pub workspace_id: Uuid,
    /// When the device made the change: 16 hex digits.
    pub time: HlcTime,
    pub command: Command,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Push {
    /// The node of the clock of every operation.
    pub client_id: Uuid,
    pub operations: Vec<Operation>,
}

/// One result per operation, in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Pushed {
    pub results: Vec<PushResult>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct PushResult {
    pub id: Uuid,
    /// Null when the operation is settled.
    pub rejection: Option<Rejection>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Rejection {
    /// Stable, for programs.
    pub code: String,
    /// For people. It can change.
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Pulled {
    /// Opaque. The next pull sends it.
    pub cursor: String,
    /// The clock of the server: 16 hex digits.
    pub time: HlcTime,
    /// The workspaces that changed.
    pub workspaces: Vec<WorkspaceChanges>,
    /// The workspaces of the cursor that the caller can no longer read.
    pub removed_workspace_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct WorkspaceChanges {
    pub workspace: Workspace,
    /// The caller in this workspace.
    pub actor_id: Uuid,
    /// Whether the lists hold every row, so that any other row is gone.
    pub full: bool,
    pub members: Vec<Member>,
    pub bots: Vec<Bot>,
    pub projects: Vec<Project>,
    pub labels: Vec<Label>,
    pub tasks: Vec<Task>,
    pub links: Vec<TaskLink>,
    pub comments: Vec<Comment>,
    pub deleted: Vec<Deleted>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Deleted {
    pub kind: EntityKind,
    pub id: Uuid,
}

/// The only message of the socket: there is something new to pull when the cursor is another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(ToSchema))]
pub struct Notice {
    pub cursor: String,
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_millisecond(millis).unwrap()
    }

    #[test]
    fn hlc_text_sorts_like_the_clock() {
        let times = [0, 1, 0xffff, 0x1_0000, 0x0abc_def0_1234_5678, u64::MAX];
        let nodes = [0, 1, 0xff << 64, u128::MAX].map(Uuid::from_u128);
        let clocks: Vec<Hlc> = times
            .iter()
            .flat_map(|&time| nodes.map(|node| Hlc { time, node }))
            .collect();
        for (i, a) in clocks.iter().enumerate() {
            let text = a.to_string();
            assert_eq!(text.parse(), Ok(*a));
            assert_eq!(serde_json::to_value(a).unwrap(), json!(text));
            assert_eq!(serde_json::from_value::<Hlc>(json!(text)).unwrap(), *a);
            for (j, b) in clocks.iter().enumerate() {
                assert_eq!(a.cmp(b), i.cmp(&j));
                assert_eq!(text.cmp(&b.to_string()), i.cmp(&j));
            }
        }
        let clock = Hlc {
            time: 0xab,
            node: Uuid::from_u128(0xcd),
        };
        let text = "00000000000000ab-00000000-0000-0000-0000-0000000000cd";
        assert_eq!(clock.to_string(), text);
        for bad in [
            "",
            "ab",
            &text[1..],
            &text[..16],
            &text.to_uppercase(),
            &text.replacen('0', "+", 1),
            &text.replace("-0000", "0000"),
        ] {
            assert!(bad.parse::<Hlc>().is_err(), "{bad}");
        }
    }

    #[test]
    fn hlc_time_is_16_hex_digits() {
        let time = HlcTime(0xab);
        assert_eq!(
            serde_json::to_value(time).unwrap(),
            json!("00000000000000ab")
        );
        assert_eq!(
            serde_json::from_value::<HlcTime>(json!("00000000000000ab")).unwrap(),
            time
        );
        for bad in ["ab", "00000000000000AB", "+0000000000000ab", ""] {
            assert!(
                serde_json::from_value::<HlcTime>(json!(bad)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_full_counter_carries_into_the_time() {
        let full = (1_000 << 16) | 0xffff;
        assert_eq!(Hlc::tick(full, at(1_000)), 1_001 << 16);
        assert_eq!(Hlc::tick(u64::MAX, at(1_000)), u64::MAX);
    }

    #[test]
    fn a_clock_never_goes_back() {
        let last = 1_000 << 16;
        assert_eq!(Hlc::tick(last, at(2_000)), 2_000 << 16);
        assert_eq!(Hlc::tick(last, at(1_000)), last + 1);
        assert_eq!(Hlc::tick(last, at(500)), last + 1);
        assert_eq!(Hlc::tick(last, at(-500)), last + 1);
        assert_eq!(Hlc::tick(0, Timestamp::MAX) >> 16, 253_402_207_200_999);
    }

    #[test]
    fn commands_round_trip() {
        let id = Uuid::from_u128(1);
        let project = json!({
            "name": "Home", "parent_id": id, "color": null, "icon": null, "position": "V",
        });
        let task = json!({
            "title": "Buy milk", "project_id": id, "parent_task_id": null,
            "description_md": null, "priority": 1, "start_date": "2026-03-01",
            "start_time": "2026-03-01T08:00:00Z", "due_date": null, "due_time": null,
            "recurrence": {"rule": "FREQ=DAILY", "from_completion": true, "drives": "start",
                "anchor": "2026-03-01"},
            "reminders": [{"relative_to": "start", "minutes_before": 5}],
            "status": "done", "close_reason": {
                "kind": "completed", "url": null, "note": null, "other_task_id": null,
            },
            "assignee_id": null, "delegate_id": null, "label_ids": [id], "position": null,
        });
        let label = json!({"name": "a", "color": null, "prompt": "", "scope_project_ids": []});
        let link = json!({"kind": "next_to_start", "target_task_id": id});
        let comment = json!({"body_md": "Hello"});
        for command in [
            json!({"type": "create_project", "id": id, "fields": project}),
            json!({"type": "update_project", "id": id, "fields": {"color": null, "name": "a"}}),
            json!({"type": "update_project", "id": id, "fields": {}}),
            json!({"type": "delete_project", "id": id}),
            json!({"type": "create_task", "id": id, "fields": task}),
            json!({"type": "update_task", "id": id, "fields": {
                "due_date": null, "start_date": "2026-03-01", "priority": 2, "project_id": null,
            }}),
            json!({"type": "update_task", "id": id, "fields": {}}),
            json!({"type": "delete_task", "id": id}),
            json!({"type": "create_label", "id": id, "fields": label}),
            json!({"type": "update_label", "id": id, "fields": {"color": null}}),
            json!({"type": "delete_label", "id": id}),
            json!({"type": "create_link", "id": id, "task_id": id, "fields": link}),
            json!({"type": "delete_link", "task_id": id, "fields": link}),
            json!({"type": "create_comment", "id": id, "task_id": id, "fields": comment}),
            json!({"type": "update_comment", "id": id, "fields": comment}),
            json!({"type": "delete_comment", "id": id}),
        ] {
            let operation = json!({
                "id": id, "workspace_id": id, "time": "00000000000000ab", "command": command,
            });
            let read: Operation = serde_json::from_value(operation.clone()).unwrap();
            assert_eq!(serde_json::to_value(read).unwrap(), operation);
        }
        let refused = |command: Value| serde_json::from_value::<Command>(command).is_err();
        assert!(refused(json!({"type": "paint_task", "id": id})));
        assert!(refused(
            json!({"type": "delete_task", "id": id, "soft": true})
        ));
        assert!(refused(
            json!({"type": "update_task", "id": id, "fields": {"title": null}})
        ));
    }

    #[test]
    fn clock_groups() {
        for (clock, fields) in [
            ("start", vec!["start_date", "start_time"]),
            ("due", vec!["due_date", "due_time"]),
            ("status", vec!["status", "close_reason"]),
            ("parent", vec!["project_id", "parent_task_id", "parent_id"]),
            ("title", vec!["title"]),
            ("position", vec!["position"]),
        ] {
            for field in fields {
                assert_eq!(clock_of(field), clock);
            }
        }
    }
}
