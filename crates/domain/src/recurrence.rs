//! Recurrence rules and the dates that they give, and the moments of reminders.

use std::{fmt, str::FromStr};

use jiff::{
    SignedDuration, Timestamp, ToSpan as _,
    civil::{Date, Weekday},
    tz::TimeZone,
};
use serde::{Deserialize, Serialize};

use crate::{NewTask, Recurrence, Reminder, RuleError, Task, TaskDate};

/// How far to look for the next date. 29 February on a Monday can be 40 years away.
const HORIZON_DAYS: usize = 100 * 366;
/// The hour at which an all-day date counts for a reminder.
const ALL_DAY_HOUR: i8 = 9;
const MOST_REMINDERS: usize = 10;
/// 366 days.
const LONGEST_REMINDER: i32 = 366 * 24 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// The part of the RRULE of RFC 5545 that quick add writes, without a DTSTART. Weeks start on Monday.
/// The text of a rule is always the same for the same rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct RecurrenceRule {
    pub freq: Freq,
    pub interval: i16,
    pub month: Option<i8>,
    /// -1 is the last day of the month.
    pub month_day: Option<i8>,
    /// The position in the month (-1 is the last one, 0 is every one), and the day.
    pub days: Vec<(i8, Weekday)>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("this recurrence rule is not supported: {0}")]
pub struct UnsupportedRule(String);

const WEEKDAYS: [(Weekday, &str); 7] = [
    (Weekday::Monday, "MO"),
    (Weekday::Tuesday, "TU"),
    (Weekday::Wednesday, "WE"),
    (Weekday::Thursday, "TH"),
    (Weekday::Friday, "FR"),
    (Weekday::Saturday, "SA"),
    (Weekday::Sunday, "SU"),
];

impl RecurrenceRule {
    pub fn new(freq: Freq, interval: i16) -> Self {
        Self {
            freq,
            interval,
            month: None,
            month_day: None,
            days: Vec::new(),
        }
    }

    pub fn weekly(interval: i16, mut days: Vec<Weekday>) -> Self {
        days.sort_by_key(|day| day.to_monday_zero_offset());
        days.dedup();
        Self {
            days: days.into_iter().map(|day| (0, day)).collect(),
            ..Self::new(Freq::Weekly, interval)
        }
    }

    pub fn monthly(interval: i16, day: i8) -> Self {
        Self {
            month_day: Some(day),
            ..Self::new(Freq::Monthly, interval)
        }
    }

    pub fn yearly(interval: i16, (month, day): (i8, i8)) -> Self {
        Self {
            month: Some(month),
            month_day: Some(day),
            ..Self::new(Freq::Yearly, interval)
        }
    }

    /// The first date of a new series, on or after `from`.
    pub fn first(&self, from: Date) -> Option<Date> {
        // 29 February can be 8 years away, across 2100.
        from.series(1.day())
            .take(8 * 366 + 1)
            .find(|date| self.matches(*date))
    }

    /// The next date of the series that counts from `anchor`, its DTSTART. It is after `after`.
    pub fn next(&self, anchor: Date, after: Date) -> Option<Date> {
        after
            .tomorrow()
            .ok()?
            .max(anchor)
            .series(1.day())
            .take(HORIZON_DAYS)
            .find(|date| {
                self.in_phase(anchor, *date)
                    && self.fits_anchor(anchor, *date)
                    && self.matches(*date)
            })
    }

    /// Whether INTERVAL takes the day, the week, the month or the year of a date.
    fn in_phase(&self, anchor: Date, date: Date) -> bool {
        let day = |date: Date| i64::from((date - Date::ZERO).get_days());
        let monday = |date: Date| day(date) - i64::from(date.weekday().to_monday_zero_offset());
        let month = |date: Date| i64::from(date.year()) * 12 + i64::from(date.month());
        let passed = match self.freq {
            Freq::Daily => day(date) - day(anchor),
            Freq::Weekly => (monday(date) - monday(anchor)) / 7,
            Freq::Monthly => month(date) - month(anchor),
            Freq::Yearly => i64::from(date.year()) - i64::from(anchor.year()),
        };
        passed % i64::from(self.interval) == 0
    }

    /// What the rule does not say comes from the anchor. RFC 5545 skips a month without the day of
    /// the anchor. People who pay every month expect the last day there, so this takes it.
    fn fits_anchor(&self, anchor: Date, date: Date) -> bool {
        let no_day = self.days.is_empty() && self.month_day.is_none();
        let same_day = || date.day() == anchor.day().min(date.days_in_month());
        match self.freq {
            _ if !no_day => true,
            Freq::Daily => true,
            Freq::Weekly => date.weekday() == anchor.weekday(),
            Freq::Monthly => same_day(),
            Freq::Yearly => same_day() && (self.month.is_some() || date.month() == anchor.month()),
        }
    }

    fn matches(&self, date: Date) -> bool {
        let month_day = match self.month_day {
            Some(-1) => date == date.last_of_month(),
            Some(day) => date.day() == day,
            None => true,
        };
        let on_weekday = |(nth, weekday): &(i8, Weekday)| match nth {
            0 => date.weekday() == *weekday,
            _ => date
                .nth_weekday_of_month(*nth, *weekday)
                .is_ok_and(|nth| nth == date),
        };
        self.month.is_none_or(|month| month == date.month())
            && month_day
            && (self.days.is_empty() || self.days.iter().any(on_weekday))
    }
}

impl fmt::Display for RecurrenceRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let freq = match self.freq {
            Freq::Daily => "DAILY",
            Freq::Weekly => "WEEKLY",
            Freq::Monthly => "MONTHLY",
            Freq::Yearly => "YEARLY",
        };
        write!(f, "FREQ={freq}")?;
        if self.interval > 1 {
            write!(f, ";INTERVAL={}", self.interval)?;
        }
        if let Some(month) = self.month {
            write!(f, ";BYMONTH={month}")?;
        }
        if let Some(day) = self.month_day {
            write!(f, ";BYMONTHDAY={day}")?;
        }
        for (i, (nth, weekday)) in self.days.iter().enumerate() {
            f.write_str(if i == 0 { ";BYDAY=" } else { "," })?;
            if *nth != 0 {
                write!(f, "{nth}")?;
            }
            let (_, name) = WEEKDAYS[usize::from(weekday.to_monday_zero_offset().unsigned_abs())];
            f.write_str(name)?;
        }
        Ok(())
    }
}

/// Reads one number of a rule.
fn number<T: FromStr + PartialOrd>(
    value: &str,
    valid: impl Fn(&T) -> bool,
    refusal: &str,
) -> Result<T, UnsupportedRule> {
    let number = value.parse().ok().filter(valid);
    number.ok_or_else(|| UnsupportedRule(refusal.to_owned()))
}

fn weekday(text: &str) -> Option<(i8, Weekday)> {
    let (nth, name) = text.split_at_checked(text.len().checked_sub(2)?)?;
    let (weekday, _) = WEEKDAYS.into_iter().find(|(_, other)| *other == name)?;
    if nth.is_empty() {
        return Some((0, weekday));
    }
    let nth = nth.parse().ok()?;
    ((-5..=5).contains(&nth) && nth != 0).then_some((nth, weekday))
}

impl FromStr for RecurrenceRule {
    type Err = UnsupportedRule;

    fn from_str(text: &str) -> Result<Self, UnsupportedRule> {
        let refuse = |why: &str| Err(UnsupportedRule(why.to_owned()));
        let text = text.to_ascii_uppercase();
        let mut freq = None;
        let mut rule = Self::new(Freq::Daily, 1);
        let mut seen = Vec::new();
        for part in text.split(';') {
            let Some((key, value)) = part.split_once('=') else {
                return refuse("each part is a name, = and a value");
            };
            if seen.contains(&key) {
                return refuse(&format!("{key} comes twice"));
            }
            seen.push(key);
            match key {
                "FREQ" => {
                    freq = Some(match value {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        _ => return refuse("FREQ is DAILY, WEEKLY, MONTHLY or YEARLY"),
                    });
                }
                "INTERVAL" => {
                    rule.interval =
                        number(value, |n| *n >= 1, "INTERVAL is a number from 1 to 32767")?;
                }
                "BYMONTH" => {
                    rule.month = Some(number(
                        value,
                        |n| (1..=12).contains(n),
                        "BYMONTH is one number from 1 to 12",
                    )?);
                }
                "BYMONTHDAY" => {
                    let valid = |n: &i8| (1..=31).contains(n) || *n == -1;
                    rule.month_day = Some(number(
                        value,
                        valid,
                        "BYMONTHDAY is one day from 1 to 31, or -1",
                    )?);
                }
                "BYDAY" => {
                    let days: Option<Vec<_>> = value.split(',').map(weekday).collect();
                    let Some(mut days) = days else {
                        return refuse("BYDAY has days such as MO, 2TU or -1FR");
                    };
                    days.sort_by_key(|(nth, day)| (*nth, day.to_monday_zero_offset()));
                    days.dedup();
                    rule.days = days;
                }
                _ => {
                    return refuse(
                        "only FREQ, INTERVAL, BYDAY, BYMONTHDAY and BYMONTH can be in a rule",
                    );
                }
            }
        }
        let Some(freq) = freq else {
            return refuse("FREQ is missing");
        };
        rule.freq = freq;
        // Elsewhere RFC 5545 refuses it, or counts in the year.
        let in_month = freq == Freq::Monthly || (freq == Freq::Yearly && rule.month.is_some());
        if !in_month && rule.days.iter().any(|(nth, _)| *nth != 0) {
            return refuse("a position in BYDAY needs MONTHLY, or YEARLY with BYMONTH");
        }
        if freq == Freq::Weekly && rule.month_day.is_some() {
            return refuse("WEEKLY cannot have BYMONTHDAY");
        }
        Ok(rule)
    }
}

impl From<RecurrenceRule> for String {
    fn from(rule: RecurrenceRule) -> Self {
        rule.to_string()
    }
}

impl TryFrom<String> for RecurrenceRule {
    type Error = UnsupportedRule;

    fn try_from(text: String) -> Result<Self, UnsupportedRule> {
        text.parse()
    }
}

impl Recurrence {
    /// The date of an occurrence that the rule gives. When it is gone, the other one takes over.
    fn scheduled(&self, start: Option<Date>, due: Option<Date>) -> Option<Date> {
        match self.drives {
            Some(TaskDate::Due) => due.or(start),
            Some(TaskDate::Start) | None => start.or(due),
        }
    }

    /// Fills in what the client left out.
    fn settle(&mut self, start: Option<Date>, due: Option<Date>) {
        self.drives.get_or_insert(if start.is_some() {
            TaskDate::Start
        } else {
            TaskDate::Due
        });
        self.anchor = self.anchor.or_else(|| self.scheduled(start, due));
    }
}

fn tidy(mut reminders: Vec<Reminder>) -> Vec<Reminder> {
    reminders.sort_unstable();
    reminders.dedup();
    reminders
}

/// A due time reminds by default.
fn default_reminders(due_time: Option<Timestamp>) -> Vec<Reminder> {
    let at_due = Reminder {
        relative_to: TaskDate::Due,
        minutes_before: 0,
    };
    due_time.map(|_| at_due).into_iter().collect()
}

impl NewTask {
    /// Fills in the recurrence and the reminders. The server and the devices both call it.
    pub fn settle(&mut self) {
        if let Some(recurrence) = &mut self.recurrence {
            recurrence.settle(self.start_date, self.due_date);
        }
        let reminders = self.reminders.take();
        self.reminders = Some(reminders.map_or_else(|| default_reminders(self.due_time), tidy));
    }
}

impl Task {
    /// Sets the recurrence and the reminders of a patch, after its dates. `had_due_time` is from
    /// before the patch.
    #[expect(clippy::option_option, reason = "a patch tells null from no change")]
    pub(crate) fn apply_schedule(
        &mut self,
        recurrence: Option<Option<Recurrence>>,
        reminders: Option<Vec<Reminder>>,
        had_due_time: bool,
    ) {
        if let Some(mut recurrence) = recurrence {
            if let Some(recurrence) = &mut recurrence {
                recurrence.settle(self.start_date, self.due_date);
            }
            self.recurrence = recurrence;
        }
        if let Some(reminders) = reminders {
            self.reminders = tidy(reminders);
        } else if !had_due_time && self.reminders.is_empty() {
            self.reminders = default_reminders(self.due_time);
        }
    }

    /// The date and the time that a reminder counts from.
    pub fn date(&self, which: TaskDate) -> (Option<Date>, Option<Timestamp>) {
        match which {
            TaskDate::Due => (self.due_date, self.due_time),
            TaskDate::Start => (self.start_date, self.start_time),
        }
    }

    /// This task with the dates of the next occurrence, or `None` when it does not repeat.
    /// `time_zone` is the one of the assignee. The start and the due date move together, and a time
    /// stays the same on the clock.
    pub fn next_occurrence(&self, closed_at: Timestamp, time_zone: &TimeZone) -> Option<Self> {
        let recurrence = self.recurrence.as_ref()?;
        let scheduled = recurrence.scheduled(self.start_date, self.due_date)?;
        let closed = time_zone.to_datetime(closed_at).date();
        let rule = &recurrence.rule;
        let next = if recurrence.from_completion {
            // An early close of "every! monday" must not give the same Monday again.
            let fixed_day = !rule.days.is_empty() || rule.month_day.is_some();
            let after = if fixed_day {
                scheduled.max(closed)
            } else {
                closed
            };
            // The periods count from a day that nobody knew before. When none of them has the day of
            // the rule, such as the 31st every 12 months from a February, any period will do.
            let any = || {
                RecurrenceRule {
                    interval: 1,
                    ..rule.clone()
                }
                .next(closed, after)
            };
            rule.next(closed, after).or_else(any)
        } else {
            let anchor = recurrence.anchor.unwrap_or(scheduled);
            rule.next(anchor, scheduled.max(closed))
        }?;
        let days = (next - scheduled).get_days();
        // A start that is far before the due date would come before the close each time, and a bot
        // would close one occurrence after the other without end. The time can be on another day than
        // the date, when a person in another time zone set them.
        let start_days = match self.start_date {
            Some(start) if recurrence.from_completion => {
                let time = self
                    .start_time
                    .map(|time| time_zone.to_datetime(time).date());
                let first = time.map_or(start, |time| time.min(start));
                days.max((closed.tomorrow().ok()? - first).get_days())
            }
            _ => days,
        };
        self.moved(start_days, days, time_zone)
    }

    /// This subtask with its dates as far from those of `next` as they are from those of `closed`, the
    /// occurrence that it belongs to.
    pub fn for_occurrence(&self, closed: &Self, next: &Self, time_zone: &TimeZone) -> Option<Self> {
        let day = |task: &Self| task.due_date.or(task.start_date);
        let days = (day(next)? - day(closed)?).get_days();
        self.moved(days, days, time_zone)
    }

    fn moved(&self, start_days: i32, days: i32, time_zone: &TimeZone) -> Option<Self> {
        let date = |date: Option<Date>, days: i32| {
            date.map(|date| date.checked_add(days.days())).transpose()
        };
        // ponytail: a time in the hour that a clock change skips moves one hour later, and stays there.
        // Store the time on the clock in the recurrence when someone needs it.
        let time = |time: Option<Timestamp>, days: i32| {
            time.map(|time| {
                time_zone.to_timestamp(time_zone.to_datetime(time).checked_add(days.days())?)
            })
            .transpose()
        };
        Some(Self {
            start_date: date(self.start_date, start_days).ok()?,
            start_time: time(self.start_time, start_days).ok()?,
            due_date: date(self.due_date, days).ok()?,
            due_time: time(self.due_time, days).ok()?,
            ..self.clone()
        })
    }
}

impl Reminder {
    /// When it fires, for the date that it counts from. An all-day date counts from 9:00.
    pub fn at(
        self,
        date: Option<Date>,
        time: Option<Timestamp>,
        time_zone: &TimeZone,
    ) -> Option<Timestamp> {
        let date = date?;
        let from = match time {
            Some(time) => time,
            None => time_zone
                .to_timestamp(date.at(ALL_DAY_HOUR, 0, 0, 0))
                .ok()?,
        };
        let before = SignedDuration::from_mins(self.minutes_before.into());
        from.checked_sub(before).ok()
    }
}

/// Checks the recurrence and the reminders of a task, after `settle` or `apply`.
pub fn check_schedule(
    start: Option<Date>,
    due: Option<Date>,
    recurrence: Option<&Recurrence>,
    reminders: &[Reminder],
) -> Result<(), RuleError> {
    if let Some(recurrence) = recurrence {
        let scheduled = recurrence
            .scheduled(start, due)
            .ok_or(RuleError::RecurrenceWithoutDate)?;
        let anchor = recurrence.anchor.unwrap_or(scheduled);
        if recurrence.rule.next(anchor, anchor).is_none() {
            return Err(RuleError::RecurrenceNever);
        }
    }
    let valid = |reminder: &Reminder| (0..=LONGEST_REMINDER).contains(&reminder.minutes_before);
    if reminders.len() > MOST_REMINDERS || !reminders.iter().all(valid) {
        return Err(RuleError::Reminders);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::TaskPatch;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn rule(text: &str) -> RecurrenceRule {
        text.parse().unwrap()
    }

    #[test]
    fn rules_give_their_dates() {
        for (text, anchor, dates) in [
            ("FREQ=DAILY", "2026-12-30", "2026-12-31 2027-01-01"),
            (
                "FREQ=DAILY;INTERVAL=3",
                "2026-02-26",
                "2026-03-01 2026-03-04",
            ),
            ("FREQ=WEEKLY", "2026-03-05", "2026-03-12 2026-03-19"),
            (
                "FREQ=WEEKLY;BYDAY=MO,WE,FR",
                "2026-03-04",
                "2026-03-06 2026-03-09 2026-03-11",
            ),
            // The rest of this week, and then the week after the next one.
            (
                "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE,SU",
                "2026-03-04",
                "2026-03-08 2026-03-16 2026-03-18",
            ),
            // A plain rule on a day that a month lacks takes the last day, and comes back.
            (
                "FREQ=MONTHLY",
                "2026-01-31",
                "2026-02-28 2026-03-31 2026-04-30 2026-05-31",
            ),
            (
                "FREQ=MONTHLY;INTERVAL=3",
                "2025-11-30",
                "2026-02-28 2026-05-30",
            ),
            // An explicit day skips the month, as in RFC 5545.
            (
                "FREQ=MONTHLY;BYMONTHDAY=31",
                "2026-01-31",
                "2026-03-31 2026-05-31",
            ),
            (
                "FREQ=MONTHLY;BYMONTHDAY=-1",
                "2026-01-31",
                "2026-02-28 2026-03-31",
            ),
            (
                "FREQ=MONTHLY;BYDAY=2TU",
                "2026-03-10",
                "2026-04-14 2026-05-12",
            ),
            (
                "FREQ=MONTHLY;BYDAY=-1FR",
                "2026-03-27",
                "2026-04-24 2026-05-29",
            ),
            (
                "FREQ=MONTHLY;BYDAY=5MO",
                "2026-03-30",
                "2026-06-29 2026-08-31",
            ),
            ("FREQ=YEARLY", "2024-02-29", "2025-02-28 2026-02-28"),
            (
                "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
                "2096-02-29",
                "2104-02-29",
            ),
            (
                "FREQ=YEARLY;INTERVAL=2;BYMONTH=3;BYMONTHDAY=3",
                "2026-03-03",
                "2028-03-03",
            ),
            (
                "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH",
                "2026-11-26",
                "2027-11-25 2028-11-23",
            ),
        ] {
            let (parsed, anchor) = (rule(text), day(anchor));
            assert_eq!(parsed.to_string(), text);
            let mut last = anchor;
            for date in dates.split(' ') {
                last = parsed.next(anchor, last).unwrap();
                assert_eq!(last, day(date), "{text}");
            }
        }
        // The anchor is a date of the series too, and the phase holds from any date.
        let every_two = rule("FREQ=WEEKLY;INTERVAL=2");
        let anchor = day("2026-03-05");
        assert_eq!(every_two.next(anchor, day("2026-01-01")), Some(anchor));
        for after in ["2026-03-06", "2026-03-12", "2026-03-18"] {
            assert_eq!(every_two.next(anchor, day(after)), Some(day("2026-03-19")));
        }
        assert_eq!(rule("FREQ=DAILY").next(anchor, Date::MAX), None);
    }

    #[test]
    fn a_rule_has_one_text() {
        for (text, canonical) in [
            ("freq=daily;interval=1", "FREQ=DAILY"),
            (
                "BYDAY=FR,MO,MO;FREQ=WEEKLY;INTERVAL=2",
                "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR",
            ),
            (
                "FREQ=MONTHLY;BYDAY=+2TU,-1FR",
                "FREQ=MONTHLY;BYDAY=-1FR,2TU",
            ),
        ] {
            assert_eq!(rule(text).to_string(), canonical);
            let read: RecurrenceRule = serde_json::from_value(json!(text)).unwrap();
            assert_eq!(serde_json::to_value(read).unwrap(), json!(canonical));
        }
    }

    #[test]
    fn other_rules_are_refused() {
        for (text, why) in [
            ("", "a name"),
            ("DAILY", "a name"),
            ("INTERVAL=2", "FREQ is missing"),
            ("FREQ=HOURLY", "DAILY, WEEKLY"),
            ("FREQ=DAILY;FREQ=WEEKLY", "FREQ comes twice"),
            ("FREQ=DAILY;COUNT=3", "only FREQ"),
            ("FREQ=DAILY;UNTIL=20260301", "only FREQ"),
            ("FREQ=WEEKLY;WKST=SU", "only FREQ"),
            ("FREQ=MONTHLY;BYSETPOS=1", "only FREQ"),
            ("RRULE:FREQ=DAILY", "only FREQ"),
            ("FREQ=DAILY;INTERVAL=0", "INTERVAL"),
            ("FREQ=DAILY;INTERVAL=-1", "INTERVAL"),
            ("FREQ=DAILY;INTERVAL=99999", "INTERVAL"),
            ("FREQ=YEARLY;BYMONTH=13", "BYMONTH"),
            ("FREQ=MONTHLY;BYMONTHDAY=0", "BYMONTHDAY"),
            ("FREQ=MONTHLY;BYMONTHDAY=32", "BYMONTHDAY"),
            ("FREQ=MONTHLY;BYMONTHDAY=-2", "BYMONTHDAY"),
            ("FREQ=MONTHLY;BYMONTHDAY=1,15", "one day from 1 to 31"),
            ("FREQ=WEEKLY;BYMONTHDAY=1", "WEEKLY"),
            ("FREQ=WEEKLY;BYDAY=", "BYDAY"),
            ("FREQ=WEEKLY;BYDAY=XX", "BYDAY"),
            ("FREQ=WEEKLY;BYDAY=é", "BYDAY"),
            ("FREQ=MONTHLY;BYDAY=0MO", "BYDAY"),
            ("FREQ=MONTHLY;BYDAY=6MO", "BYDAY"),
            ("FREQ=WEEKLY;BYDAY=2MO", "a position"),
            ("FREQ=YEARLY;BYDAY=2MO", "a position"),
        ] {
            let error = text.parse::<RecurrenceRule>().unwrap_err().to_string();
            assert!(error.contains(why), "{text}: {error}");
        }
    }

    /// A Todo with these fields.
    fn task(fields: serde_json::Value) -> Task {
        let id = uuid::Uuid::nil();
        let mut new: NewTask = serde_json::from_value(fields).unwrap();
        new.settle();
        let row = json!({
            "id": id, "workspace_id": id, "title": new.title, "description_md": "",
            "priority": 4, "status": "todo", "assignee_id": id, "label_ids": [], "position": "V",
            "created_by": id, "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z", "start_date": new.start_date,
            "start_time": new.start_time, "due_date": new.due_date, "due_time": new.due_time,
            "recurrence": new.recurrence, "reminders": new.reminders,
        });
        serde_json::from_value(row).unwrap()
    }

    /// The start and the due date after a close.
    fn next(task: &Task, closed_at: &str, zone: &TimeZone) -> [Option<Date>; 2] {
        let next = task.next_occurrence(at(closed_at), zone).unwrap();
        [next.start_date, next.due_date]
    }

    #[test]
    fn a_late_close_skips_past_dates() {
        let utc = TimeZone::UTC;
        let due = |rule: &str, from_completion: bool| {
            task(
                json!({"title": "a", "due_date": "2026-03-02", "recurrence": {
                    "rule": rule, "from_completion": from_completion,
                }}),
            )
        };
        let daily = due("FREQ=DAILY", false);
        // On time, early, and 3 days late, which gives tomorrow.
        for (closed, expected) in [
            ("2026-03-02T10:00:00Z", "2026-03-03"),
            ("2026-02-27T10:00:00Z", "2026-03-03"),
            ("2026-03-05T10:00:00Z", "2026-03-06"),
        ] {
            assert_eq!(next(&daily, closed, &utc), [None, Some(day(expected))]);
        }
        let weekly = due("FREQ=WEEKLY;BYDAY=MO", false);
        let late = next(&weekly, "2026-03-11T10:00:00Z", &utc);
        assert_eq!(late, [None, Some(day("2026-03-16"))]);
        // "every!" counts from the close date, also when that is early.
        let every = due("FREQ=DAILY;INTERVAL=3", true);
        for (closed, expected) in [
            ("2026-03-05T10:00:00Z", "2026-03-08"),
            ("2026-02-25T10:00:00Z", "2026-02-28"),
        ] {
            assert_eq!(next(&every, closed, &utc), [None, Some(day(expected))]);
        }
        for (rule, due, closed, expected) in [
            // An early close does not give the same day again, and a late one waits for the next.
            (
                "FREQ=WEEKLY;BYDAY=MO",
                "2026-03-09",
                "2026-03-08",
                "2026-03-16",
            ),
            (
                "FREQ=WEEKLY;BYDAY=MO",
                "2026-03-09",
                "2026-03-11",
                "2026-03-16",
            ),
            (
                "FREQ=MONTHLY;BYMONTHDAY=15",
                "2026-03-15",
                "2026-03-14",
                "2026-04-15",
            ),
            // No February has a 31st, and the series goes on all the same.
            (
                "FREQ=MONTHLY;INTERVAL=12;BYMONTHDAY=31",
                "2026-01-31",
                "2026-02-02",
                "2026-03-31",
            ),
        ] {
            let every = task(json!({"title": "a", "due_date": due,
                "recurrence": {"rule": rule, "from_completion": true}}));
            let after = next(&every, &format!("{closed}T10:00:00Z"), &utc);
            assert_eq!(after, [None, Some(day(expected))], "{rule} {closed}");
        }
        // The start never comes before the day after the close.
        let ahead = task(
            json!({"title": "a", "start_date": "2026-02-28", "due_date": "2026-03-02",
            "recurrence": {"rule": "FREQ=DAILY", "from_completion": true, "drives": "due"}}),
        );
        let after = next(&ahead, "2026-03-02T10:00:00Z", &utc);
        assert_eq!(after, [Some(day("2026-03-03")); 2]);
        // Nor does its time, which here is on the day before the date.
        let early = task(json!({"title": "a", "start_date": "2026-03-03",
            "start_time": "2026-03-02T09:00:00Z",
            "recurrence": {"rule": "FREQ=DAILY", "from_completion": true}}));
        let after = early
            .next_occurrence(at("2026-03-02T10:00:00Z"), &utc)
            .unwrap();
        assert_eq!(after.start_time, Some(at("2026-03-03T09:00:00Z")));
        assert_eq!(after.start_date, Some(day("2026-03-04")));
        // The day of the close is the one of the user.
        let paris = TimeZone::fixed(jiff::tz::offset(1));
        let late = next(&daily, "2026-03-04T23:30:00Z", &paris);
        assert_eq!(late, [None, Some(day("2026-03-06"))]);
        assert_eq!(
            task(json!({"title": "a"})).next_occurrence(at("2026-03-05T10:00:00Z"), &utc),
            None
        );
    }

    #[test]
    fn a_postponed_occurrence_does_not_move_the_series() {
        let mut monthly = task(json!({"title": "Pay", "due_date": "2026-01-31",
            "recurrence": {"rule": "FREQ=MONTHLY"}}));
        let postpone = |due| serde_json::from_value::<TaskPatch>(json!({"due_date": due})).unwrap();
        monthly.apply(postpone("2026-02-02"));
        let after = next(&monthly, "2026-02-02T10:00:00Z", &TimeZone::UTC);
        assert_eq!(after, [None, Some(day("2026-02-28"))]);
        // The same rule again counts from the new date.
        let again = json!({"recurrence": {"rule": "FREQ=MONTHLY"}});
        monthly.apply(serde_json::from_value(again).unwrap());
        let after = next(&monthly, "2026-02-02T10:00:00Z", &TimeZone::UTC);
        assert_eq!(after, [None, Some(day("2026-03-02"))]);
    }

    #[test]
    fn both_dates_move_and_times_stay_on_the_clock() {
        // Clocks go forward at 2:00 on 8 March.
        let zone = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let mut weekly = task(json!({
            "title": "a", "start_date": "2026-03-06", "start_time": "2026-03-06T14:00:00Z",
            "due_date": "2026-03-07", "due_time": "2026-03-08T04:30:00Z",
            "recurrence": {"rule": "FREQ=WEEKLY"},
        }));
        let after = weekly
            .next_occurrence(at("2026-03-07T10:00:00Z"), &zone)
            .unwrap();
        assert_eq!(after.date(TaskDate::Start).0, Some(day("2026-03-13")));
        assert_eq!(after.start_time, Some(at("2026-03-13T13:00:00Z")));
        assert_eq!(after.date(TaskDate::Due).0, Some(day("2026-03-14")));
        assert_eq!(after.due_time, Some(at("2026-03-15T03:30:00Z")));

        // The start leads here, and still does not when it comes later to "due every Monday".
        let drives = |task: &Task| task.recurrence.as_ref().unwrap().drives;
        assert_eq!(drives(&weekly), Some(TaskDate::Start));
        weekly = task(json!({"title": "a", "due_date": "2026-03-02",
            "recurrence": {"rule": "FREQ=WEEKLY;BYDAY=MO"}}));
        let start = json!({"start_date": "2026-02-27"});
        weekly.apply(serde_json::from_value(start).unwrap());
        assert_eq!(drives(&weekly), Some(TaskDate::Due));
        let after = next(&weekly, "2026-03-02T10:00:00Z", &TimeZone::UTC);
        assert_eq!(after, [Some(day("2026-03-06")), Some(day("2026-03-09"))]);
        // Without the due date, the start takes over.
        weekly.apply(serde_json::from_value(json!({"due_date": null})).unwrap());
        let after = next(&weekly, "2026-03-02T10:00:00Z", &TimeZone::UTC);
        assert_eq!(after, [Some(day("2026-03-09")), None]);
    }

    #[test]
    fn a_due_time_reminds_by_default() {
        let at_due = json!([{"relative_to": "due", "minutes_before": 0}]);
        let reminders = |task: &Task| serde_json::to_value(&task.reminders).unwrap();
        let timed = json!({"due_date": "2026-03-02", "due_time": "2026-03-02T10:00:00Z"});
        let new = |extra: serde_json::Value| {
            let mut fields = timed.clone();
            fields["title"] = json!("a");
            if let Some(extra) = extra.as_object() {
                fields.as_object_mut().unwrap().extend(extra.clone());
            }
            task(fields)
        };
        assert_eq!(reminders(&new(json!({}))), at_due);
        assert_eq!(reminders(&new(json!({"reminders": []}))), json!([]));
        let (hour, start) = (
            json!({"relative_to": "due", "minutes_before": 60}),
            json!({"relative_to": "start", "minutes_before": 0}),
        );
        let two = new(json!({"reminders": [start, hour, hour]}));
        assert_eq!(reminders(&two), json!([hour, start]));

        let mut all_day = task(json!({"title": "a", "due_date": "2026-03-02"}));
        assert_eq!(reminders(&all_day), json!([]));
        let apply = |task: &mut Task, patch| task.apply(serde_json::from_value(patch).unwrap());
        apply(&mut all_day, timed);
        assert_eq!(reminders(&all_day), at_due);
        // Someone who takes it away does not get it back with a later time.
        apply(&mut all_day, json!({"reminders": []}));
        apply(&mut all_day, json!({"due_time": "2026-03-02T11:00:00Z"}));
        assert_eq!(reminders(&all_day), json!([]));
    }

    #[test]
    fn reminders_count_back_from_a_date() {
        let zone = TimeZone::fixed(jiff::tz::offset(2));
        let hour = Reminder {
            relative_to: TaskDate::Due,
            minutes_before: 60,
        };
        let date = Some(day("2026-03-02"));
        let time = Some(at("2026-03-02T15:00:00Z"));
        assert_eq!(hour.at(date, time, &zone), Some(at("2026-03-02T14:00:00Z")));
        // 9:00, two hours ahead of UTC.
        assert_eq!(hour.at(date, None, &zone), Some(at("2026-03-02T06:00:00Z")));
        assert_eq!(hour.at(None, None, &zone), None);
    }

    #[test]
    fn a_schedule_has_rules() {
        let date = Some(day("2026-02-10"));
        let recurrence = |text: &str| Recurrence {
            rule: rule(text),
            from_completion: false,
            drives: None,
            anchor: None,
        };
        let check = |due, text: &str| check_schedule(None, due, Some(&recurrence(text)), &[]);
        assert_eq!(check(date, "FREQ=DAILY"), Ok(()));
        assert_eq!(
            check(None, "FREQ=DAILY"),
            Err(RuleError::RecurrenceWithoutDate)
        );
        for never in [
            "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30",
            "FREQ=MONTHLY;INTERVAL=12;BYMONTHDAY=31",
            "FREQ=YEARLY;INTERVAL=30000",
        ] {
            assert_eq!(check(date, never), Err(RuleError::RecurrenceNever));
        }
        let reminder = |minutes_before| Reminder {
            relative_to: TaskDate::Due,
            minutes_before,
        };
        let check = |reminders: &[Reminder]| check_schedule(None, None, None, reminders);
        let ten: Vec<_> = (0..10).map(reminder).collect();
        assert_eq!(check(&ten), Ok(()));
        assert_eq!(check(&[reminder(LONGEST_REMINDER)]), Ok(()));
        let eleven: Vec<_> = (0..11).map(reminder).collect();
        for bad in [
            &eleven[..],
            &[reminder(-1)],
            &[reminder(LONGEST_REMINDER + 1)],
        ] {
            assert_eq!(check(bad), Err(RuleError::Reminders));
        }
    }
}
