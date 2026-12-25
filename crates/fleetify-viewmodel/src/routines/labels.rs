//! What the page says of a routine's times.

use time::macros::format_description;

use super::schedule::{local, time_of_day};
use super::{next_run, Routine, Schedule, Zone};
use crate::clock;

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;

impl Schedule {
    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::Hourly => "Hourly",
            Self::Daily => "Daily",
            Self::Weekdays => "Weekdays",
            Self::Weekly => "Weekly",
        }
    }
}

/// "Weekdays at 3:30 PM".
pub fn schedule(schedule: Schedule, time: &str) -> String {
    if schedule.has_time() {
        format!("{} at {}", schedule.label(), hour(time))
    } else {
        schedule.label().to_owned()
    }
}

/// "15:30" as "3:30 PM". What isn't a time stays as it is.
fn hour(time: &str) -> String {
    let Some(time) = time_of_day(time) else {
        return time.to_owned();
    };
    let half = if time.hour() < 12 { "AM" } else { "PM" };
    let hour = match time.hour() % 12 {
        0 => 12,
        hour => hour,
    };
    format!("{hour}:{:02} {half}", time.minute())
}

/// When `routine` runs next: "in 1h 12m", "paused", "—".
pub fn next(routine: &Routine, now: i64, zone: Zone) -> String {
    if routine.schedule == Schedule::Manual {
        return "—".to_owned();
    }
    if !routine.is_enabled {
        return "paused".to_owned();
    }
    match next_run(routine, zone) {
        Some(at) => until(at, now, zone),
        None => "—".to_owned(),
    }
}

/// "in 12m", "in 1h 12m", "tomorrow 9:05", "in 3d", and "now" for what is due.
pub fn until(at: i64, now: i64, zone: Zone) -> String {
    let left = at - now;
    if left <= 0 {
        return "now".to_owned();
    }
    let minutes = left / MINUTE_MS;
    match (minutes / 60, minutes / (24 * 60)) {
        (0, _) => format!("in {minutes}m"),
        (hours, 0) => format!("in {hours}h {}m", minutes % 60),
        (_, days) => {
            let is_tomorrow = |day: time::Date| {
                let today = local(now, zone).and_then(|now| now.date().next_day());
                today == Some(day)
            };
            match local(at, zone) {
                Some(at) if is_tomorrow(at.date()) => {
                    format!("tomorrow {}:{:02}", at.hour(), at.minute())
                }
                _ => format!("in {days}d"),
            }
        }
    }
}

/// "3h ago", and the day once it is a week back: "Dec 3".
pub fn past(at: i64, now: i64, zone: Zone) -> String {
    if now - at < 7 * DAY_MS {
        return match clock::ago(now - at) {
            just if just == "now" => "just now".to_owned(),
            ago => format!("{ago} ago"),
        };
    }
    let format = format_description!(version = 2, "[month repr:short] [day padding:none]");
    let day = local(at, zone).and_then(|at| at.format(format).ok());
    day.unwrap_or_default()
}

/// "Fri, Dec 25, 9:00 AM".
pub fn moment(at: i64, zone: Zone) -> String {
    let format = format_description!(
        version = 2,
        "[weekday repr:short], [month repr:short] [day padding:none], \
         [hour repr:12 padding:none]:[minute] [period]"
    );
    let shown = local(at, zone).and_then(|at| at.format(format).ok());
    shown.unwrap_or_default()
}

/// How long a run took: "640ms", "3s", "1m 4s", "2h 5m".
pub fn duration(ms: i64) -> String {
    if ms < 1000 {
        return format!("{ms}ms");
    }
    let seconds = (ms + 500) / 1000;
    let two = |(large, name): (i64, &str), (small, unit): (i64, &str)| match small {
        0 => format!("{large}{name}"),
        small => format!("{large}{name} {small}{unit}"),
    };
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds}s"),
        (minutes @ ..60, seconds) => two((minutes, "m"), (seconds, "s")),
        (minutes, _) => two((minutes / 60, "h"), (minutes % 60, "m")),
    }
}
