//! The session list.

use std::collections::HashMap;

use fleetify_client::protocol::Session;
use fleetify_viewmodel::sessions::list::{
    self, ChatGlance, Entry, GroupBy, ListOptions, Listing, Mode, RowState, SortBy, Subagent,
    SubagentState,
};
use fleetify_viewmodel::sessions::order::{can_drop, plan_drop, Drop, Place};
use fleetify_viewmodel::Collation;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{assert_same, fixture};

/// A session with what the case leaves out.
fn session(fields: &Value) -> Session {
    let mut all = json!({
        "group_path": "", "command": "", "use_worktree": false, "permission_mode": "default",
        "session_mode": "chat", "order_idx": 0, "budget_used": 0.0,
        "compact_reseed_pending": false, "exec_mode": "host",
        "container_mount_credentials": false, "container_source": "image",
    });
    let into = all.as_object_mut().expect("an object");
    into.extend(fields.as_object().expect("a session").clone());
    serde_json::from_value(all).expect("a session")
}

fn word(value: &Value) -> String {
    value.as_str().expect("a string").to_owned()
}

fn words<T: FromIterator<String>>(value: &Value) -> T {
    value.as_array().expect("a list").iter().map(word).collect()
}

fn glance(chat: &Value) -> ChatGlance {
    let agent = |agent: &Value| Subagent {
        id: word(&agent["id"]),
        title: word(&agent["title"]),
        state: match agent["state"].as_str() {
            Some("running") => SubagentState::Running,
            Some("completed") => SubagentState::Done,
            Some("failed") => SubagentState::Failed,
            _ => SubagentState::Stopped,
        },
    };
    ChatGlance {
        streaming: chat["streaming"] == true,
        asks_permission: chat["asks_permission"] == true,
        detail: word(&chat["detail"]),
        first_ask: word(&chat["first_ask"]),
        subagents: chat["subagents"]
            .as_array()
            .expect("a list")
            .iter()
            .map(agent)
            .collect(),
    }
}

fn options(options: &Value) -> ListOptions {
    ListOptions {
        mode: match options["mode"].as_str() {
            Some("studio") => Mode::Studio,
            _ => Mode::Workspace,
        },
        search: word(&options["search"]),
        sort_by: match options["sort_by"].as_str() {
            Some("status") => SortBy::Status,
            Some("name") => SortBy::Name,
            _ => SortBy::Recent,
        },
        group_by: match options["group_by"].as_str() {
            Some("status") => GroupBy::Status,
            Some("none") => GroupBy::None,
            _ => GroupBy::Project,
        },
        folded_groups: words(&options["folded_groups"]),
        folded_nests: words(&options["folded_nests"]),
        open: words(&options["open"]),
        hidden: words(&options["hidden"]),
    }
}

/// The lines that show, as the fixture has them.
fn shown(entries: &[std::sync::Arc<Entry>]) -> Value {
    let (mut group_folded, mut nest_folded) = (false, false);
    let mut lines = Vec::new();
    for entry in entries {
        let line = match &**entry {
            Entry::Pinned { count } => json!(["group", "Pinned", count, false, false]),
            Entry::PinnedGroup { name } => json!(["pinned-group", name]),
            Entry::Group(group) => {
                group_folded = group.folded;
                lines.push(json!([
                    "group",
                    group.name,
                    group.count,
                    group.folded,
                    group.alert
                ]));
                continue;
            }
            Entry::Session(row) => {
                if !row.nested {
                    nest_folded = row.nest_folded;
                } else if nest_folded {
                    continue;
                }
                let state = match row.state {
                    RowState::Waiting => "waiting",
                    RowState::Running => "running",
                    RowState::Error => "error",
                    RowState::Starting => "starting",
                    RowState::Idle => "idle",
                };
                json!([
                    "session",
                    row.title,
                    (!row.nested).then_some(&row.line),
                    state,
                    row.open,
                    row.nested,
                    row.nest,
                    row.nest > 0 && row.nest_folded,
                    if row.state == RowState::Idle {
                        &row.ago
                    } else {
                        ""
                    },
                ])
            }
            Entry::Subagent { .. } if nest_folded => continue,
            Entry::Subagent { agent, .. } => {
                let state = match agent.state {
                    SubagentState::Running => "Running",
                    SubagentState::Done => "Done",
                    SubagentState::Failed => "Failed",
                    SubagentState::Stopped => "Stopped",
                };
                json!(["subagent", agent.title, state])
            }
        };
        if !group_folded {
            lines.push(line);
        }
    }
    Value::Array(lines)
}

#[test]
fn the_list_shows_as_in_the_ui() {
    #[derive(Deserialize)]
    struct Case {
        now: i64,
        sessions: Vec<Value>,
        chats: HashMap<String, Value>,
        options: Value,
        is: Value,
    }
    let collation = Collation::new("en-US");
    for (at, case) in fixture::<Case>("session-list").iter().enumerate() {
        let sessions: Vec<Session> = case.sessions.iter().map(session).collect();
        let listing = Listing {
            now: case.now,
            chats: &case
                .chats
                .iter()
                .map(|(id, chat)| (id.clone(), glance(chat)))
                .collect(),
            options: &options(&case.options),
            collation: &collation,
        };
        let entries = listing.entries(&listing.sort(&sessions));
        assert_same(&shown(&entries), &case.is, &format!("list {at}"));
    }
}

#[test]
fn one_line_of_a_text_reads_as_in_the_ui() {
    for case in fixture::<Value>("session-line") {
        let text = case["text"].as_str().expect("a text");
        assert_same(
            &json!(list::one_line(text)),
            &case["is"],
            &case["text"].to_string(),
        );
    }
}

#[test]
fn a_drop_does_what_it_does_in_the_ui() {
    #[derive(Deserialize)]
    struct Case {
        list: Vec<Value>,
        dragged: String,
        target: String,
        is: Value,
    }
    for (at, case) in fixture::<Case>("session-drop").iter().enumerate() {
        let place = |place: &Value| Place {
            id: word(&place["id"]),
            group: word(&place["group"]),
            pinned: place["pinned"] == true,
        };
        let list: Vec<Place> = case.list.iter().map(place).collect();
        let (got, does) = match plan_drop(&list, &case.dragged, &case.target) {
            Drop::Nothing => (json!({ "kind": "noop" }), false),
            Drop::Refused => (json!({ "kind": "reject" }), false),
            Drop::Reorder { order } => (json!({ "kind": "reorder", "order": order }), true),
            Drop::Pin { order } => (json!({ "kind": "pin", "order": order }), true),
            Drop::Unpin { order } => (json!({ "kind": "unpin", "order": order }), true),
        };
        assert_same(&got, &case.is, &format!("drop {at}"));
        assert_eq!(can_drop(&list, &case.dragged, &case.target), does);
    }
}
