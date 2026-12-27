//! Times as the backend writes them and as the app says them.

use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{OffsetDateTime, PrimitiveDateTime};

/// `text`, a time of the backend's, as Unix milliseconds. One without an
/// offset is in UTC.
pub(crate) fn parse(text: &str) -> Option<i64> {
    let at = OffsetDateTime::parse(text, &Rfc3339).or_else(|_| {
        let format = format_description!(
            version = 2,
            "[year]-[month]-[day][first [T][ ]][hour]:[minute]:[second][optional [.[subsecond]]]"
        );
        PrimitiveDateTime::parse(text, format).map(PrimitiveDateTime::assume_utc)
    });
    i64::try_from(at.ok()?.unix_timestamp_nanos().div_euclid(1_000_000)).ok()
}

/// `at`, in Unix milliseconds, as the backend writes a time: in UTC, to the
/// millisecond.
pub(crate) fn text(at: i64) -> String {
    let format = format_description!(
        version = 2,
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
    );
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(at) * 1_000_000)
        .ok()
        .and_then(|at| at.format(format).ok())
        .unwrap_or_default()
}

/// How long ago something was, `elapsed` milliseconds: "now", "4m", "3h",
/// "12d".
pub(crate) fn ago(elapsed: i64) -> String {
    let minutes = elapsed.div_euclid(60_000);
    match minutes {
        ..1 => "now".to_owned(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    }
}

/// The same, with weeks, months and years: "2w", "5mo", "1y".
pub(crate) fn ago_long(elapsed: i64) -> String {
    match elapsed.div_euclid(24 * 60 * 60_000) {
        ..7 => ago(elapsed),
        days @ 7..30 => format!("{}w", days / 7),
        days @ 30..365 => format!("{}mo", days / 30),
        days => format!("{}y", days / 365),
    }
}
