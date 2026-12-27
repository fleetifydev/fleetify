//! The routines to start from.

use super::{form, labels, Routine, Schedule};

/// A routine to start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Template {
    pub emoji: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    schedule: Schedule,
    time: &'static str,
    /// What it reads.
    pub works_with: Option<&'static str>,
    /// What it is meant to follow, for one that no clock starts.
    pub trigger: Option<&'static str>,
    instructions: &'static str,
}

impl Template {
    /// "Runs weekdays at 3:30 PM".
    pub fn schedule(&self) -> Option<String> {
        match self.schedule {
            Schedule::Manual => None,
            // Such a routine runs on the weekday it is made on.
            Schedule::Weekly => Some(self.runs("every week")),
            schedule => Some(self.runs(&schedule.label().to_lowercase())),
        }
    }

    fn runs(&self, how_often: &str) -> String {
        let at = labels::schedule(Schedule::Daily, self.time);
        format!("Runs {how_often}{}", at.trim_start_matches("Daily"))
    }

    /// The routine it makes, for the user to finish.
    pub fn routine(&self) -> Routine {
        Routine {
            name: form::file_name(self.name),
            description: self.description.to_owned(),
            instructions: self.instructions.to_owned(),
            schedule: self.schedule,
            schedule_time: self.time.to_owned(),
            ..Routine::default()
        }
    }
}

pub const TEMPLATES: [Template; 8] = [
    Template {
        emoji: "☀️",
        name: "Briefing",
        description: "Summary of your calendar, emails, and messages.",
        schedule: Schedule::Weekdays,
        time: "15:30",
        works_with: Some("Google Calendar · Gmail · Slack"),
        trigger: None,
        instructions: "Give me a concise morning briefing: today's calendar, the \
                       highest-priority unread emails, and any unread messages that mention me. \
                       Highlight conflicts or things needing a reply.",
    },
    Template {
        emoji: "📨",
        name: "Email triage",
        description: "Categorize and prioritize your inbox, with draft responses for urgent items.",
        schedule: Schedule::Weekdays,
        time: "18:00",
        works_with: Some("Gmail"),
        trigger: None,
        instructions: "Triage today's inbox. Group by urgency, flag anything that needs a \
                       response within 24h, and draft replies to the urgent ones.",
    },
    Template {
        emoji: "🩺",
        name: "System health check",
        description: "Monitor infrastructure and services for errors, outages, and performance \
                      issues.",
        schedule: Schedule::Daily,
        time: "15:00",
        works_with: Some("PagerDuty · Datadog · Sentry"),
        trigger: None,
        instructions: "Check the last 24h of alerts, error spikes, and latency anomalies. \
                       Summarize anything ongoing and list incidents from the last week with \
                       status.",
    },
    Template {
        emoji: "🎫",
        name: "Issue triage",
        description: "Review and categorize incoming issues, bugs, and feature requests.",
        schedule: Schedule::Weekdays,
        time: "18:30",
        works_with: Some("Linear"),
        trigger: None,
        instructions: "Review all new tickets from the last 24h. Suggest labels and priorities, \
                       flag anything that looks like a duplicate, and call out items missing \
                       repro steps.",
    },
    Template {
        emoji: "🔎",
        name: "PR review digest",
        description: "Overview of open PRs, review status, and what needs attention.",
        schedule: Schedule::Weekdays,
        time: "21:00",
        works_with: None,
        trigger: None,
        instructions: "List open PRs in the repo. Group by status (needs review, changes \
                       requested, stale). Highlight any that have been waiting more than 48h.",
    },
    Template {
        emoji: "📦",
        name: "Dependency update check",
        description: "Scan for outdated packages, security patches, and breaking changes.",
        schedule: Schedule::Weekly,
        time: "21:30",
        works_with: None,
        trigger: None,
        instructions: "Scan the project's dependency manifests. Report outdated packages, \
                       separate security/critical fixes from regular bumps, and note any \
                       breaking changes in major version jumps.",
    },
    Template {
        emoji: "📝",
        name: "Release notes drafter",
        description: "Draft user-facing release notes each time a PR merges to the main branch.",
        schedule: Schedule::Manual,
        time: "09:00",
        works_with: None,
        trigger: Some("Triggered by pull request closed"),
        instructions: "Draft user-facing release notes for the merged PR. Focus on what changed \
                       for users, not implementation detail. One concise paragraph per material \
                       change.",
    },
    Template {
        emoji: "🎲",
        name: "Flaky test tracker",
        description: "Find tests that pass and fail intermittently across recent CI runs.",
        schedule: Schedule::Weekly,
        time: "19:00",
        works_with: None,
        trigger: None,
        instructions: "Look at CI runs from the last 7 days. Find tests that have flipped \
                       pass↔fail at least twice on the same commit. List them with failure rate \
                       and last failure timestamp.",
    },
];
