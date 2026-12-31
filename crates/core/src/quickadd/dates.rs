//! Dates and times.

use jiff::{
    ToSpan as _,
    civil::{Date, DateTime, Time, Weekday},
};

use super::{recurrence, words::Cursor};

/// A day as typed. All but `On` depend on the start date, so they resolve late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    On(Date),
    Weekday(Weekday),
    MonthDay(i8, i8),
    DayOfMonth(i8),
}

impl When {
    pub fn resolve(self, today: Date, floor: Option<Date>) -> Option<Date> {
        let from = floor.map_or(today, |floor| floor.max(today));
        match self {
            Self::On(date) => Some(date),
            Self::Weekday(weekday) => {
                let tomorrow = today.tomorrow().ok()?;
                on_or_after(from.max(tomorrow), weekday)
            }
            // 29 February can be 8 years away, across 2100.
            Self::MonthDay(month, day) => (from.year()..=from.year() + 8)
                .filter_map(|year| Date::new(year, month, day).ok())
                .find(|date| *date >= from),
            Self::DayOfMonth(day) => (0..3)
                .filter_map(|months| {
                    let month = from.first_of_month().checked_add(months.months()).ok()?;
                    Date::new(month.year(), month.month(), day).ok()
                })
                .find(|date| *date >= from),
        }
    }
}

fn on_or_after(date: Date, weekday: Weekday) -> Option<Date> {
    date.checked_add(date.weekday().until(weekday).days()).ok()
}

/// Whether a short weekday that is also a common word counts here.
/// "mon" is Monday in "start mon" and "my" in "pour mon père".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Short {
    Never,
    English,
    French,
}

pub(super) fn weekday(word: &str, short: Short) -> Option<Weekday> {
    use Weekday::{Friday, Monday, Saturday, Sunday, Thursday, Tuesday, Wednesday};
    let full = match word {
        "monday" | "lundi" => Monday,
        "tuesday" | "tues" | "tue" | "mardi" => Tuesday,
        "wednesday" | "wed" | "mercredi" => Wednesday,
        "thursday" | "thurs" | "thur" | "thu" | "jeudi" => Thursday,
        "friday" | "fri" | "vendredi" => Friday,
        "saturday" | "samedi" => Saturday,
        "sunday" | "dimanche" => Sunday,
        _ => {
            return match (short, word) {
                (Short::English, "mon") | (Short::French, "lun") => Some(Monday),
                (Short::French, "mar") => Some(Tuesday),
                (Short::French, "mer") => Some(Wednesday),
                (Short::French, "jeu") => Some(Thursday),
                (Short::French, "ven") => Some(Friday),
                (Short::English, "sat") | (Short::French, "sam") => Some(Saturday),
                (Short::English, "sun") | (Short::French, "dim") => Some(Sunday),
                _ => None,
            };
        }
    };
    Some(full)
}

/// A weekday that is short in either language.
fn any_weekday(word: &str) -> Option<Weekday> {
    weekday(word, Short::English).or_else(|| weekday(word, Short::French))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

pub(super) fn unit(word: &str) -> Option<Unit> {
    Some(match word {
        "minute" | "minutes" | "min" | "mins" | "mn" => Unit::Minute,
        "hour" | "hours" | "heure" | "heures" | "h" => Unit::Hour,
        "day" | "days" | "jour" | "jours" | "j" => Unit::Day,
        "week" | "weeks" | "semaine" | "semaines" => Unit::Week,
        "month" | "months" | "mois" => Unit::Month,
        "quarter" | "quarters" | "trimestre" | "trimestres" => Unit::Quarter,
        "year" | "years" | "an" | "ans" | "annee" | "annees" => Unit::Year,
        _ => return None,
    })
}

/// A count from 1 to 999, in digits or as a small number word.
pub(super) fn count(word: &str) -> Option<i16> {
    let value = match word {
        "two" | "deux" => 2,
        "three" | "trois" => 3,
        "four" | "quatre" => 4,
        "five" | "cinq" => 5,
        "six" => 6,
        "seven" | "sept" => 7,
        "eight" | "huit" => 8,
        "nine" | "neuf" => 9,
        "ten" | "dix" => 10,
        "quinze" => 15,
        _ => digits(word, 3)?,
    };
    (value > 0).then_some(value)
}

/// `i16::from_str` accepts "+5", so check the digits first.
fn digits(word: &str, max: usize) -> Option<i16> {
    let valid = (1..=max).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_digit());
    valid.then(|| word.parse().ok())?
}

/// One or two digits.
fn small(word: &str) -> Option<i8> {
    digits(word, 2)?.try_into().ok()
}

/// A day of the month, and whether it has an ordinal suffix, as in "5th" or "1er".
pub(super) fn day_number(word: &str) -> Option<(i8, bool)> {
    let number = word.trim_end_matches(|c: char| !c.is_ascii_digit());
    let suffix = &word[number.len()..];
    let ordinal = matches!(suffix, "st" | "nd" | "rd" | "th" | "er" | "e" | "eme");
    let day = small(number).filter(|day| (1..=31).contains(day))?;
    (suffix.is_empty() || ordinal).then_some((day, ordinal))
}

fn month(word: &str) -> Option<i8> {
    Some(match word {
        "january" | "jan" | "janvier" | "janv" => 1,
        "february" | "feb" | "fevrier" | "fevr" | "fev" => 2,
        "march" | "mar" | "mars" => 3,
        "april" | "apr" | "avril" | "avr" => 4,
        "may" | "mai" => 5,
        "june" | "jun" | "juin" => 6,
        "july" | "jul" | "juillet" | "juil" => 7,
        "august" | "aug" | "aout" => 8,
        "september" | "sept" | "sep" | "septembre" => 9,
        "october" | "oct" | "octobre" => 10,
        "november" | "nov" | "novembre" => 11,
        "december" | "dec" | "decembre" => 12,
        _ => return None,
    })
}

/// "5 jan", "5th of january" or "jan 5". The day exists in a leap year.
pub(super) fn month_day(c: &mut Cursor) -> Option<(i8, i8)> {
    c.attempt(|c| {
        let first = c.next()?;
        let (month, day) = if let Some((day, _)) = day_number(first) {
            c.any(&["of"]);
            (month(c.next()?)?, day)
        } else {
            (month(first)?, day_number(c.next()?)?.0)
        };
        Date::new(2028, month, day).ok().map(|_| (month, day))
    })
}

/// Reads a day. `marked` is true after a word such as "start" or "due". Some
/// phrases also set a time.
pub(super) fn day(
    c: &mut Cursor,
    now: DateTime,
    marked: bool,
    short: Short,
) -> Option<(When, Option<Time>)> {
    if let Some(found) = named_day(c, now) {
        return Some(found);
    }
    if let Some(at) = c.attempt(|c| offset(c, now)) {
        return Some(at);
    }
    // "the 1st of january"
    if let Some(date) = c.attempt(|c| c.any(&["the"]).then(|| calendar_date(c))?) {
        return Some((date, None));
    }
    c.attempt(|c| {
        // "on" and "le" announce a date, so they allow the forms that are too
        // common in plain text.
        let english = c.any(&["on"]);
        let the = (english || marked) && c.any(&["the"]);
        // "à partir du 15"
        let french = !the && (c.any(&["le"]) || (marked && c.any(&["du"])));
        let announced = marked || english || french;
        let short = if english { Short::English } else { short };

        if french && let Some(found) = named_day(c, now) {
            return Some(found);
        }
        if let Some(date) = c.attempt(|c| numeric_date(c.next()?, announced)) {
            return Some((date, None));
        }
        let dated = c
            .attempt(|c| weekday_and_date(c, now.date()))
            .or_else(|| c.attempt(calendar_date));
        if let Some(date) = dated {
            return Some((date, None));
        }
        if let Some(date) = c.attempt(|c| relative_weekday(c, now.date(), short)) {
            return Some((When::On(date), None));
        }
        let weekday = c.attempt(|c| {
            // "last friday" is in the past, so it is not a date for a task.
            let last = c.at > 0 && c.words[c.at - 1].norm == "last";
            let word = c.next().filter(|_| !last)?;
            if c.clone().any(&["dernier"]) {
                return None;
            }
            weekday(word, short).or_else(|| {
                // "mon 9am" is a date, "mon avocat" is not. "Sam", "jeu" (game)
                // and "mer" (sea) need a French time right after them.
                let timed = if matches!(word, "sam" | "jeu" | "mer")
                    && c.peek().is_none_or(|next| period(next).is_none())
                {
                    let next = c.peek()?;
                    next.starts_with(|c: char| c.is_ascii_digit())
                        && next.contains('h')
                        && read_time(&mut c.clone(), false, |_| false).is_some()
                } else {
                    let part = c.peek().filter(|next| period(next).is_some());
                    let french = part.is_some_and(|part| {
                        matches!(part, "matin" | "midi" | "apres-midi" | "soir")
                    });
                    // "mon morning", but "mon matin" is "my morning".
                    let part =
                        part.is_some_and(|_| french != (weekday(word, Short::English).is_some()));
                    part || read_time(&mut c.clone(), false, |_| true).is_some()
                };
                any_weekday(word).filter(|_| timed)
            })
        });
        if let Some(weekday) = weekday {
            return Some((When::Weekday(weekday), None));
        }
        c.attempt(|c| {
            let (day, ordinal) = day_number(c.next()?)?;
            // "le 20 heures" is not a date, and French has no "le 2e janvier".
            let counts = c.peek().and_then(unit).is_some();
            let allowed = if french {
                !counts && (!ordinal || day == 1)
            } else {
                announced && ordinal
            };
            if !allowed {
                return None;
            }
            if c.any(&["du mois prochain", "of next month", "next month"]) {
                return Some((When::On(day_of_next_month(now.date(), day)?), None));
            }
            c.any(&["du mois", "of the month"]);
            Some((When::DayOfMonth(day), None))
        })
    })
}

/// "Friday, 8 Jan", "lundi 11/1", "lundi 4", "friday the 15th".
fn weekday_and_date(c: &mut Cursor, today: Date) -> Option<When> {
    let word = c.next()?;
    let named = any_weekday(word)?;
    c.cross(",");
    let falls_on = |when: &When| {
        when.resolve(today, None)
            .is_some_and(|date| date.weekday() == named)
    };
    // "Sam 5 jan" can be a person, so a short weekday must fit the date.
    let full = weekday(word, Short::Never).is_some();
    if let Some(date) = c.attempt(calendar_date) {
        return Some(date).filter(|date| full || falls_on(date));
    }
    // "monday 1/2" can be a fraction, so it must fit too.
    if let Some(date) = c.attempt(|c| numeric_date(c.next()?, true)) {
        return Some(date).filter(|date| (full && matches!(date, When::On(_))) || falls_on(date));
    }
    let french = matches!(word, "lun" | "mar" | "mer" | "jeu" | "ven" | "sam")
        || word.starts_with("dim")
        || word.ends_with("di");
    // English needs the suffix, because of "invite monday 4 people".
    c.any(&["the"]);
    let (day, _) = day_number(c.next()?).filter(|(_, ordinal)| french != *ordinal)?;
    // "mar 5" is 5 March, unless a French time follows: "mar 5 à 9h".
    let march = word == "mar"
        && !c
            .peek()
            .is_some_and(|next| next == "à" || next.contains('h'));
    Some(When::DayOfMonth(day)).filter(|when| !march && falls_on(when))
}

fn named_day(c: &mut Cursor, now: DateTime) -> Option<(When, Option<Time>)> {
    let today = now.date();
    let monday = today
        .checked_sub(today.weekday().to_monday_zero_offset().days())
        .ok()?;
    let from_monday = |days: i8| monday.checked_add(days.days()).ok();
    let (date, part) = if c.any(&["today", "aujourd'hui", "d'aujourd'hui", "ajd"]) {
        (Some(today), None)
    } else if c.any(&["this morning", "ce matin"]) {
        (Some(today), Some("morning"))
    } else if c.any(&["ce midi"]) {
        (Some(today), Some("midi"))
    } else if c.any(&["this afternoon", "cet apres-midi", "cet apres midi"]) {
        (Some(today), Some("afternoon"))
    } else if c.any(&["tonight", "this evening", "ce soir"]) {
        (Some(today), Some("evening"))
    } else if c.any(&["tomorrow", "tmrw", "tmr", "demain"]) {
        (today.tomorrow().ok(), None)
    } else if c.any(&[
        "the day after tomorrow",
        "day after tomorrow",
        "apres-demain",
        "apres demain",
    ]) {
        (today.checked_add(2.days()).ok(), None)
    } else if c.any(&["next week", "la semaine prochaine", "semaine prochaine"]) {
        // "next week on thursday"
        let weekday = c.attempt(|c| {
            let short = if c.any(&["on"]) {
                Short::English
            } else {
                Short::Never
            };
            c.any(&["le"]);
            weekday(c.next()?, short)
        });
        let days = weekday.map_or(0, Weekday::to_monday_zero_offset);
        (from_monday(7 + days), None)
    } else if c.any(&[
        "the last day of the month",
        "last day of the month",
        "le dernier jour du mois",
        "dernier jour du mois",
        "the end of the month",
        "end of the month",
        "end of month",
        "la fin du mois",
        "fin du mois",
        "fin de mois",
    ]) {
        (Some(today.last_of_month()), None)
    } else if c.any(&["next month", "le mois prochain", "mois prochain"]) {
        // "next month on the 5th"
        let day = c.attempt(|c| {
            let french = c.any(&["le"]);
            if !french {
                c.any(&["on the", "on", "the"]);
            }
            let (day, ordinal) = day_number(c.next()?)?;
            let counts = c.peek().and_then(unit).is_some();
            ((french || ordinal) && !counts).then_some(day)
        });
        (day_of_next_month(today, day.unwrap_or(1)), None)
    } else if c.any(&["next year", "l'annee prochaine", "l'an prochain"]) {
        (today.last_of_year().tomorrow().ok(), None)
    } else if c.any(&[
        "next weekend",
        "le week-end prochain",
        "le weekend prochain",
        "week-end prochain",
        "weekend prochain",
    ]) {
        (from_monday(12), None)
    } else if c.any(&["this weekend", "ce week-end", "ce weekend"]) {
        (from_monday(5).map(|saturday| saturday.max(today)), None)
    } else {
        return None;
    };
    Some((When::On(date?), part.and_then(period)))
}

/// "in 3 days", "dans une semaine", "in 30min".
fn offset(c: &mut Cursor, now: DateTime) -> Option<(When, Option<Time>)> {
    if !c.any(&["in", "dans"]) {
        return None;
    }
    let word = c.next()?;
    if let Some((hours, minutes)) = word.split_once('h')
        && let (Some(hours), Some(minutes)) = (small(hours), small(minutes))
    {
        let at = now.checked_add(hours.hours().minutes(minutes)).ok()?;
        let time = Time::new(at.hour(), at.minute(), 0, 0).ok();
        return Some((When::On(at.date()), time));
    }
    let number = word.trim_end_matches(|c: char| !c.is_ascii_digit());
    let (n, unit) = if number.is_empty() || number == word {
        let n = match word {
            "a" | "an" | "one" | "un" | "une" => 1,
            _ => count(word)?,
        };
        (n, unit(c.next()?)?)
    } else {
        (count(number)?, unit(&word[number.len()..])?)
    };
    let span = match unit {
        Unit::Minute => n.minutes(),
        Unit::Hour => n.hours(),
        Unit::Day => n.days(),
        Unit::Week => n.weeks(),
        Unit::Month => n.months(),
        Unit::Quarter => (n * 3).months(),
        Unit::Year => n.years(),
    };
    let at = now.checked_add(span).ok()?;
    let timed = matches!(unit, Unit::Minute | Unit::Hour);
    let time = Time::new(at.hour(), at.minute(), 0, 0).ok();
    Some((When::On(at.date()), time.filter(|_| timed)))
}

/// ISO dates, and slash dates with the day first. A slash date without a year
/// looks like a fraction, so it needs a word that announces it.
fn numeric_date(word: &str, announced: bool) -> Option<When> {
    let separator = if word.contains('/') { '/' } else { '-' };
    let mut parts = word.split(separator);
    let (a, b, c) = (parts.next()?, parts.next()?, parts.next());
    if parts.next().is_some() {
        return None;
    }
    if separator == '-' {
        return date(year(a)?, small(b)?, small(c?)?);
    }
    let (day, month) = match (small(a)?, small(b)?) {
        (month, day) if day > 12 => (day, month),
        day_first => day_first,
    };
    match c {
        Some(c) if c.len() == 2 => date(digits(c, 2)? + 2000, month, day),
        Some(c) => date(year(c)?, month, day),
        None => Date::new(2028, month, day)
            .ok()
            .filter(|_| announced)
            .map(|_| When::MonthDay(month, day)),
    }
}

fn year(word: &str) -> Option<i16> {
    digits(word, 4).filter(|year| (2000..2100).contains(year))
}

fn date(year: i16, month: i8, day: i8) -> Option<When> {
    Date::new(year, month, day).ok().map(When::On)
}

/// "5 jan", "jan 5, 2028".
fn calendar_date(c: &mut Cursor) -> Option<When> {
    let (month, day) = month_day(c)?;
    let year = c.attempt(|c| {
        c.cross(",");
        year(c.next()?)
    });
    match year {
        Some(year) => date(year, month, day),
        None => Some(When::MonthDay(month, day)),
    }
}

/// "next friday", "this friday", "vendredi prochain".
fn relative_weekday(c: &mut Cursor, today: Date, short: Short) -> Option<Date> {
    if c.any(&["this", "ce"]) {
        return on_or_after(today, weekday(c.next()?, Short::Never)?);
    }
    let weekday = if c.any(&["next"]) {
        weekday(c.next()?, Short::English)?
    } else {
        let weekday = weekday(c.next()?, short)?;
        if !c.any(&[
            "prochain",
            "next week",
            "de la semaine prochaine",
            "la semaine prochaine",
        ]) {
            return None;
        }
        weekday
    };
    let days = 7 - today.weekday().to_monday_zero_offset() + weekday.to_monday_zero_offset();
    today.checked_add(days.days()).ok()
}

/// The time that a part of the day stands for.
pub(super) fn period(word: &str) -> Option<Time> {
    let hour = match word {
        "morning" | "matin" | "matins" => 9,
        "noon" | "midi" | "midis" => 12,
        "afternoon" | "apres-midi" => 14,
        "evening" | "soir" | "soirs" | "night" => 19,
        _ => return None,
    };
    Time::new(hour, 0, 0, 0).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Precision {
    /// "matin"
    Part,
    /// "8" or "8h", which can be in the evening.
    Clock,
    /// "8am"
    HalfDay,
}

/// Reads a time. `after_day` is true
/// right after a date, where "at 9" and "matin" are clear.
pub(super) fn time(c: &mut Cursor, now: DateTime, after_day: bool) -> Option<(Time, Precision)> {
    read_time(c, after_day, |c| {
        recurrence::repeat(&mut c.clone()).is_some()
            || day(&mut c.clone(), now, false, Short::Never).is_some()
    })
}

/// `before_day` tells whether a date follows. [`day`] itself looks for a time,
/// and passes a constant, so that the two never recurse.
pub(super) fn read_time(
    c: &mut Cursor,
    after_day: bool,
    before_day: impl Fn(&Cursor) -> bool,
) -> Option<(Time, Precision)> {
    c.attempt(|c| {
        let words = c.words;
        let before = c.at.checked_sub(1).map(|i| words[i].norm.as_str());
        let accent = c.peek() == Some("à");
        let article = !accent && c.any(&["a"]);
        let announced = c.any(&["at", "a"]) || accent;
        let from = c.at;
        if after_day && c.any(&["apres midi"]) {
            return Some((period("apres-midi")?, Precision::Part));
        }
        let word = c.next()?;
        if let Some(time) = period(word) {
            let noon = announced && matches!(word, "noon" | "midi");
            return (noon || after_day).then_some((time, Precision::Part));
        }
        let time = clock(c, word)?;
        let read = &words[from..c.at];
        let french = read.iter().any(|word| word.norm.contains('h'));
        let spelled = read.iter().any(|word| word.norm.starts_with("heure"));
        let bare = read.len() == 1 && word.bytes().all(|b| b.is_ascii_digit());
        // "a 9am call" is English. "a 9h" is a French "à" without its accent.
        if article && !french {
            return None;
        }
        // "2h de sport" and "pendant 2h" are durations.
        let duration = french
            && time.hour() < 8
            && (matches!(c.peek(), Some("de" | "sur" | "of"))
                || matches!(before, Some("pendant" | "durant" | "for")));
        // "8h du soir"
        let half = if c.any(&["at night"]) {
            period("night")
        } else if c.any(&[
            "du soir",
            "in the evening",
            "de l'apres-midi",
            "in the afternoon",
        ]) {
            // Both add 12 hours: "4h du soir" is 16:00.
            period("apres-midi")
        } else if c.any(&["du matin", "in the morning"]) {
            period("matin")
        } else {
            None
        };
        if half.is_some() {
            return Some((in_part(half, time), Precision::HalfDay));
        }
        let clear = if bare {
            announced && (after_day || before_day(c))
        } else {
            announced || article || after_day || !(spelled || duration)
        };
        let precision = if read.iter().any(|word| word.norm.ends_with('m')) {
            Precision::HalfDay
        } else {
            Precision::Clock
        };
        clear.then_some((time, precision))
    })
}

/// "the 31st of next month" is the last day of a shorter month.
fn day_of_next_month(today: Date, day: i8) -> Option<Date> {
    let first = today.last_of_month().tomorrow().ok()?;
    Date::new(first.year(), first.month(), day.min(first.days_in_month())).ok()
}

/// Before this hour, a time after "tonight" or "friday night" is on the next day.
pub(super) const SMALL_HOURS: i8 = 5;

/// "tonight at 8" is 20:00.
pub(super) fn in_part(part: Option<Time>, time: Time) -> Time {
    // "noon at 11:30" is before noon, "noon at 1" is after it.
    let hours = match part.map_or(0, Time::hour) {
        0..12 => 0..0,
        12 => 1..7,
        // "tonight at 1" is after midnight.
        18.. => SMALL_HOURS..12,
        _ => 1..12,
    };
    if hours.contains(&time.hour()) {
        time.wrapping_add(12.hours())
    } else {
        time
    }
}

/// "9", "9am", "9 am", "9:30", "9.30am", "9:30pm", "9h", "9 h 30", "9 heures".
fn clock(c: &mut Cursor, word: &str) -> Option<Time> {
    let (number, half) = match word.strip_suffix("am") {
        Some(number) => (number, Some(0)),
        None => match word.strip_suffix("pm") {
            Some(number) => (number, Some(12)),
            None => (word, None),
        },
    };
    let half = half.or_else(|| {
        if c.any(&["am"]) {
            Some(0)
        } else if c.any(&["pm"]) {
            Some(12)
        } else {
            None
        }
    });
    // "9.30" alone is a number, "9.30am" is a time.
    let dotted = half.is_some().then(|| number.split_once('.')).flatten();
    let (hour, minute) = match dotted.or_else(|| number.split_once([':', 'h'])) {
        Some((hour, "")) if number.ends_with('h') => (hour, 0),
        Some((hour, minute)) if minute.len() == 2 => (hour, small(minute)?),
        Some(_) => return None,
        None => {
            let french = half.is_none() && c.any(&["h", "heures", "heure"]);
            let minute = c.attempt(|c| {
                let minute = c.next().filter(|word| french && word.len() == 2)?;
                small(minute).filter(|minute| *minute < 60)
            });
            (number, minute.unwrap_or(0))
        }
    };
    let hour = small(hour)?;
    let hour = match half {
        Some(half) => (1..=12).contains(&hour).then_some(hour % 12 + half)?,
        None => hour,
    };
    Time::new(hour, minute, 0, 0).ok()
}
