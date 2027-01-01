//! The quick-add parser: one typed line in English, French or both, in; the
//! fields of a task and the spans to highlight, out.
//!
//! It is one pure function, so that every client gives the same result. When a
//! word is not clearly a token, it stays in the title.

mod dates;
mod recurrence;
mod words;

use jiff::ToSpan;
use jiff::civil::{Date, DateTime, Time};

use dates::{Precision, Short, When};
use recurrence::{Repeat, Rule};
use words::{Cursor, Word, fold, utf16_len};

/// A range of UTF-16 code units, the unit of `NSRange` and of Kotlin strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

/// A project or a label that the line can name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Candidate {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PersonKind {
    Human,
    Bot,
}

/// Someone that `+name` can name. A human becomes the assignee, a bot the delegate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Person {
    pub id: String,
    pub name: String,
    pub kind: PersonKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "QuickAddContext")
)]
pub struct Context {
    /// The clock on the user's wall.
    pub now: DateTime,
    pub projects: Vec<Candidate>,
    pub labels: Vec<Candidate>,
    pub people: Vec<Person>,
    /// The tokens that the user turned back into plain text. After an edit, move
    /// them with [`rebase_plain`].
    pub plain: Vec<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Priority {
    P1,
    P2,
    P3,
    P4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Moment {
    pub date: Date,
    /// `None` means all day.
    pub time: Option<Time>,
}

/// The rule drives [`QuickAdd::start`] when the line has a start, and
/// [`QuickAdd::due`] otherwise. That date is the first one of the series.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Recurrence {
    /// An RRULE value (RFC 5545), without a DTSTART.
    pub rule: String,
    /// "every!": count from the close date.
    pub from_completion: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TokenKind {
    Project,
    Label,
    Assignee,
    Delegate,
    Priority,
    Start,
    Due,
    Recurrence,
    /// A `#`, `@` or `+` word that names nothing, or several things. It stays in
    /// the title. To settle an ambiguous name, pass only the chosen candidate.
    Unresolved {
        matches: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Token {
    pub span: Span,
    pub kind: TokenKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QuickAdd {
    /// The line without its tokens. It can be empty.
    pub title: String,
    pub project: Option<String>,
    pub labels: Vec<String>,
    pub assignee: Option<String>,
    pub delegate: Option<String>,
    pub priority: Option<Priority>,
    /// The start can be after the due date: the client shows the error.
    pub start: Option<Moment>,
    pub due: Option<Moment>,
    pub recurrence: Option<Recurrence>,
    /// In the order of the line, without overlap.
    pub tokens: Vec<Token>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Start,
    Due,
}

impl Role {
    fn kind(self) -> TokenKind {
        match self {
            Self::Start => TokenKind::Start,
            Self::Due => TokenKind::Due,
        }
    }
}

#[derive(Debug)]
enum What {
    Reference(TokenKind, Vec<String>),
    Priority(Priority),
    Day(When, Option<Time>),
    Time(Time, Precision),
    Repeat(Repeat),
}

/// A phrase that can become a token.
#[derive(Debug)]
struct Phrase {
    /// The words `from..to`.
    from: usize,
    to: usize,
    /// The bytes of punctuation after the last word that belong to the phrase.
    tail: usize,
    /// The role that a word such as "start" or "due" gives.
    marker: Option<Role>,
    what: What,
}

/// Parses one line. Every input gives a result.
pub fn parse(input: &str, context: &Context) -> QuickAdd {
    let words = words::split(input, &context.plain);
    let phrases = scan(&words, context);
    let mut result = QuickAdd::default();
    let mut kinds: Vec<Option<TokenKind>> = phrases.iter().map(|_| None).collect();
    settle_fields(&phrases, &mut kinds, &mut result);
    settle_dates(&phrases, &mut kinds, &mut result, context.now);

    let mut removed = Vec::new();
    for (phrase, kind) in phrases.iter().zip(kinds) {
        let Some(kind) = kind else { continue };
        let (first, last) = (&words[phrase.from], &words[phrase.to - 1]);
        if !matches!(kind, TokenKind::Unresolved { .. }) {
            removed.push((first.start, last.end + phrase.tail));
        }
        result.tokens.push(Token {
            span: Span {
                start: first.span.start,
                end: last.span.end + utf16_len(&last.tail[..phrase.tail]),
            },
            kind,
        });
    }
    result.title = title(input, &removed);
    result
}

/// Moves plain spans to where the same text is after an edit. A span that the
/// edit changed is dropped.
pub fn rebase_plain(plain: &[Span], old: &str, new: &str) -> Vec<Span> {
    let old: Vec<u16> = old.encode_utf16().collect();
    let new: Vec<u16> = new.encode_utf16().collect();
    let same = |(a, b): &(&u16, &u16)| a == b;
    let prefix = old.iter().zip(&new).take_while(same).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(same)
        .count();
    let shift = |unit: u32| u32::try_from(unit as usize + new.len() - old.len()).ok();
    plain
        .iter()
        .filter(|span| span.start < span.end && span.end as usize <= old.len())
        .filter_map(|span| {
            if span.end as usize <= prefix {
                Some(*span)
            } else if span.start as usize >= old.len() - suffix {
                Some(Span {
                    start: shift(span.start)?,
                    end: shift(span.end)?,
                })
            } else {
                None
            }
        })
        .collect()
}

fn scan(words: &[Word], context: &Context) -> Vec<Phrase> {
    let names = Names::new(context);
    let mut phrases: Vec<Phrase> = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let after_day = phrases.last().is_some_and(|last| {
            last.to == at
                && words[at - 1].tail.is_empty()
                && words[at].lead.is_empty()
                && matches!(
                    last.what,
                    What::Day(..) | What::Repeat(_) | What::Time(_, Precision::Part)
                )
        });
        let mut c = Cursor::new(words, at);
        if let Some((marker, what)) = c.attempt(|c| phrase(c, context.now, &names, after_day)) {
            phrases.push(Phrase {
                from: at,
                to: c.at,
                tail: c.tail_read,
                marker,
                what,
            });
            at = c.at;
        } else {
            at += 1;
        }
    }
    phrases
}

fn phrase(
    c: &mut Cursor,
    now: DateTime,
    names: &Names,
    after_day: bool,
) -> Option<(Option<Role>, What)> {
    if let Some(what) = c.attempt(|c| names.reference(c)) {
        return Some((None, what));
    }
    let priority = c.attempt(|c| {
        Some(match c.next()? {
            "p1" => Priority::P1,
            "p2" => Priority::P2,
            "p3" => Priority::P3,
            "p4" => Priority::P4,
            _ => return None,
        })
    });
    if let Some(priority) = priority {
        return Some((None, What::Priority(priority)));
    }
    let marked = c.attempt(|c| {
        let (role, short) = marker(c)?;
        c.mark(":");
        Some((Some(role), when(c, now, true, short, false)?))
    });
    marked.or_else(|| Some((None, when(c, now, false, Short::Never, after_day)?)))
}

/// A word that gives a role to the date after it. "pour mon père" and "commence
/// mon projet" are common, so these two do not allow short weekdays.
fn marker(c: &mut Cursor) -> Option<(Role, Short)> {
    Some(if c.any(&["start", "starts", "starting"]) {
        (Role::Start, Short::English)
    } else if c.any(&["debut", "a partir de", "a partir"]) {
        (Role::Start, Short::French)
    } else if c.any(&["commence"]) {
        (Role::Start, Short::Never)
    } else if c.any(&["due", "by"]) {
        (Role::Due, Short::English)
    } else if c.any(&["echeance"]) {
        (Role::Due, Short::French)
    } else if c.any(&["pour"]) {
        (Role::Due, Short::Never)
    } else {
        return None;
    })
}

fn when(
    c: &mut Cursor,
    now: DateTime,
    marked: bool,
    short: Short,
    after_day: bool,
) -> Option<What> {
    if let Some(repeat) = recurrence::repeat(c) {
        return Some(What::Repeat(repeat));
    }
    if let Some((day, time)) = dates::day(c, now, marked, short) {
        return Some(What::Day(day, time));
    }
    // "by noon"
    let after_day = after_day || (marked && matches!(c.peek(), Some("noon" | "midi")));
    dates::time(c, now, after_day).map(|(time, precision)| What::Time(time, precision))
}

/// Labels add up. Every other field keeps its last value, and an earlier one
/// stays in the title, so that no text disappears.
fn settle_fields(phrases: &[Phrase], kinds: &mut [Option<TokenKind>], result: &mut QuickAdd) {
    // From the end, so that the first value seen is the last one typed.
    for (phrase, slot) in phrases.iter().zip(kinds).rev() {
        match &phrase.what {
            What::Priority(priority) if result.priority.is_none() => {
                result.priority = Some(*priority);
                *slot = Some(TokenKind::Priority);
            }
            What::Reference(kind, matches) => {
                let [id] = matches.as_slice() else {
                    *slot = Some(TokenKind::Unresolved {
                        matches: matches.clone(),
                    });
                    continue;
                };
                let field = match kind {
                    TokenKind::Project => &mut result.project,
                    TokenKind::Assignee => &mut result.assignee,
                    TokenKind::Delegate => &mut result.delegate,
                    _ => {
                        // Keep the first of two equal labels.
                        result.labels.retain(|label| label != id);
                        result.labels.insert(0, id.clone());
                        *slot = Some(TokenKind::Label);
                        continue;
                    }
                };
                if field.is_none() {
                    *field = Some(id.clone());
                    *slot = Some(kind.clone());
                }
            }
            _ => {}
        }
    }
}

fn settle_dates(
    phrases: &[Phrase],
    kinds: &mut [Option<TokenKind>],
    result: &mut QuickAdd,
    now: DateTime,
) {
    let marked = |role: Role, day: bool| {
        phrases.iter().any(|p| {
            p.marker == Some(role)
                && (!day
                    || matches!(p.what, What::Day(..))
                    || (role == Role::Start && matches!(p.what, What::Repeat(_))))
        })
    };
    // An unmarked date is the start when the line has another date for the due,
    // or a start that is only a time, as in "monday, starts at 9am".
    let marked_start = marked(Role::Start, true);
    let unmarked = if !marked_start && (marked(Role::Due, true) || marked(Role::Start, false)) {
        Role::Start
    } else {
        Role::Due
    };
    // The rule drives the start when there is one.
    let anchor = if marked_start { Role::Start } else { unmarked };

    let repeat = phrases
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, p)| match &p.what {
            What::Repeat(repeat) => Some((i, repeat)),
            _ => None,
        });
    if let Some((i, repeat)) = repeat {
        kinds[i] = Some(TokenKind::Recurrence);
        result.recurrence = Some(Recurrence {
            rule: repeat.rule.to_string(),
            from_completion: repeat.from_completion,
        });
    }

    // The role of each phrase that gives a date.
    let mut roles: Vec<Option<Role>> = phrases.iter().map(|_| None).collect();
    if let Some((i, _)) = repeat {
        roles[i] = Some(anchor);
    }
    let mut pick_day = |role: Role| {
        let find = |marker: Option<Role>| {
            phrases
                .iter()
                .enumerate()
                .rev()
                .find_map(|(i, p)| match p.what {
                    What::Day(day, time) if p.marker == marker => Some((i, day, time)),
                    _ => None,
                })
        };
        // A marked day beats an unmarked one, and so does a recurrence.
        let (i, day, time) = find(Some(role))
            .or_else(|| find(None).filter(|_| role == unmarked && repeat.is_none()))?;
        kinds[i] = Some(role.kind());
        roles[i] = Some(role);
        Some((day, time))
    };
    let days = [pick_day(Role::Start), pick_day(Role::Due)];

    let times = settle_times(phrases, kinds, &roles, unmarked);
    let resolve = |role: Role, floor: Option<Date>| {
        let day = days[role as usize];
        let repeat = repeat.map(|(_, repeat)| repeat).filter(|_| role == anchor);
        let [clock, part] = times.map(|times| times[role as usize]);
        let part = part
            .map(|(_, time, _)| time)
            .or_else(|| day.and_then(|(_, time)| time))
            .or_else(|| repeat.and_then(|repeat| repeat.time));
        let time = clock.map(|(_, time, precision)| match precision {
            Precision::HalfDay => time,
            _ => dates::in_part(part, time),
        });
        let time = time.or(part);
        let day = day.map(|(day, _)| day);
        let moment = moment(day, time, repeat.map(|repeat| &repeat.rule), floor, now)?;
        let after_midnight = part.is_some_and(|part| part.hour() >= 18)
            && time.is_some_and(|time| time.hour() < dates::SMALL_HOURS);
        Some((moment, after_midnight && day.is_some() && repeat.is_none()))
    };
    let start = resolve(Role::Start, None);
    // The floor is the evening itself: "start friday night at 1am due friday".
    let due = resolve(Role::Due, start.map(|(start, _)| start.date));
    let shift = |(moment, after_midnight): (Moment, bool)| {
        let days = i64::from(after_midnight);
        let date = moment.date.checked_add(days.days()).ok()?;
        Some(Moment { date, ..moment })
    };
    result.start = start.and_then(shift);
    result.due = due.and_then(shift);
}

type Times = [[Option<(usize, Time, Precision)>; 2]; 2];

/// A time goes with the date before it, or else with the first one after it.
/// "matin" and "8h" fill two slots, because "demain matin à 8h" has both.
fn settle_times(
    phrases: &[Phrase],
    kinds: &mut [Option<TokenKind>],
    roles: &[Option<Role>],
    unmarked: Role,
) -> Times {
    let mut times: Times = [[None; 2]; 2];
    let first = roles.iter().find_map(|role| *role);
    let mut nearest = None;
    let mut lost = false;
    for (i, phrase) in phrases.iter().enumerate() {
        nearest = roles[i].or(nearest);
        if matches!(phrase.what, What::Day(..) | What::Repeat(_)) {
            lost = roles[i].is_none();
        }
        let What::Time(time, precision) = phrase.what else {
            continue;
        };
        // In "move monday 10am meeting to tuesday", 10am is text like its date.
        // Not so in "the friday newsletter at 5pm tomorrow", where it touches only
        // the date that wins.
        let touches = |i: usize, j: usize| phrases.get(j).is_some_and(|p| phrases[i].to == p.from);
        let after_loser = i > 0 && touches(i - 1, i);
        let next = roles
            .get(i + 1)
            .copied()
            .flatten()
            .filter(|_| !after_loser && touches(i, i + 1));
        if lost && phrase.marker.is_none() && next.is_none() {
            continue;
        }
        let nearest = if lost { next } else { nearest };
        let role = phrase.marker.or(nearest).or(first).unwrap_or(unmarked);
        let part = usize::from(precision == Precision::Part);
        let slot = &mut times[part][role as usize];
        if let Some((earlier, ..)) = *slot {
            // As for days, marked beats unmarked: "start 2pm end 3pm" is 2pm.
            if phrases[earlier].marker.is_some() && phrase.marker.is_none() {
                continue;
            }
            kinds[earlier] = None;
        }
        *slot = Some((i, time, precision));
        kinds[i] = Some(role.kind());
    }
    times
}

fn moment(
    day: Option<When>,
    time: Option<Time>,
    rule: Option<&Rule>,
    floor: Option<Date>,
    now: DateTime,
) -> Option<Moment> {
    if day.is_none() && time.is_none() && rule.is_none() {
        return None;
    }
    let today = now.date();
    let date = if let Some(day) = day {
        day.resolve(today, floor)?
    } else if let Some(floor) = floor {
        floor
    } else if time.is_some_and(|time| time <= now.time()) {
        // The time is past, so today is too late.
        today.tomorrow().ok()?
    } else {
        today
    };
    let date = match rule {
        Some(rule) => rule.first(date)?,
        None => date,
    };
    Some(Moment { date, time })
}

/// Cuts the ranges out, and cleans the punctuation that they leave alone.
fn title(input: &str, removed: &[(usize, usize)]) -> String {
    const BRACKETS: [(char, char); 6] = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('«', '»'),
        ('“', '”'),
        ('‘', '’'),
    ];
    let mut out = String::new();
    let mut last_cut = None;
    for (start, end) in removed.iter().copied().chain([(input.len(), input.len())]) {
        let from = last_cut.map_or(0, |(_, end)| end);
        let words: Vec<_> = input[from..start].split_whitespace().collect();
        let piece = words.join(" ");
        let mut piece = piece.as_str();
        if let Some((cut_start, cut_end)) = last_cut {
            let rest = if out.is_empty() {
                piece.trim_start_matches([',', ';', ':', ' '])
            } else if out.ends_with([',', '(', '[', '{']) {
                piece.trim_start_matches([',', ' '])
            } else {
                piece
            };
            // The colon in ":tada:" belongs to the next word.
            let cut = &piece[..piece.len() - rest.len()];
            let touches = !input[from..].starts_with(char::is_whitespace);
            if touches || rest.is_empty() || cut.ends_with(' ') {
                piece = rest;
            }
            let emptied =
                |(open, close): &(char, char)| out.ends_with(*open) && piece.starts_with(*close);
            // A straight quote has no direction, so both must touch the token.
            let quoted = input[..cut_start].ends_with('"') && input[cut_end..].starts_with('"');
            if BRACKETS.iter().any(emptied) || (quoted && emptied(&('"', '"'))) {
                out.pop();
                out.truncate(out.trim_end().len());
                let mut rest = piece.chars();
                rest.next();
                piece = rest.as_str().trim_start();
            }
        }
        last_cut = Some((start, end));
        if piece.is_empty() {
            continue;
        }
        // French writes "demain !" with a space, which stays.
        let ends = !input[from..].starts_with(char::is_whitespace)
            && piece.starts_with(['.', ';', ':', '!', '?', ')', ']', '}']);
        if ends {
            out.truncate(out.trim_end_matches(',').len());
        }
        if !out.is_empty() && !out.ends_with(['(', '[', '{']) && !ends && !piece.starts_with(',') {
            out.push(' ');
        }
        out.push_str(piece);
    }
    if !removed.is_empty() {
        out.truncate(out.trim_end_matches([',', ' ']).len());
    }
    out
}

/// A name, prepared for matching.
struct Name<'a> {
    id: &'a str,
    kind: TokenKind,
    /// The name as typed in full, folded and with single spaces.
    folded: String,
    /// Only the letters and digits.
    letters: String,
    /// The lengths of `letters` at which a word of the name ends.
    breaks: Vec<usize>,
}

struct Names<'a>(Vec<Name<'a>>);

/// The position after a name, and the names that match it.
type Found<'w, 'n> = (Cursor<'w>, Vec<&'n Name<'n>>);

impl<'a> Names<'a> {
    fn new(context: &'a Context) -> Self {
        let candidates = |candidates: &'a [Candidate], kind: TokenKind| {
            candidates
                .iter()
                .map(move |c| (c.id.as_str(), c.name.as_str(), kind.clone()))
        };
        let people = context.people.iter().map(|person| {
            let kind = match person.kind {
                PersonKind::Human => TokenKind::Assignee,
                PersonKind::Bot => TokenKind::Delegate,
            };
            (person.id.as_str(), person.name.as_str(), kind)
        });
        let names = candidates(&context.projects, TokenKind::Project)
            .chain(candidates(&context.labels, TokenKind::Label))
            .chain(people)
            .map(|(id, name, kind)| {
                let folded = fold(name);
                let mut name = Name {
                    id,
                    kind,
                    letters: String::new(),
                    breaks: Vec::new(),
                    folded: folded.split_whitespace().collect::<Vec<_>>().join(" "),
                };
                for part in folded.split(|c: char| !c.is_alphanumeric()) {
                    name.letters.push_str(part);
                    name.breaks.push(name.letters.len());
                }
                name
            });
        Self(names.collect())
    }

    /// Reads the longest name after `#`, `@` or `+`.
    fn reference(&self, c: &mut Cursor) -> Option<What> {
        c.peek()?;
        // Not the folded text: it drops a stray accent before the sigil.
        let sigil = c.words[c.at].text.chars().next()?;
        let of_sigil = |kind: &TokenKind| match sigil {
            '#' => *kind == TokenKind::Project,
            '@' => *kind == TokenKind::Label,
            '+' => matches!(kind, TokenKind::Assignee | TokenKind::Delegate),
            _ => false,
        };
        if !matches!(sigil, '#' | '@' | '+') || c.words[c.at].text.len() == 1 {
            return None;
        }
        let names: Vec<&Name> = self.0.iter().filter(|name| of_sigil(&name.kind)).collect();

        // A complete name wins over a loose one of the same length.
        let full = Self::full_name(*c, names.clone());
        let loose = Self::loose_name(*c, names);
        let best = if full.0.at >= loose.0.at && !full.1.is_empty() {
            full
        } else {
            loose
        };
        *c = best.0;
        let kind = best
            .1
            .first()
            .map_or(TokenKind::Label, |name| name.kind.clone());
        let ids = best.1.iter().map(|name| name.id.to_owned()).collect();
        Some(What::Reference(kind, ids))
    }

    /// The longest name that the line spells in full, punctuation included, as
    /// in "#Q1: Plan". The chips of the apps write names this way.
    fn full_name<'w, 'n>(mut c: Cursor<'w>, mut names: Vec<&'n Name<'n>>) -> Found<'w, 'n> {
        let mut best = (c, Vec::new());
        let mut typed = String::new();
        for (i, word) in c.words[c.at..].iter().enumerate() {
            if word.plain {
                break;
            }
            if i == 0 {
                typed.push_str(&fold(&word.text[1..]));
            } else {
                typed.push(' ');
                typed.push_str(&fold(word.lead));
                typed.push_str(&fold(word.text));
            }
            names.retain(|name| name.folded.starts_with(&typed));
            if names.is_empty() {
                break;
            }
            c.at += 1;
            // Punctuation can be long, so read no more of it than a name has.
            let longest = names.iter().map(|name| name.folded.len()).max();
            let ends = word.tail.char_indices().map(|(at, c)| at + c.len_utf8());
            let ends = ends.take_while(|end| Some(typed.len() + end) <= longest);
            for tail_read in std::iter::once(0).chain(ends) {
                let name = typed.clone() + &word.tail[..tail_read];
                let matches: Vec<_> = names.iter().copied().filter(|n| n.folded == name).collect();
                if !matches.is_empty() {
                    best = (c, matches);
                    best.0.tail_read = tail_read;
                }
            }
            typed.push_str(word.tail);
        }
        best
    }

    /// The longest name whose letters match: "#mobileapp" is "Mobile App", and
    /// "#Dorure" is "🪙 Dorure". When nothing matches, the first word stands alone.
    fn loose_name<'w, 'n>(mut c: Cursor<'w>, mut names: Vec<&'n Name<'n>>) -> Found<'w, 'n> {
        let mut best: Option<(Cursor, Vec<&Name>)> = None;
        let mut letters = String::new();
        while let Some(text) = c.next() {
            let stop = (c, Vec::new());
            // A typed space must fall on a word break of the name, so that
            // "#Home work" never means "Homework".
            letters.extend(text.chars().filter(|c| c.is_alphanumeric()));
            names.retain(|name| {
                name.letters.starts_with(&letters) && name.breaks.contains(&letters.len())
            });
            if names.is_empty() || !text.contains(char::is_alphanumeric) {
                best.get_or_insert(stop);
                break;
            }
            let matches: Vec<_> = names
                .iter()
                .copied()
                .filter(|name| name.letters == letters)
                .collect();
            if best.is_none() || !matches.is_empty() {
                best = Some((c, matches));
            }
        }
        best.unwrap_or((c, Vec::new()))
    }
}
