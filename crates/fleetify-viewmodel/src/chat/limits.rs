//! What a session's next message uses up (`chat/composer-limits.tsx`): the room
//! in its chat, and the windows of the plan that its agent runs on.

use fleetify_client::protocol::{PlanWindow, Session, WindowStatus};

use super::orders::Context;
use crate::usage::{percent, plan_name, resets, window_name, Usage};

/// How near its end a limit is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "LimitLevel"))]
pub enum Level {
    #[default]
    Fine,
    /// From 70 % on.
    Near,
    /// From 90 % on, or used up.
    Short,
}

impl Level {
    fn of(share: u32) -> Self {
        match share {
            90.. => Self::Short,
            70.. => Self::Near,
            _ => Self::Fine,
        }
    }
}

/// All that is known of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Limits {
    /// "Usage limits · Max".
    pub title: String,
    /// How much of the tightest one is used, in percent.
    pub peak: u32,
    pub level: Level,
    /// The chat's own first.
    pub all: Vec<Limit>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Limit {
    pub id: String,
    pub name: String,
    /// When it starts over, or how much it is in tokens.
    pub note: String,
    /// "45%".
    pub says: String,
    /// How much of its bar is full, in percent.
    pub share: u32,
    pub level: Level,
}

/// The limits of `session`, whose chat is so full, at `now` in Unix
/// milliseconds. None while nothing is known of any. `clock` writes a time as
/// the user's clock has it.
pub fn limits(
    usage: &Usage,
    session: Option<&Session>,
    context: Context,
    now: i64,
    clock: &dyn Fn(i64) -> String,
) -> Option<Limits> {
    let (plan, windows) = session.map_or_else(Default::default, |s| usage.plan_behind(s, now));
    let full = u32::try_from(context.percent().min(100)).unwrap_or(100);
    let chat = (full > 0).then(|| Limit {
        id: "context".to_owned(),
        name: "Context · this chat".to_owned(),
        note: context.words(),
        says: format!("{full}%"),
        share: full,
        level: Level::of(full),
    });
    let windows = windows.iter().filter(|window| window.id != "overage");
    let windows = windows.map(|window| of_window(window, now, clock));
    let all: Vec<_> = chat.into_iter().chain(windows).collect();
    let peak = all.iter().map(|limit| limit.share).max()?;
    let plan = plan.map(|plan| format!(" · {}", plan_name(&plan)));
    Some(Limits {
        title: format!("Usage limits{}", plan.unwrap_or_default()),
        peak,
        level: Level::of(peak),
        all,
    })
}

fn of_window(window: &PlanWindow, now: i64, clock: &dyn Fn(i64) -> String) -> Limit {
    let is_spent = window.status == WindowStatus::Limited;
    let used = window.used.map(percent);
    let share = if is_spent { 100 } else { used.unwrap_or(0) };
    let name = match window.id.as_str() {
        "five_hour" => "5-hour · all models".to_owned(),
        "seven_day" => "Weekly · all models".to_owned(),
        "seven_day_opus" => "Weekly · Opus".to_owned(),
        "seven_day_sonnet" => "Weekly · Sonnet".to_owned(),
        _ => window_name(window),
    };
    let resets = window
        .resets_at
        .map(|at| format!("Resets {}", resets(at, now, clock)));
    Limit {
        id: window.id.clone(),
        name,
        note: resets.unwrap_or_default(),
        says: match used {
            _ if is_spent => "Limit reached".to_owned(),
            Some(used) => format!("{used}%"),
            None => "OK".to_owned(),
        },
        share,
        level: Level::of(share),
    }
}
