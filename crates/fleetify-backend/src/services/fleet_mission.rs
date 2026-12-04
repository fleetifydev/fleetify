//! Fleet missions: the work a session gives other agents for one request,
//! so that the agents on it work as a team and the session hears back.
//!
//! A dispatched task used to end in a card on the caller's chat and nothing
//! more. Fleet (the Staff Agent) said it would report back, but no turn of
//! its ran when the results came in, so it could neither check them nor send
//! the next step; an agent that used `dispatch_to_agent` never got its result
//! at all. And each agent knew only its own task: not the user's request,
//! nor who else worked on it, in which folder.
//!
//! Fleet is a command center: many requests run on it at once, each with
//! agents of its own. So a mission is one request, not one caller. Each
//! message the user writes to a session opens one ([`open`]), and so does
//! each Fleet Hub batch ([`create`]). The tasks the session gives out while
//! that turn runs belong to it ([`expect`], [`task_started`]); so do those
//! it gives out in the turns that hand it the mission's reports. Every
//! dispatch path (Fleet's `[[DISPATCH]]` and `[[SPAWN]]`, the dispatch tool,
//! the Fleet Hub's batches) runs through `routers::chat::run_dispatched_task`,
//! which records the task here when it starts, and ends it when its
//! `dispatch_result` is persisted ([`task_finished`]).
//!
//! Once the last task of a mission has ended, its reports are due, whatever
//! the session's other missions still run: they go to the caller as a turn
//! of its own, the [`AGENT_RESULTS_MARKER`] message ([`results_text`]), sent
//! through the session runtime ([`use_runtime`]) like a message the user
//! typed. The runtime runs it once the session is free, after the turn in
//! flight or the dispatched task the session works on, with no window open.
//! Fleet then checks the reports, sends the next tasks or answers the user.
//! [`MAX_RESULT_ROUNDS`] such turns per request keep it from looping;
//! interrupting the turn mutes its mission's reports.
//!
//! The tasks carry a team briefing ([`briefing`]): the request, the other
//! agents on it and their tasks, the agents of other requests that work in
//! the same folder right now, and the report to end with.
//!
//! In memory only, like `fleet_delegate`'s batches: a restart ends every
//! dispatched run anyway.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, Weak};
use std::time::Instant;

use fleetify_session_runtime::{Command, CommandOutcome, Op, Supervisor};
use serde_json::{json, Value};

use crate::models::session::Session;
use crate::services::dispatch::neutralize_directives;

/// The marker on the turn that hands a session the reports of the agents it
/// gave work to. Like `[fleet:agent-history]`, the message is stored with
/// it, for the renderer to show as one line, and the agent gets it without.
pub(crate) const AGENT_RESULTS_MARKER: &str = "[fleet:agent-results]";

/// How one report starts in that message. The renderer counts them.
const REPORT_HEADER: &str = "[AGENT RESULT: ";

/// How many turns with reports one request gets. The last one tells the
/// session to stop sending work and say where things stand; the reports of
/// work it sends anyway stay on their cards.
pub(crate) const MAX_RESULT_ROUNDS: u32 = 4;

/// The request as a mission keeps it.
const REQUEST_CHARS: usize = 2_000;
/// The request as a briefing quotes it.
const BRIEF_REQUEST_CHARS: usize = 600;
/// Another agent's task as a briefing names it.
const BRIEF_TASK_CHARS: usize = 240;
/// A task as the reports name it.
const REPORT_TASK_CHARS: usize = 400;
/// One report, at most: its end, where an agent sums up.
const REPORT_CHARS: usize = 4_000;
/// All the reports of one turn together; each gets its share of it.
const REPORTS_CHARS: usize = 24_000;
/// Another request as the reports name it.
const OTHER_REQUEST_CHARS: usize = 120;
/// Missions kept. Idle ones go first, the oldest first.
const MAX_MISSIONS: usize = 300;

/// The title of Fleet's own session.
const STAFF_TITLE: &str = "Staff Agent";

/// Whether `session` is Fleet's (the Staff Agent's).
pub(crate) fn is_staff(session: &Session) -> bool {
    session.title == STAFF_TITLE
}

/// One agent on a mission, as the briefings and the reports name it.
#[derive(Debug, Clone)]
pub struct Member {
    /// Its session. A spawn not yet created has a stand-in.
    pub target_id: String,
    pub name: String,
    /// Its project folder; empty when unknown.
    pub folder: String,
    /// Its task, as the caller wrote it.
    pub task: String,
}

impl Member {
    pub fn of(target: &Session, task: &str) -> Self {
        Member {
            target_id: target.id.clone(),
            name: target.title.clone(),
            folder: target.project_path.clone(),
            task: task.to_string(),
        }
    }
}

struct Task {
    member: Member,
    /// The run's whole text, which the report is taken from
    /// ([`record_report`]); the result card only holds its start.
    full: Option<String>,
    /// Whether it succeeded, and its report. `None` while it runs.
    outcome: Option<(bool, String)>,
    /// When it started, and the agent and model it runs on, for the
    /// product-analytics events ([`product_event`]).
    started: Instant,
    provider: String,
    model: Option<String>,
}

struct Mission {
    /// The session that gives the work out and gets the reports.
    caller: String,
    user_id: Option<String>,
    /// Fleet's: the reports turn speaks of the user's request.
    staff: bool,
    request: Option<String>,
    rounds_left: u32,
    /// The user stopped its turn: no reports turn until they write again.
    muted: bool,
    tasks: Vec<Task>,
    /// Every task has ended and the reports wait to be handed over.
    due: bool,
    /// Its reports went to the caller, whose turn with them hasn't started
    /// yet: that turn's tasks join it ([`enter`]).
    handed_over: bool,
    touched: Instant,
    /// For the product-analytics events ([`product_event`]): a random id,
    /// where the mission came from ("fleet", "session", "hub_batch" or
    /// "agent"), and how many tasks it has given out over every round.
    uid: String,
    origin: &'static str,
    dispatched: u32,
}

impl Mission {
    fn running(&self) -> bool {
        self.tasks.iter().any(|t| t.outcome.is_none())
    }
}

#[derive(Default)]
struct Registry {
    missions: HashMap<u64, Mission>,
    next_mission: u64,
    /// The mission of the turn a session runs now.
    turns: HashMap<String, u64>,
    /// The mission of the tasks a caller gives out outside any turn of the
    /// chat's: an agent that uses the dispatch tool in a dispatched run.
    loose: HashMap<String, u64>,
    /// The mission a task given out now belongs to, until its run starts:
    /// by caller and the text the target is given.
    expected: HashMap<(String, String), u64>,
    /// The mission of each reports send in flight, by its command ID, until
    /// its turn starts ([`results_turn`]).
    results: HashMap<String, u64>,
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

// ── The runtime ──

fn runtime_cell() -> &'static RwLock<Weak<Supervisor>> {
    static RUNTIME: OnceLock<RwLock<Weak<Supervisor>>> = OnceLock::new();
    RUNTIME.get_or_init(|| RwLock::new(Weak::new()))
}

/// The session runtime the reports go through, from the app's start. Held
/// weakly: the runtime's shutdown is the app's. Until it is set (the unit
/// tests never set it), reports stay due.
pub(crate) fn use_runtime(rt: &Arc<Supervisor>) {
    *runtime_cell().write().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(rt);
}

fn runtime() -> Option<Arc<Supervisor>> {
    runtime_cell()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .upgrade()
}

/// The mission whose reports the send `command_id` hands over, if it is
/// such a send: its turn is that mission's. Asked once, when the turn starts.
pub(crate) fn results_turn(command_id: &str) -> Option<u64> {
    registry().results.remove(command_id)
}

// ── Missions and turns ──

/// A new mission of `caller`'s for `request`, outside any turn of its: a
/// Fleet Hub batch.
pub(crate) fn create(caller: &str, user_id: Option<&str>, staff: bool, request: &str) -> u64 {
    let mut reg = registry();
    new_mission(&mut reg, caller, user_id, staff, request, "hub_batch")
}

/// The user wrote `request` to the session, whose turn starts: a new
/// mission, for the tasks the turn gives out.
pub(crate) fn open(session_id: &str, user_id: Option<&str>, staff: bool, request: &str) -> u64 {
    let mut reg = registry();
    let origin = if staff { "fleet" } else { "session" };
    let id = new_mission(&mut reg, session_id, user_id, staff, request, origin);
    set_turn(&mut reg, session_id, id);
    id
}

/// The turn the session starts now is `mission`'s: the one that hands it
/// the mission's reports.
pub(crate) fn enter(session_id: &str, mission: u64) {
    let mut reg = registry();
    if let Some(m) = reg.missions.get_mut(&mission) {
        m.handed_over = false;
        set_turn(&mut reg, session_id, mission);
    } else if let Some(old) = reg.turns.remove(session_id) {
        drop_if_unused(&mut reg, old);
    }
}

/// The session's turns ended for now.
pub(crate) fn leave(session_id: &str) {
    let mut reg = registry();
    if let Some(old) = reg.turns.remove(session_id) {
        drop_if_unused(&mut reg, old);
    }
}

/// The mission of the turn the session runs now.
pub(crate) fn turn_mission(session_id: &str) -> Option<u64> {
    registry().turns.get(session_id).copied()
}

/// The request of `mission`.
pub(crate) fn request_of(mission: Option<u64>) -> Option<String> {
    let id = mission?;
    registry().missions.get(&id).and_then(|m| m.request.clone())
}

/// The user stopped the session's turn: the reports of its mission stay on
/// their cards; the session's other requests go on as they were.
pub(crate) fn mute(session_id: &str) {
    let mut reg = registry();
    let Some(id) = reg.turns.get(session_id).copied() else {
        return;
    };
    if let Some(m) = reg.missions.get_mut(&id) {
        m.muted = true;
        m.due = false;
        m.tasks.retain(|t| t.outcome.is_none());
        if m.dispatched > 0 {
            product_event(
                "fleet_mission_stopped",
                json!({
                    "mission_id": m.uid,
                    "origin": m.origin,
                    "reason": "interrupted",
                    "running_tasks": m.tasks.len(),
                }),
            );
        }
    }
}

fn new_mission(
    reg: &mut Registry,
    caller: &str,
    user_id: Option<&str>,
    staff: bool,
    request: &str,
    origin: &'static str,
) -> u64 {
    prune(reg);
    reg.next_mission += 1;
    let id = reg.next_mission;
    let request = clean_request(request);
    reg.missions.insert(
        id,
        Mission {
            caller: caller.to_string(),
            user_id: user_id.map(String::from),
            staff,
            request: (!request.is_empty()).then_some(request),
            rounds_left: MAX_RESULT_ROUNDS,
            muted: false,
            tasks: Vec::new(),
            due: false,
            handed_over: false,
            touched: Instant::now(),
            uid: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
            origin,
            dispatched: 0,
        },
    );
    id
}

fn set_turn(reg: &mut Registry, session_id: &str, mission: u64) {
    if let Some(old) = reg.turns.insert(session_id.to_string(), mission) {
        if old != mission {
            drop_if_unused(reg, old);
        }
    }
}

/// A mission whose turn gave nothing out is done with.
fn drop_if_unused(reg: &mut Registry, id: u64) {
    let unused = reg
        .missions
        .get(&id)
        .is_some_and(|m| m.tasks.is_empty() && !m.due && !m.handed_over)
        && !reg.expected.values().any(|e| *e == id)
        && !reg.turns.values().any(|t| *t == id)
        && !reg.loose.values().any(|l| *l == id);
    if unused {
        reg.missions.remove(&id);
    }
}

/// Drop idle missions past [`MAX_MISSIONS`], the oldest first.
fn prune(reg: &mut Registry) {
    if reg.missions.len() < MAX_MISSIONS {
        return;
    }
    let mut idle: Vec<(u64, Instant)> = reg
        .missions
        .iter()
        .filter(|(id, m)| {
            !m.running()
                && !m.due
                && !reg.turns.values().any(|t| t == *id)
                && !reg.expected.values().any(|e| e == *id)
        })
        .map(|(id, m)| (*id, m.touched))
        .collect();
    idle.sort_by_key(|(_, touched)| *touched);
    let excess = reg.missions.len() + 1 - MAX_MISSIONS;
    for (id, _) in idle.into_iter().take(excess) {
        reg.missions.remove(&id);
        reg.loose.retain(|_, l| *l != id);
    }
}

// ── Tasks ──

/// `caller` gives out a task whose target will be given `given`: it belongs
/// to `mission`. Called before the run is spawned, which may start late.
pub(crate) fn expect(caller: &str, given: &str, mission: u64) {
    registry()
        .expected
        .insert((caller.to_string(), given.to_string()), mission);
}

/// A task `caller` expected that never got a run.
pub(crate) fn unexpect(caller: &str, given: &str) {
    let mut reg = registry();
    if let Some(id) = reg
        .expected
        .remove(&(caller.to_string(), given.to_string()))
    {
        drop_if_unused(&mut reg, id);
    }
}

/// `caller` gave `target` a task, whose run starts now, given `given`;
/// `task` is the task as the caller wrote it. A session's own first task (a
/// spawn's kickoff with no caller) is no one's mission.
pub(crate) fn task_started(caller: &str, target: &Session, given: &str, task: &str) {
    if caller == target.id {
        return;
    }
    let mut reg = registry();
    let expected = reg
        .expected
        .remove(&(caller.to_string(), given.to_string()));
    let id = expected
        .or_else(|| reg.turns.get(caller).copied())
        .or_else(|| reg.loose.get(caller).copied())
        .filter(|id| reg.missions.contains_key(id))
        .unwrap_or_else(|| {
            let id = new_mission(
                &mut reg,
                caller,
                target.user_id.as_deref(),
                false,
                "",
                "agent",
            );
            reg.loose.insert(caller.to_string(), id);
            id
        });
    let Some(m) = reg.missions.get_mut(&id) else {
        return;
    };
    if m.user_id.is_none() {
        m.user_id = target.user_id.clone();
    }
    m.tasks
        .retain(|t| !(t.member.target_id == target.id && t.outcome.is_none()));
    m.tasks.push(Task {
        member: Member::of(target, task),
        full: None,
        outcome: None,
        started: Instant::now(),
        provider: target.tool.clone(),
        model: target.model_name.clone(),
    });
    m.due = false;
    m.touched = Instant::now();
    m.dispatched += 1;
    product_event(
        "fleet_task_dispatched",
        json!({
            "mission_id": m.uid,
            "origin": m.origin,
            "task_number": m.dispatched,
            "provider": target.tool,
            "model": target.model_name,
        }),
    );
}

/// The whole text of `target`'s run for `caller`, which its report is taken
/// from when it ends.
pub(crate) fn record_report(caller: &str, target_id: &str, text: &str) {
    let mut reg = registry();
    if let Some(t) = running_task(&mut reg, caller, target_id) {
        t.full = Some(text.to_string());
    }
}

/// `target`'s run for `caller` ended, with `summary` on its result card. The
/// last one of a mission to end makes its reports due, and they go to the
/// caller; `target` itself may have reports waiting until it was free.
pub(crate) fn task_finished(caller: &str, target_id: &str, success: bool, summary: &str) {
    let mut reg = registry();
    let mut ended = None;
    for (id, m) in reg.missions.iter_mut() {
        if m.caller != caller {
            continue;
        }
        let Some(t) = m
            .tasks
            .iter_mut()
            .find(|t| t.member.target_id == target_id && t.outcome.is_none())
        else {
            continue;
        };
        let full = t.full.take().filter(|f| !f.trim().is_empty());
        let report = match (success, full) {
            (true, Some(full)) => full,
            _ => summary.to_string(),
        };
        t.outcome = Some((success, report));
        let duration_ms = u64::try_from(t.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (provider, model) = (t.provider.clone(), t.model.clone());
        m.touched = Instant::now();
        product_event(
            "fleet_task_finished",
            json!({
                "mission_id": m.uid,
                "origin": m.origin,
                "success": success,
                "duration_ms": duration_ms,
                "provider": provider,
                "model": model,
            }),
        );
        if !m.running() {
            if m.muted || m.rounds_left == 0 {
                if !m.muted {
                    // The reports would start a round past the limit.
                    product_event(
                        "fleet_mission_stopped",
                        json!({
                            "mission_id": m.uid,
                            "origin": m.origin,
                            "reason": "round_limit",
                            "running_tasks": 0,
                        }),
                    );
                }
                m.tasks.clear();
            } else {
                m.due = true;
            }
        }
        ended = Some(*id);
        break;
    }
    if let Some(id) = ended {
        flush_mission(&mut reg, id);
        drop_if_unused(&mut reg, id);
    }
}

fn running_task<'a>(reg: &'a mut Registry, caller: &str, target_id: &str) -> Option<&'a mut Task> {
    reg.missions
        .values_mut()
        .filter(|m| m.caller == caller)
        .flat_map(|m| m.tasks.iter_mut())
        .find(|t| t.member.target_id == target_id && t.outcome.is_none())
}

/// How many reports a reports message holds.
pub(crate) fn report_count(text: &str) -> usize {
    text.lines()
        .filter(|l| l.starts_with(REPORT_HEADER))
        .count()
}

/// Hand a due mission its reports: a send of the backend's own to its
/// caller, which the runtime queues behind whatever the session runs now.
fn flush_mission(reg: &mut Registry, id: u64) {
    let Some(m) = reg.missions.get(&id) else {
        return;
    };
    if !m.due || m.running() {
        return;
    }
    let Some(rt) = runtime() else {
        return;
    };
    let caller = m.caller.clone();
    let rounds_after = m.rounds_left.saturating_sub(1);
    // Counted now, before the handed-over tasks are dropped below; sent only
    // once the runtime has taken the reports turn.
    let returned = json!({
        "mission_id": m.uid,
        "origin": m.origin,
        "reports": m.tasks.iter().filter(|t| t.outcome.is_some()).count(),
        "succeeded": m.tasks.iter().filter(|t| matches!(t.outcome, Some((true, _)))).count(),
        "round": MAX_RESULT_ROUNDS - rounds_after,
    });
    let text = results_text(reg, id, rounds_after);
    let command_id = uuid::Uuid::new_v4().to_string();
    reg.results.insert(command_id.clone(), id);
    if let Some(m) = reg.missions.get_mut(&id) {
        m.rounds_left = rounds_after;
        m.due = false;
        m.handed_over = true;
        m.tasks.retain(|t| t.outcome.is_none());
    }
    // A caller's loose tasks after this start a mission of their own; what
    // its reports turn gives out stays with this one.
    reg.loose.retain(|_, l| *l != id);
    let cmd = Command {
        id: command_id.clone(),
        owner_epoch: None,
        expires_at_ms: chrono::Utc::now().timestamp_millis() + 600_000,
        op: Op::Send { text },
    };
    tokio::spawn(async move {
        if let CommandOutcome::Rejected(why) = rt.command(&caller, cmd).await {
            tracing::warn!(
                target: "fleet-backend",
                session_id = %caller,
                mission = id,
                ?why,
                "the reports of a mission could not be sent to its caller"
            );
            registry().results.remove(&command_id);
        } else {
            product_event("fleet_reports_returned", returned);
        }
    });
}

/// A product-analytics event about a mission, for PostHog: sent only when
/// the user turned product analytics on (`posthog::enqueue_if_enabled`),
/// and mapped there field by field. Ids, counts, durations, agents and
/// models only, never the request, a task or a report. Fire and forget;
/// outside a Tokio runtime (unit tests) nothing is sent.
fn product_event(kind: &str, mut props: Value) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    props["kind"] = json!(kind);
    props["occurred_at"] =
        json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    handle.spawn(async move {
        crate::services::telemetry::posthog::enqueue_if_enabled(&props).await;
    });
}

// ── The team ──

/// `wave`, the agents a mission gives work to at once, and the agents still
/// on its earlier tasks: the team a briefing names.
pub(crate) fn team_with(mission: Option<u64>, mut wave: Vec<Member>) -> Vec<Member> {
    let reg = registry();
    if let Some(m) = mission.and_then(|id| reg.missions.get(&id)) {
        for t in m.tasks.iter().filter(|t| t.outcome.is_none()) {
            if !wave.iter().any(|w| w.target_id == t.member.target_id) {
                wave.push(t.member.clone());
            }
        }
    }
    wave
}

/// The agents that work in `folder` now for another mission than
/// `mission`, of the same user's: they share its files with the task.
pub(crate) fn neighbours(mission: Option<u64>, user_id: Option<&str>, folder: &str) -> Vec<Member> {
    if folder.is_empty() {
        return Vec::new();
    }
    let reg = registry();
    let mut out: Vec<Member> = Vec::new();
    for (id, m) in &reg.missions {
        if Some(*id) == mission || (user_id.is_some() && m.user_id.as_deref() != user_id) {
            continue;
        }
        for t in m.tasks.iter().filter(|t| t.outcome.is_none()) {
            if t.member.folder == folder && !out.iter().any(|o| o.target_id == t.member.target_id) {
                out.push(t.member.clone());
            }
        }
    }
    out
}

/// The briefing a task from Fleet ends with: the request, the other agents
/// on it and their tasks, the agents of other requests in the same folder,
/// and the report to end with. `team` may hold `me`; it is left out.
pub(crate) fn briefing(
    request: Option<&str>,
    me: &Member,
    team: &[Member],
    neighbours: &[Member],
) -> String {
    let others: Vec<&Member> = team
        .iter()
        .filter(|m| m.target_id != me.target_id)
        .collect();
    let neighbours: Vec<&Member> = neighbours
        .iter()
        .filter(|n| {
            n.target_id != me.target_id && !others.iter().any(|o| o.target_id == n.target_id)
        })
        .collect();
    let same_folder = |o: &Member| !me.folder.is_empty() && o.folder == me.folder;
    let mut out = String::from("\n\n---\nTeam context from Fleet:\n");
    if let Some(request) = request.map(str::trim).filter(|r| !r.is_empty()) {
        out.push_str(&format!(
            "- The user's request: \"{}\"\n",
            one_line(&head(request, BRIEF_REQUEST_CHARS))
        ));
    }
    if !others.is_empty() {
        out.push_str(&format!(
            "- You're one of {} agents working on it. The others:\n",
            others.len() + 1
        ));
        for o in &others {
            let place = if same_folder(o) {
                "same folder as you".to_string()
            } else if o.folder.is_empty() {
                "folder not known yet".to_string()
            } else {
                format!("folder {}", folder_name(&o.folder))
            };
            out.push_str(&format!(
                "  - {} ({place}): {}\n",
                one_line(&o.name),
                one_line(&head(&o.task, BRIEF_TASK_CHARS))
            ));
        }
        out.push_str(
            "- Do only your part. Don't change, revert or reformat files that belong to \
             another agent's part; if yours needs a change there, say so in your report \
             instead.\n",
        );
    }
    if !neighbours.is_empty() {
        out.push_str("- Other agents work in your folder right now, on other requests:\n");
        for n in &neighbours {
            out.push_str(&format!(
                "  - {}: {}\n",
                one_line(&n.name),
                one_line(&head(&n.task, BRIEF_TASK_CHARS))
            ));
        }
        out.push_str(
            "  Leave the files their tasks are about alone, and if one of them changed \
             something you rely on, work with it as it is now.\n",
        );
    }
    if others.iter().any(|o| same_folder(o)) || !neighbours.is_empty() {
        out.push_str(
            "- Since others share your folder, keep to the files your task is about, and \
             don't run anything that rewrites the whole project or its git state (a \
             formatter over every file, a dependency upgrade, git checkout, reset or \
             stash).\n",
        );
    }
    out.push_str(
        "- When you're done, end with a short report for Fleet: what you did, the files \
         you changed, how to check it, and anything the others or the user need to know \
         (names, interfaces, commands, open problems). Fleet reads every report and sends \
         the next steps.\n",
    );
    out
}

/// The note a task from another agent ends with: its report goes back to
/// that agent.
pub(crate) fn caller_note(caller_title: &str) -> String {
    format!(
        "\n\n---\nThis task comes from the agent \"{}\", through Fleetify. When you're done, \
         end with a short report: what you did, the files you changed, and anything it needs \
         to know. Your report goes back to it.\n",
        one_line(caller_title)
    )
}

// ── The reports message ──

/// The message that hands a mission's caller its reports. Agent text goes in
/// with its double brackets neutralised, as READ_AGENT's histories do: the
/// caller may repeat a report, and no directive may ride in one.
fn results_text(reg: &Registry, id: u64, rounds_after: u32) -> String {
    let Some(m) = reg.missions.get(&id) else {
        return String::new();
    };
    let done: Vec<(&Member, bool, &str)> = m
        .tasks
        .iter()
        .filter_map(|t| {
            t.outcome
                .as_ref()
                .map(|(ok, report)| (&t.member, *ok, report.as_str()))
        })
        .collect();
    let mut out = format!("{AGENT_RESULTS_MARKER}\n");
    if m.staff {
        out.push_str(
            "The agents you gave work to for one of the user's requests have finished, and \
             their reports are below. This message comes from Fleetify, not from the user: \
             the user hasn't seen your answer to it yet.\n",
        );
        if let Some(request) = &m.request {
            out.push_str("\nThe user's request:\n");
            out.push_str(request);
            out.push('\n');
        }
    } else {
        out.push_str(
            "The agents you sent tasks to with dispatch_to_agent have finished, and their \
             reports are below. This message comes from Fleetify, not from the user.\n",
        );
    }
    let share = (REPORTS_CHARS / done.len().max(1)).clamp(800, REPORT_CHARS);
    for (member, ok, report) in &done {
        out.push_str(&format!(
            "\n{REPORT_HEADER}{} · {}]\n",
            neutralize_directives(&one_line(&member.name)),
            if *ok { "done" } else { "failed" },
        ));
        if !member.folder.is_empty() {
            out.push_str(&format!("Folder: {}\n", member.folder));
        }
        out.push_str(&format!(
            "Task: {}\n",
            neutralize_directives(&one_line(&head(&member.task, REPORT_TASK_CHARS))),
        ));
        out.push_str(if *ok {
            "Report:\n"
        } else {
            "What went wrong:\n"
        });
        // Its end, where an agent sums up what it did.
        let report = report.trim();
        out.push_str(&neutralize_directives(&if report.is_empty() {
            "(no text)".to_string()
        } else {
            tail(report, share)
        }));
        out.push('\n');
    }
    // The caller's other requests that still run, so it keeps them apart.
    let others: Vec<&Mission> = reg
        .missions
        .iter()
        .filter(|(oid, o)| **oid != id && o.caller == m.caller && o.running())
        .map(|(_, o)| o)
        .collect();
    if !others.is_empty() {
        out.push_str("\nYour other requests still in progress (their reports come separately):\n");
        for o in others {
            let agents: Vec<String> = o
                .tasks
                .iter()
                .filter(|t| t.outcome.is_none())
                .map(|t| neutralize_directives(&one_line(&t.member.name)))
                .collect();
            let request = o.request.as_deref().unwrap_or("(no request text)");
            out.push_str(&format!(
                "- \"{}\": {} working\n",
                one_line(&head(request, OTHER_REQUEST_CHARS)),
                agents.join(", ")
            ));
        }
    }
    out.push_str("\nWhat to do now:\n");
    if m.staff {
        out.push_str(
            "- Check each report against this request. A report shows what its agent did: \
             don't tell the user more than it says.\n\
             - If a part is missing, failed, or two reports don't fit together, send a \
             follow-up task to the agent that owns that part, with what the others reported \
             that it needs. Tasks that don't depend on each other go out in the same response.\n\
             - If the request is done, give the user one answer for it that brings the reports \
             together: what was done, what to check, and what is still open. Say which request \
             you're answering when others are open.\n\
             - A task that was stopped (by the user, or with STOP) stays stopped: don't send it \
             again unless the user asks.\n",
        );
    } else {
        out.push_str(
            "- Go on with your own task using these reports. If one shows a problem in work \
             you depend on, you may send that agent a follow-up task.\n",
        );
    }
    if rounds_after == 0 {
        out.push_str(if m.staff {
            "- This is the last automatic report for this request: don't send more tasks \
             for it now. Tell the user where it stands and ask before going further.\n"
        } else {
            "- This is the last automatic report for this task: don't send more tasks now. \
             Finish with what you have.\n"
        });
    } else {
        out.push_str(&format!(
            "- The reports of tasks you send for it now come back to you the same way \
             ({rounds_after} more time{} for this request).\n",
            if rounds_after == 1 { "" } else { "s" },
        ));
    }
    out
}

fn clean_request(text: &str) -> String {
    let text = text.trim();
    let text = text
        .strip_prefix("[AUTO MODE]")
        .map_or(text, str::trim_start);
    head(text, REQUEST_CHARS)
}

/// The first `max` characters of `s`, marked when cut.
fn head(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

/// The last `max` characters of `s`, marked when cut.
fn tail(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let mut out = String::from("…");
    out.extend(s.chars().skip(n - max));
    out
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn folder_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(path)
}
