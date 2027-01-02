//! The rules that do not need a database.

use std::collections::{BTreeSet, HashMap, HashSet};

use jiff::{Timestamp, civil::Date};
use uuid::Uuid;

use crate::{CloseKind, CloseReason, Run, RunState, Status, Task, TaskPatch};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RuleError {
    #[error("a task cannot go from {} to {}", from.as_str(), to.as_str())]
    Transition { from: Status, to: Status },
    #[error("a done or cancelled task needs a close reason")]
    CloseReasonMissing,
    #[error("only a done or cancelled task can have a close reason")]
    CloseReasonOnOpenTask,
    #[error("the close reason {} needs the other task", .0.as_str())]
    OtherTaskMissing(CloseKind),
    #[error("the close reason {} does not take another task", .0.as_str())]
    OtherTaskUnexpected(CloseKind),
    #[error("a recurring task needs a start date or a due date")]
    RecurrenceWithoutDate,
    #[error("this recurrence gives no date in the next 100 years")]
    RecurrenceNever,
    #[error("a task has at most 10 reminders, each at most 366 days before its date")]
    Reminders,
}

impl RuleError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Transition { .. } => "invalid_transition",
            Self::CloseReasonMissing => "close_reason_required",
            Self::CloseReasonOnOpenTask => "close_reason_on_open_task",
            Self::OtherTaskMissing(_) => "other_task_required",
            Self::OtherTaskUnexpected(_) => "other_task_unexpected",
            Self::RecurrenceWithoutDate => "recurrence_needs_date",
            Self::RecurrenceNever => "recurrence_never",
            Self::Reminders => "invalid_reminders",
        }
    }
}

impl Status {
    pub fn is_closed(self) -> bool {
        matches!(self, Self::Cancelled | Self::Done)
    }

    pub fn can_become(self, next: Self) -> bool {
        match self {
            Self::Draft => next != Self::Error,
            Self::Todo | Self::InProgress | Self::Error => true,
            Self::Cancelled | Self::Done => {
                next == self || matches!(next, Self::Draft | Self::Todo)
            }
        }
    }
}

impl CloseKind {
    pub fn needs_other_task(self) -> bool {
        matches!(self, Self::Duplicate | Self::Superseded)
    }
}

impl Task {
    /// Sets the fields that need no look at other rows. Reopening clears the close reason.
    pub fn apply(&mut self, patch: TaskPatch) {
        let had_due_time = self.due_time.is_some();
        macro_rules! set {
            ($($field:ident),*) => {$(
                if let Some(value) = patch.$field {
                    self.$field = value;
                }
            )*};
        }
        set!(
            title,
            description_md,
            priority,
            start_date,
            start_time,
            due_date,
            due_time,
            status,
            assignee_id,
            delegate_id
        );
        if patch.close_reason.is_some() || !self.status.is_closed() {
            self.close_reason = patch.close_reason;
        }
        self.apply_schedule(patch.recurrence, patch.reminders, had_due_time);
    }
}

pub fn check_transition(from: Status, to: Status) -> Result<(), RuleError> {
    if from.can_become(to) {
        Ok(())
    } else {
        Err(RuleError::Transition { from, to })
    }
}

/// A task has a close reason exactly when it is closed.
pub fn check_close(status: Status, reason: Option<&CloseReason>) -> Result<(), RuleError> {
    match (status.is_closed(), reason) {
        (false, None) => Ok(()),
        (false, Some(_)) => Err(RuleError::CloseReasonOnOpenTask),
        (true, None) => Err(RuleError::CloseReasonMissing),
        (true, Some(reason)) => match (reason.kind.needs_other_task(), reason.other_task_id) {
            (true, None) => Err(RuleError::OtherTaskMissing(reason.kind)),
            (false, Some(_)) => Err(RuleError::OtherTaskUnexpected(reason.kind)),
            _ => Ok(()),
        },
    }
}

/// `project_path` is the task's project and all its ancestors. An empty scope applies everywhere.
pub fn label_applies(scope: &[Uuid], project_path: &[Uuid]) -> bool {
    scope.is_empty() || project_path.iter().any(|id| scope.contains(id))
}

/// The labels of a task that do not apply where it is. `scopes` has the projects of each label that
/// has a scope, and `path` is as in `label_applies`.
#[expect(clippy::implicit_hasher, reason = "every caller has the default one")]
pub fn out_of_scope_labels(
    label_ids: &[Uuid],
    scopes: &HashMap<Uuid, Vec<Uuid>>,
    path: &[Uuid],
) -> Vec<Uuid> {
    let applies = |label| label_applies(scopes.get(label).map_or(&[], Vec::as_slice), path);
    let out_of_scope = label_ids.iter().filter(|label| !applies(label));
    out_of_scope.copied().collect()
}

/// The caller gives `today`, because it depends on the user's time zone.
pub fn bot_eligible(
    delegate: Option<Uuid>,
    status: Status,
    start_date: Option<Date>,
    start_time: Option<Timestamp>,
    today: Date,
    now: Timestamp,
    predecessors: &[Status],
) -> bool {
    let started = match (start_date, start_time) {
        (None, _) => true,
        (Some(_), Some(time)) => time <= now,
        (Some(date), None) => date <= today,
    };
    delegate.is_some()
        && status == Status::Todo
        && started
        && predecessors.iter().all(|status| status.is_closed())
}

/// Where an open run goes after its task changed. `status` is `None` when the task is deleted or has
/// another delegate, and `eligible` is the answer of `bot_eligible`.
pub fn run_follows(run: &Run, status: Option<Status>, eligible: bool) -> RunState {
    let acknowledged = run.acknowledged_at.is_some();
    match status {
        None | Some(Status::Draft) => RunState::Cancelled,
        Some(Status::Done | Status::Cancelled) => RunState::Done,
        Some(Status::Error) => RunState::Error,
        // A person starts the task over, so another run follows.
        Some(Status::Todo) if run.started_at.is_some() => RunState::Cancelled,
        // The bot has not taken it yet, so a person can still hold it back or start it themselves.
        Some(Status::Todo | Status::InProgress) if !acknowledged && !eligible => {
            RunState::Cancelled
        }
        Some(Status::InProgress) if run.state == RunState::Acknowledged => RunState::Active,
        Some(Status::Todo | Status::InProgress) => run.state,
    }
}

/// Whether a follow-up moves to Todo when one of its predecessors closes.
/// Call it only when a predecessor closes. With no predecessors it returns true for a Draft,
/// so a call after a removal would start the task.
pub fn follow_up_starts(follow_up: Status, predecessors: &[Status]) -> bool {
    follow_up == Status::Draft && predecessors.iter().all(|status| status.is_closed())
}

/// Whether the new edge `from -> to` closes a loop. `next` lists where the existing edges of
/// a node lead: its parent in a tree, its follow-ups in a link graph.
pub fn creates_cycle<I: IntoIterator<Item = Uuid>>(
    from: Uuid,
    to: Uuid,
    next: impl Fn(Uuid) -> I,
) -> bool {
    let mut seen = HashSet::new();
    let mut pending = vec![to];
    while let Some(node) = pending.pop() {
        if node == from {
            return true;
        }
        if seen.insert(node) {
            pending.extend(next(node));
        }
    }
    false
}

/// The attachments that a Markdown text names, as `dorure://attachment/<id>`.
pub fn attachment_ids(markdown: &str) -> BTreeSet<Uuid> {
    let after = markdown.split("dorure://attachment/").skip(1);
    after
        .filter_map(|rest| Uuid::try_parse(rest.get(..36)?).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::{ToSpan, civil::date};

    use super::*;
    use Status::{Cancelled, Done, Draft, Error, InProgress, Todo};

    const STATUSES: [Status; 6] = [Draft, Todo, InProgress, Error, Cancelled, Done];

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn transitions() {
        // Rows are the current status and columns the next one, both in STATUSES order.
        let allowed = [
            [true, true, true, false, true, true],
            [true, true, true, true, true, true],
            [true, true, true, true, true, true],
            [true, true, true, true, true, true],
            [true, true, false, false, true, false],
            [true, true, false, false, false, true],
        ];
        for (from, row) in STATUSES.into_iter().zip(allowed) {
            for (to, allowed) in STATUSES.into_iter().zip(row) {
                let expected = if allowed {
                    Ok(())
                } else {
                    Err(RuleError::Transition { from, to })
                };
                assert_eq!(check_transition(from, to), expected);
            }
        }
    }

    #[test]
    fn closing_needs_a_reason() {
        let reason = |kind, other_task_id| CloseReason {
            kind,
            url: None,
            note: None,
            other_task_id,
        };
        let completed = reason(CloseKind::Completed, None);
        for status in [Draft, Todo, InProgress, Error] {
            assert_eq!(check_close(status, None), Ok(()));
            assert_eq!(
                check_close(status, Some(&completed)),
                Err(RuleError::CloseReasonOnOpenTask)
            );
        }
        for status in [Done, Cancelled] {
            assert_eq!(
                check_close(status, None),
                Err(RuleError::CloseReasonMissing)
            );
            for kind in [CloseKind::Duplicate, CloseKind::Superseded] {
                assert_eq!(
                    check_close(status, Some(&reason(kind, Some(id(1))))),
                    Ok(())
                );
                assert_eq!(
                    check_close(status, Some(&reason(kind, None))),
                    Err(RuleError::OtherTaskMissing(kind))
                );
            }
            for kind in [
                CloseKind::Completed,
                CloseKind::MergedPr,
                CloseKind::WontDo,
                CloseKind::Failed,
            ] {
                assert_eq!(check_close(status, Some(&reason(kind, None))), Ok(()));
                assert_eq!(
                    check_close(status, Some(&reason(kind, Some(id(1))))),
                    Err(RuleError::OtherTaskUnexpected(kind))
                );
            }
        }
    }

    #[test]
    fn label_scope() {
        let (root, project, child, sibling) = (id(1), id(2), id(3), id(4));
        let path = [project, root];
        assert!(label_applies(&[], &path));
        assert!(label_applies(&[project], &path));
        assert!(label_applies(&[sibling, root], &path));
        assert!(!label_applies(&[sibling], &path));
        assert!(!label_applies(&[child], &path));
    }

    #[test]
    fn bot_rule() {
        let bot = Some(id(1));
        let today = date(2026, 3, 1);
        let tomorrow = today + 1.day();
        let now = "2026-03-01T12:00:00Z".parse::<Timestamp>().unwrap();
        let hour = 1.hour();
        let eligible = |delegate, status, start_date, start_time, predecessors: &[Status]| {
            bot_eligible(
                delegate,
                status,
                start_date,
                start_time,
                today,
                now,
                predecessors,
            )
        };

        assert!(eligible(bot, Todo, None, None, &[]));
        assert!(!eligible(None, Todo, None, None, &[]));
        for status in [Draft, InProgress, Error, Cancelled, Done] {
            assert!(!eligible(bot, status, None, None, &[]));
        }

        assert!(eligible(bot, Todo, Some(today), None, &[]));
        assert!(!eligible(bot, Todo, Some(tomorrow), None, &[]));
        assert!(eligible(bot, Todo, Some(today), Some(now - hour), &[]));
        assert!(eligible(bot, Todo, Some(today), Some(now), &[]));
        assert!(!eligible(bot, Todo, Some(today), Some(now + hour), &[]));

        // A set time wins over the date, whichever of the two is later.
        let yesterday = today - 1.day();
        assert!(eligible(bot, Todo, Some(tomorrow), Some(now - hour), &[]));
        assert!(!eligible(bot, Todo, Some(yesterday), Some(now + hour), &[]));

        assert!(eligible(bot, Todo, None, None, &[Done, Cancelled]));
        assert!(!eligible(bot, Todo, None, None, &[Done, InProgress]));
    }

    #[test]
    fn runs_follow_their_task() {
        use RunState::{Acknowledged, Active, AwaitingInput, Delivered, Pending};
        let run = |state, acknowledged, started| {
            let time = |set: bool| set.then_some(Timestamp::UNIX_EPOCH);
            Run {
                id: id(1),
                workspace_id: id(2),
                task_id: id(3),
                bot_id: id(4),
                state,
                error: None,
                question_comment_id: None,
                choices: Vec::new(),
                answer_comment_id: None,
                created_at: Timestamp::UNIX_EPOCH,
                dispatched_at: None,
                delivered_at: None,
                ack_by: None,
                acknowledged_at: time(acknowledged),
                started_at: time(started),
                ended_at: None,
            }
        };
        let fresh = [run(Pending, false, false), run(Delivered, false, false)];
        let acknowledged = run(Acknowledged, true, false);
        let started = [
            run(Active, true, true),
            run(AwaitingInput, true, true),
            // After an answer.
            run(Pending, true, true),
            run(Delivered, true, true),
        ];
        for run in fresh.iter().chain([&acknowledged]).chain(&started) {
            for (status, state) in [
                (None, RunState::Cancelled),
                (Some(Draft), RunState::Cancelled),
                (Some(Done), RunState::Done),
                (Some(Cancelled), RunState::Done),
                (Some(Error), RunState::Error),
            ] {
                assert_eq!(run_follows(run, status, false), state, "{run:?} {status:?}");
            }
        }
        for run in &fresh {
            assert_eq!(run_follows(run, Some(Todo), true), run.state);
            assert_eq!(run_follows(run, Some(Todo), false), RunState::Cancelled);
            let taken = run_follows(run, Some(InProgress), false);
            assert_eq!(taken, RunState::Cancelled);
        }
        for eligible in [true, false] {
            assert_eq!(
                run_follows(&acknowledged, Some(Todo), eligible),
                Acknowledged
            );
        }
        assert_eq!(run_follows(&acknowledged, Some(InProgress), false), Active);
        for run in &started {
            assert_eq!(run_follows(run, Some(InProgress), false), run.state);
            assert_eq!(run_follows(run, Some(Todo), true), RunState::Cancelled);
        }
    }

    #[test]
    fn follow_ups() {
        assert!(follow_up_starts(Draft, &[Done, Cancelled]));
        assert!(!follow_up_starts(Draft, &[Done, Todo]));
        for status in [Todo, InProgress, Error, Cancelled, Done] {
            assert!(!follow_up_starts(status, &[Done]));
        }
    }

    #[test]
    fn cycles() {
        // 1 > 2 > 3 > 4, 5 beside 2, and 8 and 9 already in a loop.
        let parent = |node: Uuid| match node.as_u128() {
            2 | 5 => Some(id(1)),
            3 => Some(id(2)),
            4 => Some(id(3)),
            8 => Some(id(9)),
            9 => Some(id(8)),
            _ => None,
        };
        assert!(creates_cycle(id(2), id(2), parent));
        assert!(creates_cycle(id(2), id(3), parent));
        assert!(creates_cycle(id(2), id(4), parent));
        assert!(!creates_cycle(id(2), id(5), parent));
        assert!(!creates_cycle(id(2), id(1), parent));
        assert!(!creates_cycle(id(2), id(8), parent));

        // A link graph can branch: 1 -> 2, 1 -> 3, 3 -> 4.
        let follow_ups = |node: Uuid| match node.as_u128() {
            1 => vec![id(2), id(3)],
            3 => vec![id(4)],
            _ => vec![],
        };
        assert!(creates_cycle(id(4), id(1), follow_ups));
        assert!(!creates_cycle(id(2), id(4), follow_ups));
    }

    #[test]
    fn attachment_references() {
        let [a, b] = [id(1), id(0xab)];
        let text = format!(
            "![a](dorure://attachment/{a}) and again dorure://attachment/{a}, \
             [bad](dorure://attachment/123) dorure://attachment/{b}"
        );
        assert_eq!(attachment_ids(&text), BTreeSet::from([a, b]));
        for text in [
            format!("no reference to {a}"),
            format!("dorure://attachment/é{a}"),
            // The 36th byte is inside a character.
            format!("dorure://attachment/{}é", "0".repeat(35)),
        ] {
            assert_eq!(attachment_ids(&text), BTreeSet::new(), "{text}");
        }
    }
}
