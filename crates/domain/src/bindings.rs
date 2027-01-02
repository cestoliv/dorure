//! How the types of other crates cross to Swift and Kotlin. A text that does not parse makes the
//! call throw.

use std::time::SystemTime;

use jiff::{Timestamp, Unit, civil::Date};
use uniffi::deps::anyhow::Context;
use uuid::Uuid;

use crate::{RecurrenceRule, model::iso_date};

type CivilDate = Date;

uniffi::custom_type!(Uuid, String, {
    remote,
    lower: |id| id.to_string(),
    try_lift: |text| Ok(text.parse()?),
});

uniffi::custom_type!(
    /// A day, as YYYY-MM-DD.
    CivilDate, String, {
        remote,
        lower: |date| date.to_string(),
        try_lift: |text| iso_date(&text).context("expected a date as YYYY-MM-DD"),
    }
);

uniffi::custom_type!(Timestamp, SystemTime, {
    remote,
    lower: |time| time.try_into().expect("64 bits of seconds hold every timestamp"),
    // The `Date` of Swift is a `Double`, so it comes back some nanoseconds off. A lower one would
    // then be cut to the microsecond before.
    try_lift: |time| Ok(Timestamp::try_from(time)?.round(Unit::Microsecond)?),
});

uniffi::custom_type!(
    /// An RRULE of RFC 5545 that Dorure supports, without a DTSTART.
    RecurrenceRule, String, {
        lower: |rule| rule.to_string(),
        try_lift: |text| Ok(text.parse()?),
    }
);

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use uniffi::FfiConverter;

    use super::*;

    fn lifted(time: SystemTime) -> Timestamp {
        let mut buffer = Vec::new();
        <SystemTime as FfiConverter<crate::UniFfiTag>>::write(time, &mut buffer);
        <Timestamp as FfiConverter<crate::UniFfiTag>>::try_read(&mut buffer.as_slice()).unwrap()
    }

    #[test]
    fn a_time_from_swift_is_the_microsecond_it_came_from() {
        for micros in [1_788_000_000_123_456, -1_500_000] {
            let sent = Timestamp::from_microsecond(micros).unwrap();
            let exact = SystemTime::try_from(sent).unwrap();
            let off = Duration::from_nanos(300);
            for time in [exact - off, exact, exact + off] {
                assert_eq!(lifted(time), sent);
            }
        }
    }
}
