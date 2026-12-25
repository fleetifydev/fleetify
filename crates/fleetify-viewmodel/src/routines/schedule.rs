//! When a routine runs next.

use time::{Date, Duration, OffsetDateTime, PrimitiveDateTime, Time, Weekday};

use super::{Routine, Schedule};

const HOUR_MS: i64 = 60 * 60_000;

/// How far the clock on the wall is ahead of UTC at a moment, both in
/// milliseconds.
pub type Zone = fn(i64) -> i64;

/// `at` on the clock on the wall.
pub(super) fn local(at: i64, zone: Zone) -> Option<PrimitiveDateTime> {
    let shown = OffsetDateTime::from_unix_timestamp_nanos(i128::from(at + zone(at)) * 1_000_000);
    let shown = shown.ok()?;
    Some(PrimitiveDateTime::new(shown.date(), shown.time()))
}

/// When the clock on the wall shows `shown`.
fn moment(shown: PrimitiveDateTime, zone: Zone) -> Option<i64> {
    let nanos = shown.assume_utc().unix_timestamp_nanos();
    let shown = i64::try_from(nanos.div_euclid(1_000_000)).ok()?;
    let about = shown - zone(shown);
    Some(shown - zone(about))
}

/// Reads "09:00".
pub(super) fn time_of_day(text: &str) -> Option<Time> {
    let (hour, minute) = text.split_once(':')?;
    // Seconds may follow.
    let minute = minute.split(':').next()?;
    Time::from_hms(hour.parse().ok()?, minute.parse().ok()?, 0).ok()
}

/// The run after one at `from`.
fn after(from: i64, routine: &Routine, zone: Zone) -> Option<i64> {
    let is_free: Box<dyn Fn(Date) -> bool> = match routine.schedule {
        Schedule::Manual => return None,
        Schedule::Hourly => return Some(from + HOUR_MS),
        Schedule::Daily => Box::new(|_| false),
        Schedule::Weekdays => {
            Box::new(|day| matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday))
        }
        Schedule::Weekly => {
            let made = local(routine.created_at, zone)?.weekday();
            Box::new(move |day| day.weekday() != made)
        }
    };
    let time = time_of_day(&routine.schedule_time)?;
    let mut day = local(from, zone)?.date().next_day()?;
    while is_free(day) {
        day = day.checked_add(Duration::DAY)?;
    }
    moment(PrimitiveDateTime::new(day, time), zone)
}

/// When `routine` is due. One that never ran is due at once. `None` for one that
/// doesn't run by itself.
pub fn next_run(routine: &Routine, zone: Zone) -> Option<i64> {
    match routine.last_run {
        Some(last) => after(last, routine, zone),
        None => (routine.schedule != Schedule::Manual).then_some(0),
    }
}

/// The next three runs of `routine`. One that is due already shows as `now`.
pub fn upcoming(routine: &Routine, now: i64, zone: Zone) -> Vec<i64> {
    let mut from = routine.last_run.unwrap_or(now);
    let next = std::iter::from_fn(|| {
        let next = after(from, routine, zone)?.max(now);
        from = next;
        Some(next)
    });
    next.take(3).collect()
}
