//! The shared table of quick-add lines, in English and French.

// clippy.toml allows `unwrap` only inside `#[test]` functions, not in their helpers.
#![allow(clippy::unwrap_used)]
// A table of cases is one function.
#![allow(clippy::too_many_lines)]

use std::fmt::Write as _;

use dorure_core::quickadd::{
    Candidate, Context, Person, PersonKind, QuickAdd, Span, TokenKind, parse, rebase_plain,
};
use jiff::{ToSpan as _, civil::DateTime};
use proptest::prelude::*;

/// Thursday 2026-12-31, 14:00.
fn now() -> DateTime {
    at(2026, 12, 31, 14)
}

fn at(year: i16, month: i8, day: i8, hour: i8) -> DateTime {
    jiff::civil::date(year, month, day).at(hour, 0, 0, 0)
}

fn context() -> Context {
    let candidates = |names: &[(&str, &str)]| {
        names
            .iter()
            .map(|(id, name)| Candidate {
                id: (*id).into(),
                name: (*name).into(),
            })
            .collect()
    };
    let person = |id: &str, name: &str, kind| Person {
        id: id.into(),
        name: name.into(),
        kind,
    };
    Context {
        now: now(),
        projects: candidates(&[
            ("dorure", "🪙 Dorure"),
            ("mobile", "Mobile"),
            ("mobile-app", "Mobile App"),
            ("home", "Home"),
            ("homework", "Homework"),
            ("admin1", "Admin"),
            ("admin2", "Admin"),
            ("fire", "🔥"),
            ("old", "Home (old)"),
            ("plan", "Q1: Plan!"),
        ]),
        labels: candidates(&[
            ("fix", "🐛 Fix"),
            ("research", "Research"),
            ("sante", "Santé"),
            ("c", "C"),
            ("cpp", "C++"),
        ]),
        people: vec![
            person("orca", "Orca", PersonKind::Bot),
            person("spicy", "Spicy Specer", PersonKind::Bot),
            person("ines", "Inès Morel", PersonKind::Human),
            person("olivier", "Olivier", PersonKind::Human),
        ],
        plain: vec![],
    }
}

/// One line per result, so that a failing row reads like its expectation.
fn show(result: &QuickAdd) -> String {
    let mut out = result.title.clone();
    let mut field = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            write!(out, " | {name} {value}").unwrap();
        }
    };
    let moment = |moment: Option<dorure_core::quickadd::Moment>| {
        moment.map(|m| match m.time {
            Some(time) => format!("{} {}", m.date, time.strftime("%H:%M")),
            None => m.date.to_string(),
        })
    };
    field("#", result.project.clone());
    for label in &result.labels {
        field("@", Some(label.clone()));
    }
    field("assignee", result.assignee.clone());
    field("delegate", result.delegate.clone());
    field("", result.priority.map(|p| format!("{p:?}")));
    field("start", moment(result.start));
    field("due", moment(result.due));
    if let Some(recurrence) = &result.recurrence {
        let name = if recurrence.from_completion {
            "repeat!"
        } else {
            "repeat"
        };
        field(name, Some(recurrence.rule.to_string()));
    }
    out
}

fn check(cases: &[(&str, &str)], context: &Context) {
    let failures: Vec<_> = cases
        .iter()
        .filter_map(|(input, expected)| {
            let actual = show(&parse(input, context));
            (actual != *expected)
                .then(|| format!("{input:?}\n  expected {expected}\n  actual   {actual}"))
        })
        .collect();
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn references_and_priority() {
    check(
        &[
            // The line that the shared Argent flow types.
            (
                "Fix login #Dorure @Fix +Orca demain 9h p1",
                "Fix login | # dorure | @ fix | delegate orca |  P1 | due 2027-01-01 09:00",
            ),
            (
                "Fix login #dorure @Research +SpicySpecer tomorrow",
                "Fix login | # dorure | @ research | delegate spicy | due 2027-01-01",
            ),
            ("Call +Olivier", "Call | assignee olivier"),
            ("Call +ines morel", "Call | assignee ines"),
            ("Call +InesMorel", "Call | assignee ines"),
            ("Call +Inès-Morel", "Call | assignee ines"),
            // Decomposed accents, as macOS can produce them.
            ("Call +Ine\u{300}s Morel", "Call | assignee ines"),
            (
                "Review +Olivier +Orca",
                "Review | assignee olivier | delegate orca",
            ),
            (
                "Review +Orca +Spicy Specer",
                "Review +Orca | delegate spicy",
            ),
            ("Ship #Mobile app crash", "Ship crash | # mobile-app"),
            ("Ship #Mobile crash", "Ship crash | # mobile"),
            ("Ship #mobileapp", "Ship | # mobile-app"),
            ("Ship #mobile-app", "Ship | # mobile-app"),
            ("#Mobile, app crash", "app crash | # mobile"),
            ("#Home work on the report", "work on the report | # home"),
            ("#Homework report", "report | # homework"),
            ("Burn #🔥", "Burn | # fire"),
            ("Ship #🪙 Dorure now", "Ship now | # dorure"),
            ("Ship #Dorure - now", "Ship - now | # dorure"),
            ("Ship #Mobile - app crash", "Ship - app crash | # mobile"),
            ("Ship #Mobile (app crash)", "Ship (app crash) | # mobile"),
            ("Ship (#Mobile app) now", "Ship now | # mobile-app"),
            (
                "Paint #Home (old) tomorrow",
                "Paint | # old | due 2027-01-01",
            ),
            ("Paint #home old", "Paint | # old"),
            ("Paint #Home (new)", "Paint (new) | # home"),
            (
                "Write #Q1: Plan! tomorrow",
                "Write | # plan | due 2027-01-01",
            ),
            ("Write #q1 plan.", "Write. | # plan"),
            ("Write #Q1: Pla", "Write #Q1: Pla"),
            ("Burn #🔥 Dorure cleanup", "Burn Dorure cleanup | # fire"),
            ("#Home #Mobile ship", "#Home ship | # mobile"),
            // Two projects share the name, so the parser picks neither.
            ("Pay #Admin", "Pay #Admin"),
            ("Fix #123", "Fix #123"),
            ("Ping @nobody and +nobody", "Ping @nobody and +nobody"),
            ("Learn @C", "Learn | @ c"),
            ("Learn @C++", "Learn | @ cpp"),
            ("Learn @c++ @c", "Learn | @ cpp | @ c"),
            ("RDV @sante @fix", "RDV | @ sante | @ fix"),
            ("RDV @santé @Santé", "RDV | @ sante"),
            ("Mail me@fix.com", "Mail me@fix.com"),
            ("Learn C++ now", "Learn C++ now"),
            ("# title", "# title"),
            ("\u{301}#Mobile", "\u{301}#Mobile"),
            ("Ship (#Mobile)", "Ship | # mobile"),
            ("Ship P1", "Ship |  P1"),
            ("p2 Ship", "Ship |  P2"),
            ("Ship p3", "Ship |  P3"),
            ("Ship p4.", "Ship. |  P4"),
            ("Ship p5", "Ship p5"),
            ("Ship p0 mp3 p12", "Ship p0 mp3 p12"),
            ("Move p1 to p2", "Move p1 to |  P2"),
        ],
        &context(),
    );
}

#[test]
fn english_dates() {
    check(
        &[
            ("Call today", "Call | due 2026-12-31"),
            ("Call tomorrow", "Call | due 2027-01-01"),
            ("Call Tomorrow!", "Call! | due 2027-01-01"),
            ("Call tomorrow 9am", "Call | due 2027-01-01 09:00"),
            ("Call tomorrow at 9", "Call | due 2027-01-01 09:00"),
            ("Call tomorrow at 9:30 pm", "Call | due 2027-01-01 21:30"),
            ("Call 9pm tomorrow", "Call | due 2027-01-01 21:00"),
            ("Call tomorrow morning", "Call | due 2027-01-01 09:00"),
            ("Call tomorrow noon", "Call | due 2027-01-01 12:00"),
            ("Call at noon", "Call | due 2027-01-01 12:00"),
            ("Call monday evening", "Call | due 2027-01-04 19:00"),
            (
                "Call Bob tomorrow morning at 10am",
                "Call Bob | due 2027-01-01 10:00",
            ),
            ("Dinner tonight at 8", "Dinner | due 2026-12-31 20:00"),
            ("Dinner at 8 tonight", "Dinner | due 2026-12-31 20:00"),
            (
                "Dinner tomorrow evening at 8",
                "Dinner | due 2027-01-01 20:00",
            ),
            ("Dinner tomorrow night", "Dinner | due 2027-01-01 19:00"),
            ("Dinner tomorrow at 7 p.m.", "Dinner | due 2027-01-01 19:00"),
            (
                "Dinner friday at 7:30 p.m. sharp",
                "Dinner sharp | due 2027-01-01 19:30",
            ),
            ("Join a 9:30 call", "Join a call | due 2027-01-01 09:30"),
            ("Dentist mar 5", "Dentist | due 2027-03-05"),
            ("Dentist mar 8", "Dentist | due 2027-03-08"),
            ("Dentist mar 5 2027", "Dentist | due 2027-03-05"),
            ("Dentist due mar 20", "Dentist | due 2027-03-20"),
            ("Meeting due monday 11/1", "Meeting | due 2027-01-11"),
            ("Invite monday 4 people", "Invite 4 people | due 2027-01-04"),
            ("Pay on the 15th of next month", "Pay | due 2027-01-15"),
            ("Ship start (monday)", "Ship start | due 2027-01-04"),
            (
                "Release tomorrow night at 2am",
                "Release | due 2027-01-02 02:00",
            ),
            ("Dinner sat night", "Dinner | due 2027-01-02 19:00"),
            ("Yoga mon morning", "Yoga | due 2027-01-04 09:00"),
            (
                "Dinner friday the 15th at 8pm",
                "Dinner | due 2027-01-15 20:00",
            ),
            ("Meeting monday 18th", "Meeting | due 2027-01-18"),
            ("Meeting monday 19th", "Meeting 19th | due 2027-01-04"),
            (
                "Move monday 10am meeting to tuesday",
                "Move monday 10am meeting to | due 2027-01-05",
            ),
            (
                "Prepare monday morning meeting tomorrow",
                "Prepare monday morning meeting | due 2027-01-01",
            ),
            ("Dentist mon at 9", "Dentist | due 2027-01-04 09:00"),
            ("Meet next week on thursday", "Meet | due 2027-01-07"),
            (
                "Meet next week on fri at 3pm",
                "Meet | due 2027-01-08 15:00",
            ),
            (
                "Lunch tomorrow noon at 11:30",
                "Lunch | due 2027-01-01 11:30",
            ),
            (
                "Call tomorrow at 8 in the evening",
                "Call | due 2027-01-01 20:00",
            ),
            (
                "Send the friday newsletter at 5pm tomorrow",
                "Send the friday newsletter | due 2027-01-01 17:00",
            ),
            ("Tomorrow :tada: launch", ":tada: launch | due 2027-01-01"),
            ("Ship by end of month", "Ship | due 2026-12-31"),
            ("Finish by noon", "Finish | due 2027-01-01 12:00"),
            ("Pay the 1st of january", "Pay | due 2027-01-01"),
            (
                "Review the monday report",
                "Review the report | due 2027-01-04",
            ),
            ("Do it next month on the 5th", "Do it | due 2027-01-05"),
            (
                "Backup next month on the 20th at 9am",
                "Backup | due 2027-01-20 09:00",
            ),
            (
                "Send next month 3 invoices",
                "Send 3 invoices | due 2027-01-01",
            ),
            ("Call tomorrow at 9.30am", "Call | due 2027-01-01 09:30"),
            ("Call tomorrow 6.30 pm", "Call | due 2027-01-01 18:30"),
            (
                "Ship version 9.30 tomorrow",
                "Ship version 9.30 | due 2027-01-01",
            ),
            ("Party tonight at 1", "Party | due 2027-01-01 01:00"),
            ("Party friday night at 1am", "Party | due 2027-01-02 01:00"),
            ("Pay on the 5th next month", "Pay | due 2027-01-05"),
            (
                "Meet tomorrow at 4 in the evening",
                "Meet | due 2027-01-01 16:00",
            ),
            ("Party tonight at 1am", "Party | due 2027-01-01 01:00"),
            ("Party tonight at 9pm", "Party | due 2026-12-31 21:00"),
            ("Call at 9 tomorrow", "Call | due 2027-01-01 09:00"),
            ("Call at 9", "Call at 9"),
            ("Call Sam at 5pm", "Call Sam | due 2026-12-31 17:00"),
            ("Call Sam 5pm", "Call Sam | due 2026-12-31 17:00"),
            (
                "Lunch with Sam at noon",
                "Lunch with Sam | due 2027-01-01 12:00",
            ),
            ("Lunch with Sam 5 jan", "Lunch with Sam | due 2027-01-05"),
            ("Call Bob friday next week", "Call Bob | due 2027-01-08"),
            ("Call back in 1h30", "Call back | due 2026-12-31 15:30"),
            ("Call tonight", "Call | due 2026-12-31 19:00"),
            ("Call the day after tomorrow", "Call | due 2027-01-02"),
            ("Call day after tomorrow", "Call | due 2027-01-02"),
            ("Call 12am", "Call | due 2027-01-01 00:00"),
            ("Call 12pm", "Call | due 2027-01-01 12:00"),
            ("Call 4pm", "Call | due 2026-12-31 16:00"),
            ("Call 1:05pm", "Call | due 2027-01-01 13:05"),
            ("Call 16:45", "Call | due 2026-12-31 16:45"),
            ("Call 13pm", "Call 13pm"),
            ("Call 25:00", "Call 25:00"),
            ("Join a 9am call", "Join a call | due 2027-01-01 09:00"),
            ("Call monday", "Call | due 2027-01-04"),
            ("Call on monday", "Call | due 2027-01-04"),
            ("Call thursday", "Call | due 2027-01-07"),
            ("Call this thursday", "Call | due 2026-12-31"),
            ("Call fri", "Call | due 2027-01-01"),
            ("Call next friday", "Call | due 2027-01-08"),
            ("Call next mon", "Call | due 2027-01-04"),
            ("Call mon 9am", "Call | due 2027-01-04 09:00"),
            ("Call on sat", "Call | due 2027-01-02"),
            ("The cat sat in the sun", "The cat sat in the sun"),
            ("Fix bug from last friday", "Fix bug from last friday"),
            ("Trip this weekend", "Trip | due 2027-01-02"),
            ("Trip next weekend", "Trip | due 2027-01-09"),
            ("Plan weekend trip", "Plan weekend trip"),
            ("Call next week", "Call | due 2027-01-04"),
            ("Call next month", "Call | due 2027-01-01"),
            ("Call next year", "Call | due 2027-01-01"),
            ("Call in 3 days", "Call | due 2027-01-03"),
            ("Call in a week", "Call | due 2027-01-07"),
            ("Call in two weeks", "Call | due 2027-01-14"),
            ("Call in 2 months", "Call | due 2027-02-28"),
            ("Call in 1 year", "Call | due 2027-12-31"),
            ("Call in 2 hours", "Call | due 2026-12-31 16:00"),
            ("Call in 30min", "Call | due 2026-12-31 14:30"),
            ("Call in 11h", "Call | due 2027-01-01 01:00"),
            ("Put it in 3 boxes", "Put it in 3 boxes"),
            ("Call jan 5", "Call | due 2027-01-05"),
            ("Call January 5th, 2028", "Call | due 2028-01-05"),
            ("Call 5 jan", "Call | due 2027-01-05"),
            ("Call 5th of January 2028", "Call | due 2028-01-05"),
            ("Call dec 30", "Call | due 2027-12-30"),
            ("Call dec 31", "Call | due 2026-12-31"),
            ("Call feb 29", "Call | due 2028-02-29"),
            ("Call feb 30", "Call feb 30"),
            ("Call Friday, 8 Jan", "Call | due 2027-01-08"),
            ("Call on the 15th", "Call | due 2027-01-15"),
            ("The 5th element", "The 5th element"),
            ("On the second floor", "On the second floor"),
            ("I may 5", "I | due 2027-05-05"),
            ("I may go", "I may go"),
            ("Call 2027-02-03", "Call | due 2027-02-03"),
            ("Call 2027-02-30", "Call 2027-02-30"),
            ("Call 25/12/2027", "Call | due 2027-12-25"),
            ("Call 12/25/2027", "Call | due 2027-12-25"),
            ("Buy 1/2 kg", "Buy 1/2 kg"),
            // The last date wins. The other one stays in the title.
            (
                "Review monday report tomorrow",
                "Review monday report | due 2027-01-01",
            ),
            ("tomorrow", " | due 2027-01-01"),
            (
                "Buy milk, tomorrow, bread",
                "Buy milk, bread | due 2027-01-01",
            ),
            ("Buy milk, tomorrow", "Buy milk | due 2027-01-01"),
            ("Tomorrow: send invoice", "send invoice | due 2027-01-01"),
            ("Buy milk, tomorrow.", "Buy milk. | due 2027-01-01"),
            (
                "Fix bug (#Mobile, tomorrow)",
                "Fix bug | # mobile | due 2027-01-01",
            ),
            ("Fix \"tomorrow\" [p1]", "Fix |  P1 | due 2027-01-01"),
            (
                "Say \"hi\" tomorrow \"yes\"",
                "Say \"hi\" \"yes\" | due 2027-01-01",
            ),
            ("Buy milk (tomorrow)", "Buy milk | due 2027-01-01"),
        ],
        &context(),
    );
}

#[test]
fn french_dates() {
    check(
        &[
            ("Appeler aujourd'hui", "Appeler | due 2026-12-31"),
            ("Appeler aujourd’hui", "Appeler | due 2026-12-31"),
            ("Appeler demain", "Appeler | due 2027-01-01"),
            ("Appeler demain 9h", "Appeler | due 2027-01-01 09:00"),
            ("Appeler demain à 9h30", "Appeler | due 2027-01-01 09:30"),
            ("Appeler demain a 9h", "Appeler | due 2027-01-01 09:00"),
            ("Appeler demain 14 h", "Appeler | due 2027-01-01 14:00"),
            ("Appeler demain matin", "Appeler | due 2027-01-01 09:00"),
            ("Appeler demain midi", "Appeler | due 2027-01-01 12:00"),
            ("Appeler à midi", "Appeler | due 2027-01-01 12:00"),
            ("Acheter un clavier midi", "Acheter un clavier midi"),
            ("Appeler lundi après-midi", "Appeler | due 2027-01-04 14:00"),
            (
                "Appeler demain matin à 8h",
                "Appeler | due 2027-01-01 08:00",
            ),
            ("Dîner demain soir à 20h", "Dîner | due 2027-01-01 20:00"),
            ("Dîner à 20h demain soir", "Dîner | due 2027-01-01 20:00"),
            ("Dîner ce soir à 8h", "Dîner | due 2026-12-31 20:00"),
            (
                "Réunion demain à 14 heures",
                "Réunion | due 2027-01-01 14:00",
            ),
            ("Réunion à 14 heures", "Réunion | due 2027-01-01 14:00"),
            (
                "Réunion demain 9 heures 30",
                "Réunion | due 2027-01-01 09:30",
            ),
            ("Travailler 2 heures", "Travailler 2 heures"),
            (
                "Faire 1h de sport demain",
                "Faire 1h de sport | due 2027-01-01",
            ),
            ("Travailler 2h sur le projet", "Travailler 2h sur le projet"),
            ("RDV lundi 11/1 à 9h", "RDV | due 2027-01-11 09:00"),
            ("RDV vendredi 15/01 14h", "RDV | due 2027-01-15 14:00"),
            ("RDV lundi 11/01/2027", "RDV | due 2027-01-11"),
            ("RDV mar 5 à 9h", "RDV | due 2027-01-05 09:00"),
            ("RDV lun. 9h", "RDV | due 2027-01-04 09:00"),
            ("RDV le 5 janv. à 9h", "RDV | due 2027-01-05 09:00"),
            ("Payer le 15 du mois prochain", "Payer | due 2027-01-15"),
            ("Appeler demain !", "Appeler ! | due 2027-01-01"),
            ("Yoga sam matin", "Yoga | due 2027-01-02 09:00"),
            ("Ranger mon matin", "Ranger mon matin"),
            (
                "Préparer la réunion de lundi 9h demain",
                "Préparer la réunion de lundi 9h | due 2027-01-01",
            ),
            ("RDV la semaine prochaine vendredi", "RDV | due 2027-01-08"),
            ("RDV demain après midi", "RDV | due 2027-01-01 14:00"),
            ("RDV demain après midi à 3h", "RDV | due 2027-01-01 15:00"),
            (
                "Appeler demain à 8h du soir",
                "Appeler | due 2027-01-01 20:00",
            ),
            (
                "Appeler demain à 8h du matin",
                "Appeler | due 2027-01-01 08:00",
            ),
            ("« demain » appeler", "appeler | due 2027-01-01"),
            ("‘demain’ appeler", "appeler | due 2027-01-01"),
            ("Payer le dernier jour du mois", "Payer | due 2026-12-31"),
            ("Relancer dans 15j", "Relancer | due 2027-01-15"),
            ("Relancer dans quinze jours", "Relancer | due 2027-01-15"),
            ("RDV le mois prochain le 5", "RDV | due 2027-01-05"),
            ("Déjeuner ce midi", "Déjeuner | due 2026-12-31 12:00"),
            (
                "Déjeuner ce midi à 12h30",
                "Déjeuner | due 2026-12-31 12:30",
            ),
            (
                "Sortir ce soir à 1h du matin",
                "Sortir | due 2027-01-01 01:00",
            ),
            ("RDV demain à 4h du soir", "RDV | due 2027-01-01 16:00"),
            (
                "Dîner le mois prochain le 20 heures",
                "Dîner le 20 heures | due 2027-01-01",
            ),
            ("RDV demain à 9", "RDV | due 2027-01-01 09:00"),
            ("Appeler Sam à 18h", "Appeler Sam | due 2026-12-31 18:00"),
            ("Voir le jeu à 21h", "Voir le jeu | due 2026-12-31 21:00"),
            ("RDV sam 10h", "RDV | due 2027-01-02 10:00"),
            ("RDV ven à 14h", "RDV | due 2027-01-01 14:00"),
            ("RDV sam 2 janvier", "RDV | due 2027-01-02"),
            ("RDV lundi 4 à 9h", "RDV | due 2027-01-04 09:00"),
            ("RDV lundi 11", "RDV | due 2027-01-11"),
            ("RDV mardi de la semaine prochaine", "RDV | due 2027-01-05"),
            ("Rappeler dans 1h30", "Rappeler | due 2026-12-31 15:30"),
            ("Corriger le 2e bug", "Corriger le 2e bug"),
            ("Regarder le 20 heures", "Regarder le 20 heures"),
            ("Appeler ce soir", "Appeler | due 2026-12-31 19:00"),
            ("Appeler après-demain", "Appeler | due 2027-01-02"),
            ("Appeler après demain", "Appeler | due 2027-01-02"),
            ("Appeler 21h", "Appeler | due 2026-12-31 21:00"),
            ("Appeler 8h", "Appeler | due 2027-01-01 08:00"),
            ("Livrer sous 48h", "Livrer sous 48h"),
            ("Appeler lundi", "Appeler | due 2027-01-04"),
            ("Appeler Lundi 9h", "Appeler | due 2027-01-04 09:00"),
            ("Appeler vendredi prochain", "Appeler | due 2027-01-08"),
            ("Appeler ce vendredi", "Appeler | due 2027-01-01"),
            ("Appeler ven 14h", "Appeler | due 2027-01-01 14:00"),
            ("Appeler mon avocat", "Appeler mon avocat"),
            ("Cadeau pour mon père", "Cadeau pour mon père"),
            ("Acheter le jeu", "Acheter le jeu"),
            ("Voir la mer", "Voir la mer"),
            ("Partir ce week-end", "Partir | due 2027-01-02"),
            ("Partir le week-end prochain", "Partir | due 2027-01-09"),
            ("Appeler la semaine prochaine", "Appeler | due 2027-01-04"),
            ("Appeler le mois prochain", "Appeler | due 2027-01-01"),
            ("Appeler l'année prochaine", "Appeler | due 2027-01-01"),
            ("Appeler dans 3 jours", "Appeler | due 2027-01-03"),
            ("Appeler dans une semaine", "Appeler | due 2027-01-07"),
            ("Appeler dans deux mois", "Appeler | due 2027-02-28"),
            ("Appeler dans 2 heures", "Appeler | due 2026-12-31 16:00"),
            ("Ranger dans 3 boîtes", "Ranger dans 3 boîtes"),
            ("Appeler 5 janvier", "Appeler | due 2027-01-05"),
            ("Appeler le 5 janvier 2028", "Appeler | due 2028-01-05"),
            ("Appeler le 1er février", "Appeler | due 2027-02-01"),
            ("Appeler lundi 4 janvier", "Appeler | due 2027-01-04"),
            ("Appeler le 14 août à 18h", "Appeler | due 2027-08-14 18:00"),
            ("Appeler le 15", "Appeler | due 2027-01-15"),
            ("Payer le 5 du mois", "Payer | due 2027-01-05"),
            (
                "Corriger le bug de lundi dernier",
                "Corriger le bug de lundi dernier",
            ),
            ("Appeler le 25/12", "Appeler | due 2027-12-25"),
            ("Appeler 25/12/27", "Appeler | due 2027-12-25"),
        ],
        &context(),
    );
}

#[test]
fn start_and_due() {
    check(
        &[
            ("Ship start mon", "Ship | start 2027-01-04"),
            ("Ship début lundi", "Ship | start 2027-01-04"),
            ("Ship debut lun 9h", "Ship | start 2027-01-04 09:00"),
            ("Ship à partir de demain", "Ship | start 2027-01-01"),
            ("Ship à partir du 5 janvier", "Ship | start 2027-01-05"),
            ("Congés à partir du 20", "Congés | start 2027-01-20"),
            (
                "Congés à partir du mois prochain",
                "Congés | start 2027-01-01",
            ),
            ("Congés à partir de lundi", "Congés | start 2027-01-04"),
            (
                "Standup start 9am monday",
                "Standup | start 2027-01-04 09:00",
            ),
            (
                "Meeting monday starts at 9am",
                "Meeting | start 2027-01-04 09:00",
            ),
            ("Réunion début 9h lundi", "Réunion | start 2027-01-04 09:00"),
            (
                "Meeting monday starts at 9am due friday",
                "Meeting | start 2027-01-04 09:00 | due 2027-01-08",
            ),
            ("Finish by 5pm friday", "Finish | due 2027-01-01 17:00"),
            (
                "Meeting friday start 2pm end 3pm",
                "Meeting end 3pm | start 2027-01-01 14:00",
            ),
            (
                "Atelier vendredi début 14h fin 16h",
                "Atelier fin 16h | start 2027-01-01 14:00",
            ),
            (
                "Submit by 5pm friday after 3pm review",
                "Submit after 3pm review | due 2027-01-01 17:00",
            ),
            (
                "Party start friday night at 1am due friday",
                "Party | start 2027-01-02 01:00 | due 2027-01-01",
            ),
            ("Ship start: monday", "Ship | start 2027-01-04"),
            ("Ship début : lundi", "Ship | start 2027-01-04"),
            ("Ship by friday", "Ship | due 2027-01-01"),
            ("Ship by friday 5pm", "Ship | due 2027-01-01 17:00"),
            ("Ship due 25/12", "Ship | due 2027-12-25"),
            ("Ship pour vendredi", "Ship | due 2027-01-01"),
            ("Ship échéance mercredi", "Ship | due 2027-01-06"),
            (
                "Ship start mon due wed",
                "Ship | start 2027-01-04 | due 2027-01-06",
            ),
            (
                "Ship start mon 9am due wed 5pm",
                "Ship | start 2027-01-04 09:00 | due 2027-01-06 17:00",
            ),
            // Due follows the start, so this Friday is the one after Monday.
            (
                "Ship start monday due friday",
                "Ship | start 2027-01-04 | due 2027-01-08",
            ),
            (
                "Ship début lundi échéance vendredi",
                "Ship | start 2027-01-04 | due 2027-01-08",
            ),
            (
                "Ship tomorrow due friday",
                "Ship | start 2027-01-01 | due 2027-01-01",
            ),
            (
                "Ship friday start tomorrow",
                "Ship | start 2027-01-01 | due 2027-01-01",
            ),
            (
                "Ship sunday start tue due wed",
                "Ship sunday | start 2027-01-05 | due 2027-01-06",
            ),
            ("Start the engine", "Start the engine"),
            ("Pay the fee due", "Pay the fee due"),
            ("Ship start 9am", "Ship | start 2027-01-01 09:00"),
        ],
        &context(),
    );
}

#[test]
fn english_recurrence() {
    check(
        &[
            ("Run every day", "Run | due 2026-12-31 | repeat FREQ=DAILY"),
            (
                "Run every day 9am",
                "Run | due 2027-01-01 09:00 | repeat FREQ=DAILY",
            ),
            (
                "Run every day at 6pm",
                "Run | due 2026-12-31 18:00 | repeat FREQ=DAILY",
            ),
            (
                "Run every morning",
                "Run | due 2027-01-01 09:00 | repeat FREQ=DAILY",
            ),
            (
                "Run every other day",
                "Run | due 2026-12-31 | repeat FREQ=DAILY;INTERVAL=2",
            ),
            (
                "Run every 2nd day",
                "Run | due 2026-12-31 | repeat FREQ=DAILY;INTERVAL=2",
            ),
            (
                "Run every three days",
                "Run | due 2026-12-31 | repeat FREQ=DAILY;INTERVAL=3",
            ),
            (
                "Run every weekday",
                "Run | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Run every weekend",
                "Run | due 2027-01-02 | repeat FREQ=WEEKLY;BYDAY=SA,SU",
            ),
            (
                "Run every monday",
                "Run | due 2027-01-04 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Run every thursday",
                "Run | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=TH",
            ),
            (
                "Run every thursday 9am",
                "Run | due 2027-01-07 09:00 | repeat FREQ=WEEKLY;BYDAY=TH",
            ),
            (
                "Run every monday morning",
                "Run | due 2027-01-04 09:00 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Run every fri, mon and wed",
                "Run | due 2027-01-01 | repeat FREQ=WEEKLY;BYDAY=MO,WE,FR",
            ),
            (
                "Run every mon wed fri",
                "Run | due 2027-01-01 | repeat FREQ=WEEKLY;BYDAY=MO,WE,FR",
            ),
            (
                "Run every other tuesday",
                "Run | due 2027-01-05 | repeat FREQ=WEEKLY;INTERVAL=2;BYDAY=TU",
            ),
            (
                "Run every week",
                "Run | due 2026-12-31 | repeat FREQ=WEEKLY",
            ),
            (
                "Run every! 2 weeks",
                "Run | due 2026-12-31 | repeat! FREQ=WEEKLY;INTERVAL=2",
            ),
            (
                "Run every ! 2 weeks",
                "Run | due 2026-12-31 | repeat! FREQ=WEEKLY;INTERVAL=2",
            ),
            (
                "Run every! monday",
                "Run | due 2027-01-04 | repeat! FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Run every 2 weeks on monday",
                "Run | due 2027-01-04 | repeat FREQ=WEEKLY;INTERVAL=2;BYDAY=MO",
            ),
            (
                "Pay every month",
                "Pay | due 2026-12-31 | repeat FREQ=MONTHLY",
            ),
            (
                "Pay every quarter",
                "Pay | due 2026-12-31 | repeat FREQ=MONTHLY;INTERVAL=3",
            ),
            (
                "Pay every 15th",
                "Pay | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Pay every month on the 15th",
                "Pay | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Pay rent on the 15th of every month",
                "Pay rent | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Pay rent on the first of every month",
                "Pay rent | due 2027-01-01 | repeat FREQ=MONTHLY;BYMONTHDAY=1",
            ),
            (
                "Pay rent on the 15th every month",
                "Pay rent | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Pay every 1st day of the month",
                "Pay | due 2027-01-01 | repeat FREQ=MONTHLY;BYMONTHDAY=1",
            ),
            (
                "Pay every 15th day of the month",
                "Pay | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Pay on the last day of every month",
                "Pay | due 2026-12-31 | repeat FREQ=MONTHLY;BYMONTHDAY=-1",
            ),
            (
                "Run every second week",
                "Run | due 2026-12-31 | repeat FREQ=WEEKLY;INTERVAL=2",
            ),
            (
                "Every monday prepare friday 5pm demo",
                "prepare friday 5pm demo | due 2027-01-04 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Run every week monday",
                "Run | due 2027-01-04 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Pay every year jan 5",
                "Pay | due 2027-01-05 | repeat FREQ=YEARLY;BYMONTH=1;BYMONTHDAY=5",
            ),
            (
                "Take pills at 9 every day",
                "Take pills | due 2027-01-01 09:00 | repeat FREQ=DAILY",
            ),
            (
                "Lunch monday every 2 weeks",
                "Lunch | due 2027-01-04 | repeat FREQ=WEEKLY;INTERVAL=2;BYDAY=MO",
            ),
            (
                "Birthday Paul march 3 every year",
                "Birthday Paul | due 2027-03-03 | repeat FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=3",
            ),
            (
                "Hike every other weekend",
                "Hike | due 2027-01-02 | repeat FREQ=WEEKLY;INTERVAL=2;BYDAY=SA,SU",
            ),
            (
                "Pay every month the 25th",
                "Pay | due 2027-01-25 | repeat FREQ=MONTHLY;BYMONTHDAY=25",
            ),
            (
                "Gym monday 9am every week",
                "Gym | due 2027-01-04 09:00 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Pay every month 15th",
                "Pay | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Run every third day",
                "Run | due 2026-12-31 | repeat FREQ=DAILY;INTERVAL=3",
            ),
            (
                "Run every monday to friday",
                "Run | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Standup every mon to fri 9am",
                "Standup | due 2027-01-01 09:00 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Standup every monday through friday",
                "Standup | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Standup every monday - friday",
                "Standup | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Standup every mon-fri",
                "Standup | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Gym every tue/thu",
                "Gym | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=TU,TH",
            ),
            (
                "Watch every fri to mon",
                "Watch | due 2027-01-01 | repeat FREQ=WEEKLY;BYDAY=MO,FR,SA,SU",
            ),
            (
                "Report every monday to Paul",
                "Report to Paul | due 2027-01-04 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Gym every sat, mon to wed",
                "Gym | due 2027-01-02 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,SA",
            ),
            (
                "Gym every sunday and tuesday to thursday",
                "Gym | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=TU,WE,TH,SU",
            ),
            (
                "Call each monday",
                "Call | due 2027-01-04 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Pay rent the 1st of every month",
                "Pay rent | due 2027-01-01 | repeat FREQ=MONTHLY;BYMONTHDAY=1",
            ),
            (
                "Review first monday of every month",
                "Review | due 2027-01-04 | repeat FREQ=MONTHLY;BYDAY=1MO",
            ),
            (
                "Pay every 5th friday",
                "Pay | due 2027-01-29 | repeat FREQ=MONTHLY;BYDAY=5FR",
            ),
            (
                "Take pills every evening at 8",
                "Take pills | due 2026-12-31 20:00 | repeat FREQ=DAILY",
            ),
            (
                "Standup every monday morning at 10am",
                "Standup | due 2027-01-04 10:00 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Pay every last day of the month",
                "Pay | due 2026-12-31 | repeat FREQ=MONTHLY;BYMONTHDAY=-1",
            ),
            (
                "Pay every first monday of the month",
                "Pay | due 2027-01-04 | repeat FREQ=MONTHLY;BYDAY=1MO",
            ),
            (
                "Pay every last friday",
                "Pay | due 2027-01-29 | repeat FREQ=MONTHLY;BYDAY=-1FR",
            ),
            (
                "Pay every year",
                "Pay | due 2026-12-31 | repeat FREQ=YEARLY",
            ),
            (
                "Pay every jan 5",
                "Pay | due 2027-01-05 | repeat FREQ=YEARLY;BYMONTH=1;BYMONTHDAY=5",
            ),
            (
                "Pay every year on 5 jan",
                "Pay | due 2027-01-05 | repeat FREQ=YEARLY;BYMONTH=1;BYMONTHDAY=5",
            ),
            ("Pay every 31 feb", "Pay every 31 feb"),
            ("Pay every 0 days", "Pay every 0 days"),
            ("Fix every bug", "Fix every bug"),
            ("Write daily report", "Write daily report"),
            (
                "Every friday review monday deck",
                "review monday deck | due 2027-01-01 | repeat FREQ=WEEKLY;BYDAY=FR",
            ),
            // The approved date sheet shows these two lines.
            (
                "every monday 9am, due wednesday",
                " | start 2027-01-04 09:00 | due 2027-01-06 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "tous les lundis 9h, échéance mercredi",
                " | start 2027-01-04 09:00 | due 2027-01-06 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            // The start date is the lower bound of the series.
            (
                "Run every monday starting 5 jan",
                "Run | start 2027-01-11 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Run every 2 weeks 9am start 5 jan",
                "Run | start 2027-01-05 09:00 | repeat FREQ=WEEKLY;INTERVAL=2",
            ),
            (
                "Run every monday by 5pm",
                "Run | due 2027-01-04 17:00 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
        ],
        &context(),
    );
}

#[test]
fn french_recurrence() {
    check(
        &[
            (
                "Courir tous les jours",
                "Courir | due 2026-12-31 | repeat FREQ=DAILY",
            ),
            (
                "Courir chaque jour à 7h",
                "Courir | due 2027-01-01 07:00 | repeat FREQ=DAILY",
            ),
            (
                "Courir tous les matins",
                "Courir | due 2027-01-01 09:00 | repeat FREQ=DAILY",
            ),
            (
                "Courir chaque soir",
                "Courir | due 2026-12-31 19:00 | repeat FREQ=DAILY",
            ),
            (
                "Courir tous les 2 jours",
                "Courir | due 2026-12-31 | repeat FREQ=DAILY;INTERVAL=2",
            ),
            (
                "Courir un jour sur deux",
                "Courir | due 2026-12-31 | repeat FREQ=DAILY;INTERVAL=2",
            ),
            (
                "Courir tous les jours ouvrés",
                "Courir | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Courir tous les week-ends",
                "Courir | due 2027-01-02 | repeat FREQ=WEEKLY;BYDAY=SA,SU",
            ),
            (
                "Courir tous les lundis",
                "Courir | due 2027-01-04 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Courir chaque lundi",
                "Courir | due 2027-01-04 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Courir tous les lundis et jeudis",
                "Courir | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=MO,TH",
            ),
            (
                "Courir tous les lun, mer et ven 18h",
                "Courir | due 2027-01-01 18:00 | repeat FREQ=WEEKLY;BYDAY=MO,WE,FR",
            ),
            (
                "Courir un lundi sur deux",
                "Courir | due 2027-01-04 | repeat FREQ=WEEKLY;INTERVAL=2;BYDAY=MO",
            ),
            (
                "Courir une semaine sur deux le mardi",
                "Courir | due 2027-01-05 | repeat FREQ=WEEKLY;INTERVAL=2;BYDAY=TU",
            ),
            ("Tester chaque jeu", "Tester chaque jeu"),
            (
                "Courir toutes les semaines",
                "Courir | due 2026-12-31 | repeat FREQ=WEEKLY",
            ),
            (
                "Courir toutes les 2 semaines le lundi",
                "Courir | due 2027-01-04 | repeat FREQ=WEEKLY;INTERVAL=2;BYDAY=MO",
            ),
            (
                "Courir toutes les ! 2 semaines",
                "Courir | due 2026-12-31 | repeat! FREQ=WEEKLY;INTERVAL=2",
            ),
            (
                "Courir chaque! semaine",
                "Courir | due 2026-12-31 | repeat! FREQ=WEEKLY",
            ),
            (
                "Payer tous les mois",
                "Payer | due 2026-12-31 | repeat FREQ=MONTHLY",
            ),
            (
                "Payer tous les trimestres",
                "Payer | due 2026-12-31 | repeat FREQ=MONTHLY;INTERVAL=3",
            ),
            (
                "Payer tous les 15 du mois",
                "Payer | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Payer le 15 de chaque mois",
                "Payer | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Payer tous les mois le 15",
                "Payer | due 2027-01-15 | repeat FREQ=MONTHLY;BYMONTHDAY=15",
            ),
            (
                "Payer le premier lundi du mois",
                "Payer | due 2027-01-04 | repeat FREQ=MONTHLY;BYDAY=1MO",
            ),
            (
                "Payer chaque dernier vendredi du mois",
                "Payer | due 2027-01-29 | repeat FREQ=MONTHLY;BYDAY=-1FR",
            ),
            (
                "Payer tous les ans",
                "Payer | due 2026-12-31 | repeat FREQ=YEARLY",
            ),
            (
                "Payer tous les 5 janvier",
                "Payer | due 2027-01-05 | repeat FREQ=YEARLY;BYMONTH=1;BYMONTHDAY=5",
            ),
            (
                "Payer tous les ans le 1er mars",
                "Payer | due 2027-03-01 | repeat FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=1",
            ),
            (
                "Courir tous les lundis à partir du 5 janvier",
                "Courir | start 2027-01-11 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Courir tous les lundis à partir du 15",
                "Courir | start 2027-01-18 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Payer le premier de chaque mois",
                "Payer | due 2027-01-01 | repeat FREQ=MONTHLY;BYMONTHDAY=1",
            ),
            (
                "Payer le 5 tous les mois",
                "Payer | due 2027-01-05 | repeat FREQ=MONTHLY;BYMONTHDAY=5",
            ),
            (
                "Réunion à 9 tous les lundis",
                "Réunion | due 2027-01-04 09:00 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Anniversaire Paul le 3 mars tous les ans",
                "Anniversaire Paul | due 2027-03-03 | repeat FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=3",
            ),
            (
                "Courir toutes les 2 semaines le lundi et le jeudi",
                "Courir | due 2026-12-31 | repeat FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TH",
            ),
            (
                "Yoga lundi 18h toutes les semaines",
                "Yoga | due 2027-01-04 18:00 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            (
                "Réunion chaque 3e jeudi",
                "Réunion | due 2027-01-21 | repeat FREQ=MONTHLY;BYDAY=3TH",
            ),
            (
                "Club tous les 2e mardis du mois",
                "Club | due 2027-01-12 | repeat FREQ=MONTHLY;BYDAY=2TU",
            ),
            (
                "Club tous les 2èmes mardis du mois",
                "Club | due 2027-01-12 | repeat FREQ=MONTHLY;BYDAY=2TU",
            ),
            (
                "Réunion tous les mois le 2e mardi",
                "Réunion | due 2027-01-12 | repeat FREQ=MONTHLY;BYDAY=2TU",
            ),
            (
                "Réunion le 2e mardi de chaque mois à 18h",
                "Réunion | due 2027-01-12 18:00 | repeat FREQ=MONTHLY;BYDAY=2TU",
            ),
            (
                "Club le 3ème jeudi du mois à 19h",
                "Club | due 2027-01-21 19:00 | repeat FREQ=MONTHLY;BYDAY=3TH",
            ),
            (
                "Courir tous les 2e jours",
                "Courir | due 2026-12-31 | repeat FREQ=DAILY;INTERVAL=2",
            ),
            (
                "Point tous les lundis au vendredi 9h",
                "Point | due 2027-01-01 09:00 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Point tous les jours du lundi au vendredi",
                "Point | due 2026-12-31 | repeat FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            ),
            (
                "Payer tous les jours du pain",
                "Payer du pain | due 2026-12-31 | repeat FREQ=DAILY",
            ),
            ("Corriger tous les bugs", "Corriger tous les bugs"),
        ],
        &context(),
    );
}

/// The text under each token, read back through UTF-16 as the apps do.
fn tokens(input: &str, context: &Context) -> Vec<(String, TokenKind)> {
    parse(input, context)
        .tokens
        .into_iter()
        .map(|token| (slice(input, token.span), token.kind))
        .collect()
}

fn slice(input: &str, span: Span) -> String {
    let units: Vec<u16> = input.encode_utf16().collect();
    String::from_utf16(&units[span.start as usize..span.end as usize]).unwrap()
}

fn span_of(input: &str, text: &str) -> Span {
    let start = input[..input.find(text).unwrap()].encode_utf16().count();
    Span {
        start: u32::try_from(start).unwrap(),
        end: u32::try_from(start + text.encode_utf16().count()).unwrap(),
    }
}

#[test]
fn tokens_carry_utf16_spans_and_roles() {
    let expected = [
        ("#Dorure", TokenKind::Project),
        ("@Fix", TokenKind::Label),
        ("+Orca", TokenKind::Delegate),
        ("+Inès Morel", TokenKind::Assignee),
        ("p1", TokenKind::Priority),
        ("every monday", TokenKind::Recurrence),
        ("9am", TokenKind::Start),
        ("due wednesday", TokenKind::Due),
    ]
    .map(|(text, kind)| (text.to_owned(), kind));
    let input =
        "🔥 é fix #Dorure @Fix, +Orca +Inès Morel p1 every monday 9am, due wednesday please";
    assert_eq!(tokens(input, &context()), expected);
}

#[test]
fn unresolved_references_list_their_matches() {
    let unresolved = |matches: &[&str]| TokenKind::Unresolved {
        matches: matches.iter().map(|id| (*id).to_owned()).collect(),
    };
    assert_eq!(
        tokens("Pay #mo #Admin", &context()),
        [
            ("#mo".to_owned(), unresolved(&[])),
            ("#Admin".to_owned(), unresolved(&["admin1", "admin2"])),
        ]
    );
}

#[test]
fn a_plain_span_turns_its_token_back_into_text() {
    let plain = |input: &str, text: &str| {
        let context = Context {
            plain: vec![span_of(input, text)],
            ..context()
        };
        show(&parse(input, &context))
    };
    assert_eq!(
        plain("Review monday report p1", "monday"),
        "Review monday report |  P1"
    );
    // Neither a shorter date nor a longer phrase may reuse a plain word.
    assert_eq!(
        plain("Run every monday", "every monday"),
        "Run every monday"
    );
    assert_eq!(
        plain("Run start monday", "start monday"),
        "Run start monday"
    );
    assert_eq!(
        plain("Review monday report friday", "friday"),
        "Review report friday | due 2027-01-04"
    );
    assert_eq!(plain("Ship #Mobile app", "app"), "Ship app | # mobile");
}

#[test]
fn plain_spans_follow_the_edits() {
    const NONE: [&str; 0] = [];
    let rebase = |old: &str, new: &str| {
        rebase_plain(&[span_of(old, "monday")], old, new)
            .into_iter()
            .map(|span| slice(new, span))
            .collect::<Vec<_>>()
    };
    assert_eq!(rebase("a monday b", "a monday b tomorrow"), ["monday"]);
    assert_eq!(rebase("a monday b", "🔥 a monday b"), ["monday"]);
    assert_eq!(rebase("a monday b", "a big monday b"), ["monday"]);
    assert_eq!(rebase("a monday b", "monday b"), ["monday"]);
    assert_eq!(rebase("a monday b", "a moday b"), NONE);
    assert_eq!(rebase("a monday b", "a b"), NONE);
    assert_eq!(rebase("a monday b", ""), NONE);
}

#[test]
fn results_depend_on_the_day() {
    let on = |now| Context { now, ..context() };
    // Monday 2027-01-04.
    check(
        &[
            ("Pay next month on the 31st", "Pay | due 2027-02-28"),
            ("Pay on the 31st of next month", "Pay | due 2027-02-28"),
            ("Call monday", "Call | due 2027-01-11"),
            ("Call this monday", "Call | due 2027-01-04"),
            ("Call next tuesday", "Call | due 2027-01-12"),
            (
                "Run every monday",
                "Run | due 2027-01-04 | repeat FREQ=WEEKLY;BYDAY=MO",
            ),
            ("Payer le 15 du mois prochain", "Payer | due 2027-02-15"),
            ("Pay on the 15th of next month", "Pay | due 2027-02-15"),
        ],
        &on(at(2027, 1, 4, 10)),
    );
    // Sunday 2027-01-03.
    check(
        &[
            ("Rest this weekend", "Rest | due 2027-01-03"),
            ("Call next week", "Call | due 2027-01-04"),
            ("Call on the 31st", "Call | due 2027-01-31"),
        ],
        &on(at(2027, 1, 3, 10)),
    );
    // February has no 31st, so the parser goes to March.
    check(
        &[("Call on the 31st", "Call | due 2027-03-31")],
        &on(at(2027, 2, 1, 10)),
    );
}

/// A pasted text can be long. A stack overflow cannot be caught in the apps, so
/// the depth must not grow with the input.
#[test]
fn long_lines_are_safe() {
    for phrase in [
        "mon at 9 ",
        "at 9 mon ",
        "a 9 le lundi ",
        "every mon, ",
        "every ",
        "monday ",
        "monday 9am ",
        "next month on the ",
        "to ",
        "mon-fri ",
        "9.30am ",
        "from ",
        "at 9 every ",
        "jan 5 ",
        "start due ",
        "#Mobile ",
        "#Home (old ",
        "p1 9am ",
        "tomorrow (",
        "!",
    ] {
        let input = phrase.repeat(5_000);
        let result = parse(&input, &context());
        assert!(result.title.len() <= input.len());
    }
}

/// Text that is dense in grammar words, so that the fuzzer reaches the deep paths.
fn line() -> impl Strategy<Value = String> {
    let word = prop::sample::select(
        "every every! ! chaque tous toutes les un une sur deux le la the on in dans at à a p1 p5 \
         start début due by pour partir de du mon lundi monday mar fri, sam next this ce prochain \
         weekday weekend jours ouvrés day week mois month year ans quarter first last 15th 1er 31 \
         0 2 999 1000 feb février january 2027 29/02 31/12/2027 2027-02-29 9am 12pm 9h30 25h 9:5 \
         midi matin tonight demain of du mois , ( ) # #Mobile #Admin app @C++ @fix +Orca +Inès \
         Morel 🔥 é e\u{301} 👩‍👩‍👧 İ ß \u{a0} \u{200d}"
            .split(' ')
            .collect::<Vec<_>>(),
    );
    prop_oneof![
        any::<String>(),
        prop::collection::vec(
            prop_oneof![9 => word.prop_map(str::to_owned), 1 => any::<String>()],
            0..12
        )
        .prop_map(|words| words.join(" ")),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4096, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn never_panics_and_returns_valid_spans(
        input in line(),
        days in 0i64..40_000,
        minutes in 0i64..1440,
        plain in prop::collection::vec((any::<u32>(), any::<u32>()), 0..3),
    ) {
        let now = at(2000, 1, 1, 0) + days.days().minutes(minutes);
        let plain = plain.into_iter().map(|(start, end)| Span { start: start % 40, end }).collect();
        let result = parse(&input, &Context { now, plain, ..context() });
        let mut end = 0;
        for token in &result.tokens {
            prop_assert!(token.span.start >= end && token.span.end > token.span.start);
            end = token.span.end;
            slice(&input, token.span);
        }
        // A series always has a date to start from.
        if result.recurrence.is_some() {
            prop_assert!(result.start.is_some() || result.due.is_some());
        }
    }

    #[test]
    fn a_fully_plain_line_is_only_a_title(input in line()) {
        let plain = vec![Span { start: 0, end: u32::MAX }];
        let result = parse(&input, &Context { plain, ..context() });
        let title = input.split_whitespace().collect::<Vec<_>>().join(" ");
        prop_assert_eq!(result, QuickAdd { title, ..QuickAdd::default() });
    }

    #[test]
    fn rebase_keeps_the_same_text(old in ".{0,12}", new in ".{0,12}", start in 0u32..12, len in 1u32..6) {
        let span = Span { start, end: start + len };
        let old_units: Vec<u16> = old.encode_utf16().collect();
        let new_units: Vec<u16> = new.encode_utf16().collect();
        for moved in rebase_plain(&[span], &old, &new) {
            prop_assert_eq!(
                &old_units[span.start as usize..span.end as usize],
                &new_units[moved.start as usize..moved.end as usize]
            );
        }
    }

    #[test]
    fn no_text_disappears(input in line()) {
        let result = parse(&input, &context());
        let mut kept = result.title;
        for token in result.tokens {
            if !matches!(token.kind, TokenKind::Unresolved { .. }) {
                kept.push_str(&slice(&input, token.span));
            }
        }
        // The title cleanup removes only spaces, commas, colons, brackets and quotes.
        let letters = |text: &str| {
            let cleaned = |c: &char| !c.is_whitespace() && !",;:()[]{}\"«»“”".contains(*c);
            let mut letters: Vec<char> = text.chars().filter(cleaned).collect();
            letters.sort_unstable();
            letters
        };
        prop_assert_eq!(letters(&kept), letters(&input));
    }
}
