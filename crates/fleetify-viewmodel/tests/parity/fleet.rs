//! The Fleet map's words, shape and camera.

use std::collections::{BTreeMap, HashSet};

use fleetify_viewmodel::fleet::camera::{self, Base, CameraEvent, Frame, Moment, Policy};
use fleetify_viewmodel::fleet::flight::{Flight, Mover, View};
use fleetify_viewmodel::fleet::layout::{
    self, NodeState, Placed, Placement, Side, Size, Stack, StackRow, TreeColumn, TreeSession,
};
use fleetify_viewmodel::fleet::text;
use fleetify_viewmodel::Collation;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{assert_same, fixture, near};

#[test]
fn names_sort_as_in_the_ui() {
    #[derive(Deserialize)]
    struct Case {
        locale: String,
        sorted: Vec<String>,
    }
    for case in fixture::<Case>("collation") {
        let collation = Collation::new(&case.locale);
        let mut names = case.sorted.clone();
        names.reverse();
        names.sort_by(|a, b| collation.compare(a, b));
        assert_eq!(names, case.sorted, "{}", case.locale);
    }
}

#[test]
fn quiet_lines_read_as_in_the_ui() {
    for case in fixture::<Value>("fleet-text") {
        let got = if let Some(input) = case["plain"].as_str() {
            json!(text::plain(input))
        } else if let Some(input) = case["gist"].as_str() {
            let gist = text::gist(input);
            json!({ "text": gist.text, "more": gist.more })
        } else if let Some(id) = case["model"].as_str() {
            json!(text::model_name(id))
        } else if let Some(query) = case["query"].as_str() {
            json!(text::clean_query(query))
        } else {
            let tool = case["tool"].as_str().expect("a tool's name");
            json!(text::in_words(tool, &case["input"]))
        };
        assert_same(&got, &case["is"], &case.to_string());
    }
}

fn state(name: &str) -> NodeState {
    match name {
        "needs" => NodeState::Needs,
        "failed" => NodeState::Failed,
        "working" => NodeState::Working,
        "done" => NodeState::Done,
        other => panic!("no such state: {other}"),
    }
}

fn state_name(state: NodeState) -> &'static str {
    match state {
        NodeState::Needs => "needs",
        NodeState::Failed => "failed",
        NodeState::Working => "working",
        NodeState::Done => "done",
    }
}

fn session(row: &Value) -> TreeSession {
    TreeSession {
        id: row[0].as_str().expect("an ID").to_owned(),
        project: row[1].as_str().expect("a project").to_owned(),
        state: state(row[2].as_str().expect("a state")),
        parent: row[3].as_str().map(str::to_owned),
        created_at: row[4].as_i64().expect("a time"),
    }
}

fn stack(column: &TreeColumn, expanded: &HashSet<String>, sizes: &Value) -> Stack {
    let size = |part: String| {
        let size = &sizes[&part];
        Size {
            w: size[0].as_f64().unwrap_or_else(|| panic!("{part}'s width")),
            h: size[1]
                .as_f64()
                .unwrap_or_else(|| panic!("{part}'s height")),
        }
    };
    let folds = column.tail && (column.folded > 0 || expanded.contains(&column.project));
    Stack {
        key: column.key.clone(),
        head: size(format!("head:{}", column.key)),
        rows: column
            .rows
            .iter()
            .map(|row| StackRow {
                id: row.id.clone(),
                depth: row.depth,
                size: size(format!("s:{}", row.id)),
            })
            .collect(),
        fold: folds.then(|| size(format!("fold:{}", column.key))),
    }
}

fn placed(p: &Placed) -> Value {
    json!([p.x, p.y, p.w, p.h])
}

fn answer(max_rows: usize, columns: &[TreeColumn], out: &Placement) -> Value {
    let rows = |column: &TreeColumn| {
        let row =
            |row: &layout::TreeRow| json!([row.id, state_name(row.state), row.depth, row.parent]);
        column.rows.iter().map(row).collect::<Vec<_>>()
    };
    let boxes = |parts: &BTreeMap<String, Placed>| {
        let part = |(key, at): (&String, &Placed)| (key.clone(), placed(at));
        parts.iter().map(part).collect::<Map<_, _>>()
    };
    let side = |side: &Side| match side {
        Side::Left => "left",
        Side::Right => "right",
    };
    json!({
        "maxRows": max_rows,
        "columns": columns
            .iter()
            .map(|c| json!([c.key, c.project, c.lead, c.tail, c.folded, rows(c)]))
            .collect::<Vec<_>>(),
        "hub": placed(&out.hub),
        "heads": boxes(&out.heads),
        "rows": boxes(&out.rows),
        "folds": boxes(&out.folds),
        "sides": out.sides.iter().map(|(k, s)| (k.clone(), json!(side(s)))).collect::<Map<_, _>>(),
        "cols": out.columns,
        "gutters": out.gutters,
        "rest": [out.band, out.band_bottom, out.reach, out.width, out.height],
    })
}

#[test]
fn the_map_is_laid_out_as_in_the_ui() {
    let collation = Collation::new("en-US");
    // Most steps of a fleet are laid out from where its last one stood.
    let mut last: Option<Placement> = None;
    for case in fixture::<Value>("fleet-layout") {
        if let Some(status) = case["status"].as_str() {
            let is = |key: &str| case[key].as_bool().unwrap_or_default();
            let got = NodeState::of(status, is("pending"), is("streaming"));
            assert_eq!(json!(state_name(got)), case["is"], "{case}");
            continue;
        }
        let name = format!("fleet {} step {}", case["fleet"], case["step"]);
        let (w, h) = (
            case["w"].as_f64().expect("a width"),
            case["h"].as_f64().expect("a height"),
        );
        let card = case["card"].as_f64().unwrap_or(layout::CARD_H);
        let sessions = case["sessions"].as_array().expect("sessions");
        let sessions: Vec<TreeSession> = sessions.iter().map(session).collect();
        let expanded = case["expanded"].as_array().expect("projects");
        let expanded: HashSet<String> = expanded
            .iter()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect();

        let columns = layout::columns(&sessions, &expanded, &collation);
        let total = columns.iter().map(|c| c.rows.len()).sum();
        let max_rows = layout::stack_rows(total, w, h, card);
        let mut columns = layout::spill(columns, max_rows);
        if case["flat"] == true {
            columns = layout::flat(columns);
        }
        let stacks: Vec<Stack> = columns
            .iter()
            .map(|column| stack(column, &expanded, &case["sizes"]))
            .collect();
        let keep = last.as_ref().filter(|_| case["kept"] == true);
        let hub = Size { w: 168.0, h: 64.0 };
        let out = layout::place(w, h, hub, card, &stacks, keep);
        assert_same(&answer(max_rows, &columns, &out), &case["is"], &name);
        last = Some(out);
    }
}

fn strings(value: &Value) -> Vec<String> {
    let strings = value.as_array().into_iter().flatten();
    strings
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn camera_event(event: &Value) -> CameraEvent {
    match event["type"].as_str().expect("an event's type") {
        "changes" => CameraEvent::Changes {
            needs: strings(&event["needs"]),
            failed: strings(&event["failed"]),
            fresh: strings(&event["fresh"]),
            resolved: strings(&event["resolved"]),
        },
        "steer" => CameraEvent::Steer,
        "recenter" => CameraEvent::Recenter,
        "return" => CameraEvent::Return,
        "enter" => CameraEvent::Enter,
        "tick" => CameraEvent::Tick,
        other => panic!("no such event: {other}"),
    }
}

fn moment(moment: &Value) -> Moment {
    let is = |key: &str| moment[key].as_bool().expect("a flag");
    let ms = |key: &str| moment[key].as_f64().expect("a time");
    Moment {
        now: ms("now"),
        may_move: is("mayMove"),
        reading: is("reading"),
        idle_for: ms("idleFor"),
        waiting: strings(&moment["waiting"]),
        in_view: strings(&moment["inView"]).into_iter().collect(),
        live_out_of_view: is("liveOutOfView"),
        overview_stale: is("overviewStale"),
        layout_still: ms("layoutStill"),
    }
}

/// The policy as the fixture writes it: `null` for a time that never was.
fn policy(policy: &Policy, fly: Option<Frame>) -> Value {
    let time = |at: f64| (at != f64::NEG_INFINITY).then_some(at);
    json!({
        "base": match policy.base {
            Base::Overview => "overview",
            Base::Attend => "attend",
            Base::User => "user",
        },
        "attending": policy.attending,
        "lastAutoAt": time(policy.last_auto_at),
        "lastTargetAt": policy.last_target_at,
        "resumeIdle": policy.resume_idle,
        "answeredAt": policy.answered_at,
        "deferred": policy.deferred,
        "fly": fly.map(|frame| match frame {
            Frame::Live => "live".to_owned(),
            Frame::Card(id) => format!("card:{id}"),
        }),
    })
}

#[test]
fn the_camera_moves_when_it_does_in_the_ui() {
    let place = |v: &Value| {
        let at = |i: usize| v[i].as_f64().expect("a number");
        (at(0), at(1), at(2))
    };
    for (nth, case) in fixture::<Value>("fleet-camera").iter().enumerate() {
        if let Some(drift) = case["drift"].as_array() {
            let size = |i: usize| drift[i].as_f64().expect("a size");
            let got = camera::drifted(place(&drift[0]), place(&drift[1]), size(2), size(3));
            assert_eq!(json!(got), case["is"], "{case}");
            continue;
        }
        let mut camera = Policy::default();
        for (k, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            let fly = camera.decide(&camera_event(&step["event"]), &moment(&step["moment"]));
            let case = format!("camera {nth} step {k}: {step}");
            assert_same(&policy(&camera, fly), &step["is"], &case);
        }
    }
}

#[test]
fn a_flight_takes_the_path_it_takes_in_the_ui() {
    #[derive(Deserialize)]
    struct Case {
        from: [f64; 3],
        to: [f64; 3],
        who: String,
        reduced: bool,
        duration: f64,
        is: Vec<(f64, [f64; 3], bool)>,
    }
    let view = |[cx, cy, w]: [f64; 3]| View { cx, cy, w };
    for (nth, case) in fixture::<Case>("fleet-flight").into_iter().enumerate() {
        let mover = match case.who.as_str() {
            "user" => Mover::User,
            _ => Mover::Auto,
        };
        let flight = Flight::plan(view(case.from), view(case.to), mover, 5000.0, case.reduced);
        assert!(near(flight.duration(), case.duration), "flight {nth}");
        for (time, ui, landed) in case.is {
            let (got, done) = flight.at(time);
            // The path subtracts large numbers that are nearly the same, so its
            // place is a little less exact than its width.
            let close = |a: f64, b: f64| (a - b).abs() <= 1e-6 * case.from[2];
            let same = close(got.cx, ui[0]) && close(got.cy, ui[1]) && near(got.w, ui[2]);
            assert!(
                same && done == landed,
                "flight {nth} at {time}: {got:?}, UI {ui:?}"
            );
        }
    }
}
