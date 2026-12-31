//! Recurrence phrases, and the RRULE that they mean.

use std::fmt;

use jiff::{
    ToSpan as _,
    civil::{Date, Time, Weekday},
};

use super::{
    dates::{Short, Unit, count, day_number, month_day, period, read_time, unit, weekday},
    words::Cursor,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rule {
    freq: Freq,
    interval: i16,
    month: Option<i8>,
    /// -1 is the last day of the month.
    month_day: Option<i8>,
    /// The position in the month (-1 is the last one, 0 is every one), and the day.
    days: Vec<(i8, Weekday)>,
}

impl Rule {
    fn new(freq: Freq, interval: i16) -> Self {
        Self {
            freq,
            interval,
            month: None,
            month_day: None,
            days: Vec::new(),
        }
    }

    fn weekly(interval: i16, mut days: Vec<Weekday>) -> Self {
        days.sort_by_key(|day| day.to_monday_zero_offset());
        days.dedup();
        Self {
            days: days.into_iter().map(|day| (0, day)).collect(),
            ..Self::new(Freq::Weekly, interval)
        }
    }

    fn monthly(interval: i16, day: i8) -> Self {
        Self {
            month_day: Some(day),
            ..Self::new(Freq::Monthly, interval)
        }
    }

    fn yearly(interval: i16, (month, day): (i8, i8)) -> Self {
        Self {
            month: Some(month),
            month_day: Some(day),
            ..Self::new(Freq::Yearly, interval)
        }
    }

    /// The first date of the series on or after `from`.
    pub fn first(&self, from: Date) -> Option<Date> {
        // 29 February can be 8 years away, across 2100.
        from.series(1.day())
            .take(8 * 366 + 1)
            .find(|date| self.matches(*date))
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

/// The RRULE value of RFC 5545, without a DTSTART.
impl fmt::Display for Rule {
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
            f.write_str(match weekday {
                Weekday::Monday => "MO",
                Weekday::Tuesday => "TU",
                Weekday::Wednesday => "WE",
                Weekday::Thursday => "TH",
                Weekday::Friday => "FR",
                Weekday::Saturday => "SA",
                Weekday::Sunday => "SU",
            })?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Repeat {
    pub rule: Rule,
    pub from_completion: bool,
    /// "every morning" also sets a time.
    pub time: Option<Time>,
}

pub(super) fn repeat(c: &mut Cursor) -> Option<Repeat> {
    c.attempt(every)
        .or_else(|| c.attempt(day_then_every))
        .or_else(|| c.attempt(one_in_n).map(schedule))
        .or_else(|| c.attempt(day_of_each_month).map(schedule))
}

fn schedule(rule: Rule) -> Repeat {
    Repeat {
        rule,
        from_completion: false,
        time: None,
    }
}

/// "every 2 weeks", "tous les lundis".
fn every(c: &mut Cursor) -> Option<Repeat> {
    let short = if c.any(&["every", "each"]) {
        Short::English
    } else if c.any(&["tous les", "toutes les"]) {
        Short::French
    } else if c.any(&["chaque"]) {
        // "chaque jeu" is "each game".
        Short::Never
    } else {
        return None;
    };
    let from_completion = c.mark("!");

    if let Some(time) = c.attempt(|c| period(c.next()?)) {
        return Some(Repeat {
            rule: Rule::new(Freq::Daily, 1),
            from_completion,
            time: Some(time),
        });
    }
    let rule = c
        .attempt(|c| month_day(c).map(|date| Rule::yearly(1, date)))
        .or_else(|| c.attempt(day_in_month))
        .or_else(|| c.attempt(|c| interval(c, short)))?;
    Some(Repeat {
        rule,
        from_completion,
        time: None,
    })
}

/// "monday every 2 weeks", "monday 9am every week", "le 3 mars tous les ans".
fn day_then_every(c: &mut Cursor) -> Option<Repeat> {
    c.any(&["on the", "on", "the", "le"]);
    let date = c.attempt(month_day);
    let day = match date {
        Some(_) => None,
        None => Some(weekday(c.next()?, Short::Never)?),
    };
    let time = read_time(c, true, |_| false).map(|(time, _)| time);
    let mut repeat = every(c)?;
    let n = repeat.rule.interval;
    let bare = |freq| repeat.rule == Rule::new(freq, n) && repeat.time.is_none();
    repeat.rule = match (date, day) {
        (Some(date), _) if bare(Freq::Yearly) => Rule::yearly(n, date),
        (_, Some(day)) if bare(Freq::Weekly) => Rule::weekly(n, vec![day]),
        _ => return None,
    };
    repeat.time = time;
    Some(repeat)
}

/// "first monday", "last day of the month", "15th", "15 du mois".
fn day_in_month(c: &mut Cursor) -> Option<Rule> {
    let of_month = [
        "of the month",
        "of each month",
        "of every month",
        "every month",
        "du mois",
        "de chaque mois",
        "chaque mois",
        "tous les mois",
    ];
    let word = c.next()?;
    // "2emes mardis"
    let number = day_number(word).or_else(|| day_number(word.strip_suffix('s')?));
    let position = match word {
        "last" | "dernier" | "derniers" => Some(-1),
        "first" | "premier" | "premiers" => Some(1),
        "second" | "deuxieme" | "deuxiemes" => Some(2),
        "third" | "troisieme" | "troisiemes" => Some(3),
        "fourth" | "quatrieme" | "quatriemes" => Some(4),
        "fifth" | "cinquieme" | "cinquiemes" => Some(5),
        // "2nd", "2e"
        _ => number
            .filter(|(n, ordinal)| *ordinal && *n <= 5)
            .map(|(n, _)| n),
    };
    if let Some(position) = position
        && let Some(weekday) = c.attempt(|c| plural_weekday(c.next()?, Short::Never))
    {
        c.any(&of_month);
        return Some(Rule {
            days: vec![(position, weekday)],
            ..Rule::new(Freq::Monthly, 1)
        });
    }
    let (day, ordinal) = number.or(position.map(|day| (day, false)))?;
    let named_day = c.any(&["day", "jour", "jours"]);
    let explicit = c.any(&of_month);
    if named_day {
        // "every 2nd day" is an interval.
        return (explicit || day == -1).then(|| Rule::monthly(1, day));
    }
    let interval = c.peek().and_then(unit).is_some();
    (explicit || (ordinal && !interval)).then(|| Rule::monthly(1, day))
}

/// "2 weeks on monday", "other day", "weekday", "mon, wed and fri".
fn interval(c: &mut Cursor, short: Short) -> Option<Rule> {
    let n = c
        .attempt(|c| match c.next()? {
            "other" => Some(2),
            // "every second day". "every second monday" is a day in the month.
            "second" => c.peek().and_then(unit).map(|_| 2),
            "third" => c.peek().and_then(unit).map(|_| 3),
            word => count(word).or_else(|| day_number(word).map(|(n, _)| n.into())),
        })
        .unwrap_or(1);
    if n == 1 {
        use Weekday::{Friday, Monday, Thursday, Tuesday, Wednesday};
        if c.any(&[
            "weekday",
            "weekdays",
            "workday",
            "workdays",
            "jour ouvre",
            "jours ouvres",
            "jours ouvrables",
            "jour de semaine",
            "jours de semaine",
            "jours de la semaine",
        ]) {
            return Some(Rule::weekly(
                1,
                vec![Monday, Tuesday, Wednesday, Thursday, Friday],
            ));
        }
    }
    if c.any(&["weekend", "weekends", "week-end", "week-ends"]) {
        return Some(Rule::weekly(n, vec![Weekday::Saturday, Weekday::Sunday]));
    }
    if let Some(days) = weekdays(c, short) {
        return Some(Rule::weekly(n, days));
    }
    Some(match unit(c.next()?)? {
        Unit::Day => {
            // "tous les jours du lundi au vendredi"
            let days = c.attempt(|c| {
                let days = c.any(&["du", "from"]).then(|| weekdays(c, short))??;
                (n == 1 && days.len() > 1).then_some(days)
            });
            days.map_or_else(|| Rule::new(Freq::Daily, n), |days| Rule::weekly(1, days))
        }
        Unit::Week => weekly(c, n),
        unit @ (Unit::Month | Unit::Quarter) => {
            let interval = if unit == Unit::Quarter { n * 3 } else { n };
            let day = c.attempt(|c| {
                let french = c.peek() == Some("le");
                c.any(&["on the", "on", "the", "le"]);
                c.attempt(day_in_month).or_else(|| {
                    let (day, _) = day_number(c.next()?).filter(|_| french)?;
                    Some(Rule::monthly(1, day))
                })
            });
            Rule {
                interval,
                ..day.unwrap_or_else(|| Rule::new(Freq::Monthly, 1))
            }
        }
        Unit::Year => c
            .attempt(|c| {
                c.any(&["on the", "on", "le"]);
                month_day(c)
            })
            .map_or_else(|| Rule::new(Freq::Yearly, n), |date| Rule::yearly(n, date)),
        Unit::Minute | Unit::Hour => return None,
    })
}

/// The rest of "2 weeks on monday" and "une semaine sur deux le mardi".
fn weekly(c: &mut Cursor, n: i16) -> Rule {
    let days = c.attempt(|c| {
        let short = if c.any(&["on"]) {
            Short::English
        } else {
            c.any(&["le"]);
            Short::Never
        };
        weekdays(c, short)
    });
    days.map_or_else(|| Rule::new(Freq::Weekly, n), |days| Rule::weekly(n, days))
}

/// "un lundi sur deux", "une semaine sur 3".
fn one_in_n(c: &mut Cursor) -> Option<Rule> {
    if !c.any(&["un", "une", "1"]) {
        return None;
    }
    let word = c.next()?;
    if !c.any(&["sur"]) {
        return None;
    }
    let n = count(c.next()?)?;
    if let Some(weekday) = weekday(word, Short::Never) {
        return Some(Rule::weekly(n, vec![weekday]));
    }
    if matches!(word, "week-end" | "weekend") {
        return Some(Rule::weekly(n, vec![Weekday::Saturday, Weekday::Sunday]));
    }
    let freq = match unit(word)? {
        Unit::Day => Freq::Daily,
        Unit::Week => return Some(weekly(c, n)),
        Unit::Month => Freq::Monthly,
        Unit::Year => Freq::Yearly,
        _ => return None,
    };
    Some(Rule::new(freq, n))
}

/// "le 15 de chaque mois", "on the 15th of every month", "first monday of the month".
fn day_of_each_month(c: &mut Cursor) -> Option<Rule> {
    c.any(&["on the", "on", "the", "le"]);
    let rule = day_in_month(c)?;
    // "le 15 du mois" and "the last day" can mean one date. A position with its
    // month cannot.
    let end = Cursor::new(c.words, c.at.checked_sub(2)?);
    let each = end
        .clone()
        .any(&["chaque mois", "each month", "every month", "les mois"]);
    let position = !rule.days.is_empty() && end.clone().any(&["du mois", "the month"]);
    (each || position).then_some(rule)
}

/// "mon", "mon wed", "mon, wed and fri", "lundis et jeudis", "mon to fri", "tue/thu".
fn weekdays(c: &mut Cursor, short: Short) -> Option<Vec<Weekday>> {
    let mut days = c.attempt(|c| joined_weekdays(c.next()?, short))?;
    // The list is sorted, but a range starts at the last day typed.
    let mut last = *days.last()?;
    while let Some(more) = c.attempt(|c| {
        if c.any(&["to", "through", "thru", "au", "a", "-", "–"]) {
            return Some(range(last, plural_weekday(c.next()?, short)?));
        }
        c.cross(",");
        c.any(&["and", "et", "&"]);
        c.any(&["le"]);
        joined_weekdays(c.next()?, short)
    }) {
        last = *more.last()?;
        days.extend(more);
        // Seven days are enough, and a long line must not grow the list.
        days.sort_by_key(|day| day.to_monday_zero_offset());
        days.dedup();
    }
    Some(days)
}

/// "mon", "mon-fri", "mon/wed/fri".
fn joined_weekdays(word: &str, short: Short) -> Option<Vec<Weekday>> {
    if let Some((first, last)) = word.split_once(['-', '–']) {
        return Some(range(
            plural_weekday(first, short)?,
            plural_weekday(last, short)?,
        ));
    }
    word.split('/')
        .map(|word| plural_weekday(word, short))
        .collect()
}

/// Both ends included. "fri to mon" goes over the weekend.
fn range(first: Weekday, last: Weekday) -> Vec<Weekday> {
    let days = first.until(last);
    (0..=days).map(|n| first.wrapping_add(n)).collect()
}

fn plural_weekday(word: &str, short: Short) -> Option<Weekday> {
    weekday(word, short).or_else(|| weekday(word.strip_suffix('s')?, Short::Never))
}
