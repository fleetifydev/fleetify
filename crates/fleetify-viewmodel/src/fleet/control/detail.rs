//! The details of the picked row.

use std::collections::HashMap;

use fleetify_client::protocol::{Billing, KeyCheck, McpServer, McpStatus, PlanWindow, Session};

use super::super::layout::NodeState;
use super::super::text::model_name;
use super::perf::{self, Running};
use super::{
    account_name, account_sign, counted, is_signed_out, joined, name_of_model, state_name, tokens,
    tool_name, when, Agent, Bar, Block, Chip, Choice, Fact, Fleet, Label, Mini, Now, Part,
    PartKind, Project, Pull, Row, Rules, Server, Setting, Sign, Since, Stat, Subject, Text, Tone,
    EFFORTS, STATES,
};
use crate::agents::models::effort_label;
use crate::agents::modes::{current, is_allowed, permission_of, Mode};
use crate::chat::orders::Context;
use crate::chat::LiveTone;
use crate::clock;
use crate::fleet::map::CameraMode;
use crate::fleet::turn::FleetMode;
use crate::usage::{
    percent, plan_name, provider_name, resets, window_name, Account, Plan, Run, Setup,
};

/// How a session's agent works.
#[derive(Debug, Clone, PartialEq)]
pub struct Controls {
    pub id: String,
    /// What it may do without asking. Empty for an agent that has no modes.
    pub modes: Vec<Mode>,
    pub mode: Option<Mode>,
    pub effort: String,
    /// In dollars.
    pub used: f64,
    pub limit: Option<f64>,
}

impl Controls {
    fn of(session: &Session, fleet: &Fleet) -> Self {
        let id = session.permission_mode.as_str();
        let mut modes = permission_of(fleet.catalogue, &session.tool).modes();
        // Its own stays, whatever the settings allow.
        modes.retain(|mode| mode.id == id || is_allowed(&mode.id, fleet.bypass_allowed));
        Self {
            id: session.id.clone(),
            mode: match id {
                "" => modes.first().cloned(),
                id => current(&modes, id).cloned(),
            },
            modes,
            effort: session.effort.clone().unwrap_or_else(|| "high".to_owned()),
            used: session.budget_used,
            limit: session.budget_limit,
        }
    }
}

/// Why a provider didn't answer.
pub(super) fn why_not(check: &KeyCheck) -> String {
    let KeyCheck::Failed { code, message } = check else {
        return String::new();
    };
    let says = |why: &Option<String>| why.clone().filter(|why| !why.is_empty());
    let why = says(message).or_else(|| says(code));
    why.unwrap_or_else(|| "Failed".to_owned())
}

/// A duration as it is said: "840ms", "4.2s", "2m 14s", "1h 5m".
fn took(ms: f64) -> String {
    let minutes = (ms / 60_000.0).floor() as u64;
    let seconds = (ms % 60_000.0 / 1000.0).round() as u64;
    match ms {
        ..1000.0 => format!("{}ms", ms.round()),
        ..10_000.0 => format!("{:.1}s", ms / 1000.0),
        ..60_000.0 => format!("{:.0}s", ms / 1000.0),
        _ if minutes >= 60 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ if seconds == 0 => format!("{minutes}m"),
        _ => format!("{minutes}m {seconds}s"),
    }
}

fn head(sign: Sign, title: impl Into<String>, chip: Option<Chip>) -> Block {
    Block::Head {
        sign,
        title: title.into(),
        chip,
        key: None,
    }
}

fn chip(text: impl Into<String>, tone: Tone) -> Option<Chip> {
    Some(Chip {
        text: text.into(),
        tone,
    })
}

fn part(kind: PartKind, label: Label, blocks: Vec<Block>) -> Block {
    Block::Part(Part::new(kind, label, blocks))
}

impl<'a> Fleet<'a> {
    /// The details of the picked row. Without one, the fleet at a glance.
    pub fn detail(&self, row: Option<&Row>) -> Vec<Block> {
        let Some(row) = row else {
            return self.glance(None);
        };
        let detail = match &row.about {
            Subject::Glance => None,
            Subject::Fleet(_) => return self.glance(Some(row.sub.clone())),
            Subject::Agent(id) => self.agent(id).map(|agent| self.agent_detail(agent)),
            Subject::Project(name) => {
                let mut projects = self.projects().into_iter();
                let project = projects.find(|project| project.name == name);
                project.map(|project| self.project_detail(&project))
            }
            Subject::Turn(id) => self.agent(id).map(|agent| self.turn_detail(agent)),
            Subject::Whole | Subject::Tool(_) | Subject::Model(_) => self.figures(&row.about),
            Subject::Account(provider, account) => {
                let sessions = self.sessions();
                let accounts = self.usage.accounts_of(&sessions, self.now);
                let mut accounts = accounts.iter();
                accounts
                    .find(|a| a.provider == *provider && a.account == *account)
                    .map(|account| self.account_detail(account))
            }
            Subject::Setting(setting) => Some(self.setting_detail(*setting)),
            Subject::Server(name) => {
                let mut servers = self.servers.iter();
                let server = servers.find(|server| server.name == *name);
                server.map(|server| self.server_detail(server))
            }
            Subject::Key(provider) => {
                let check = self.keys.and_then(|keys| keys.get(provider));
                check.map(|check| key_detail(provider, check))
            }
            Subject::Command(_) => {
                let key = Some(row.meta.clone()).filter(|key| !key.is_empty());
                return vec![Block::Head {
                    sign: Sign::Command,
                    title: row.title.clone(),
                    chip: None,
                    key,
                }];
            }
        };
        detail.unwrap_or_else(|| self.glance(None))
    }

    // ── The fleet ──

    fn glance(&self, lead: Option<String>) -> Vec<Block> {
        let sessions = self.sessions();
        let plans = self.usage.plans(sessions.iter().copied(), self.now);
        let paid = self.usage.paid(sessions);
        let mode = chip(self.mode.name(), Tone::Plain);
        let mut blocks = vec![head(Sign::Fleet, "Fleet", mode)];
        blocks.extend(lead.map(Block::text));
        blocks.push(Block::Stats(vec![
            Stat::new(
                "Agents",
                self.agents.len().to_string(),
                counted(self.project_count(), "project"),
            ),
            self.use_stat(&plans, paid),
            self.token_stat(),
        ]));
        blocks.push(Block::States(
            STATES.map(|state| (state, self.count(state))),
        ));
        if !plans.is_empty() {
            let plans = plans.iter().map(|plan| self.plan_part(plan)).collect();
            blocks.push(Block::Part(Part {
                kind: PartKind::Sheet,
                label: None,
                blocks: plans,
            }));
        }
        let (servers, down) = (self.servers.len(), self.bad_servers());
        let servers = match servers {
            0 => "No MCP servers".to_owned(),
            _ => format!("MCP {}/{servers} up", servers - down),
        };
        let mut facts = vec![Fact {
            text: servers,
            is_bad: down > 0,
        }];
        let providers = self.keys.map_or(0, |keys| keys.len());
        if providers > 0 {
            let down = self.bad_keys();
            facts.push(Fact {
                text: format!("providers {}/{providers} reachable", providers - down),
                is_bad: down > 0,
            });
        }
        blocks.push(Block::Facts(facts));
        blocks
    }

    /// The tightest window of any plan, else what was paid.
    fn use_stat(&self, plans: &[Plan], paid: f64) -> Stat {
        let tight = plans.iter();
        let tight = tight.filter_map(|plan| Some((plan, plan.tightest()?)));
        let used = |window: &PlanWindow| window.used.unwrap_or(0.0);
        let tight = tight.reduce(|most, next| match used(next.1) > used(most.1) {
            true => next,
            false => most,
        });
        if let Some((plan, window)) = tight {
            let name = window_name(window);
            let tone = Tone::of_window(&window.status);
            let value = match window.used {
                _ if tone == Tone::Bad => "Limit".to_owned(),
                None => "OK".to_owned(),
                Some(used) => format!("{}%", percent(used)),
            };
            let note = match window.resets_at {
                Some(at) => format!("resets {}", resets(at, self.now, self.clock)),
                None if paid > 0.0 => format!("${paid:.2} on API keys"),
                None => "subscription".to_owned(),
            };
            let provider = provider_name(&plan.provider);
            return Stat {
                title: Some(format!("{provider} {} window", name.to_lowercase())),
                tone,
                ..Stat::new(name, value, note)
            };
        }
        if paid > 0.0 {
            return Stat::new("Paid per use", format!("${paid:.2}"), "on API keys");
        }
        let title = "Limits show once an agent on a subscription reports them, as it runs; money \
                     shows for agents on an API key.";
        Stat {
            title: Some(title.to_owned()),
            ..Stat::new("Usage", "—", "shows as agents run")
        }
    }

    fn token_stat(&self) -> Stat {
        let Some((metrics, _)) = self.metrics else {
            return Stat::new("Tokens", "…", "counting");
        };
        let used = metrics.fleet.tokens;
        // What it read from the cache is read too.
        let read = used.map_or(0, |t| t.input + t.cache_read + t.cache_write);
        let written = used.map_or(0, |t| t.output);
        let short = super::super::face::short;
        let note = format!("{} in · {} out", short(read), short(written));
        let over = match self.since {
            Since::Ever => "all time".to_owned(),
            since => format!("the last {}", since.name()),
        };
        Stat {
            title: Some(format!("Over {over}, as on Performance")),
            ..Stat::new("Tokens", short(read + written), note)
        }
    }

    fn plan_part(&self, plan: &Plan) -> Block {
        let provider = provider_name(&plan.provider);
        let label = match plan.account.as_str() {
            "system" => provider,
            account => format!("{provider} · {account}"),
        };
        let label = Label::new(label).note(plan.plan.as_deref().unwrap_or("subscription"));
        let windows = if plan.windows.is_empty() {
            vec![Block::dim("Limits show once the agent reports them.")]
        } else {
            plan.windows.iter().map(|w| self.window(w)).collect()
        };
        part(PartKind::Windows, label, windows)
    }

    fn window(&self, window: &PlanWindow) -> Block {
        let tone = Tone::of_window(&window.status);
        let share = window.used.map(percent);
        let extra = if window.overage {
            " · extra usage"
        } else {
            ""
        };
        let untold = "The agent reports the share only near the limit";
        Block::Bar(Bar {
            name: format!("{}{extra}", window_name(window)),
            is_named: false,
            share: match share {
                Some(share) => share.min(100),
                None if tone == Tone::Bad => 100,
                None => 0,
            },
            value: match share {
                _ if tone == Tone::Bad => "limit".to_owned(),
                None => "ok".to_owned(),
                Some(share) => format!("{share}%"),
            },
            note: window
                .resets_at
                .map_or_else(String::new, |at| resets(at, self.now, self.clock)),
            tone,
            title: share.is_none().then(|| untold.to_owned()),
        })
    }

    // ── An agent ──

    fn state_chip(agent: &Agent) -> Option<Chip> {
        chip(state_name(agent.state), Tone::of_state(agent.state))
    }

    fn agent_detail(&self, agent: &Agent) -> Vec<Block> {
        let (about, session) = (agent.about, agent.session);
        let sign = Sign::State(agent.state);
        let mut blocks = vec![head(sign, agent.title(), Self::state_chip(agent))];
        let created = self.ago(clock::parse(&session.created_at).filter(|at| *at != 0));
        let facts = [
            agent.home().to_owned(),
            session.worktree_branch.clone().unwrap_or_default(),
            agent.model(),
            self.usage.line(session, self.now),
            when(about.steps > 0, || counted(about.steps, "step")),
            when(about.failed > 0, || format!("{} failed", about.failed)),
            when(about.files > 0, || counted(about.files, "file")),
            when(!created.is_empty(), || format!("started {created} ago")),
        ];
        let facts = facts.into_iter().enumerate();
        let facts = facts.filter(|(_, text)| !text.is_empty());
        blocks.extend(Block::facts(facts.map(|(nth, text)| Fact {
            text,
            is_bad: nth == 5,
        })));
        if let Some(live) = agent.live {
            let (tone, look) = match live.tone {
                LiveTone::Info => (Tone::Plain, Text::Plain),
                LiveTone::Warning => (Tone::Warning, Text::Warning),
                LiveTone::Error => (Tone::Bad, Text::Bad),
            };
            let mut label = Label::new("Right now");
            label.tone = tone;
            let text = live.text.clone();
            let text = vec![Block::Text { text, look }];
            blocks.push(part(PartKind::Plain, label, text));
        }
        let figures = self.metrics.and_then(|(metrics, read_at)| {
            let gone = (self.now - read_at).max(0) as f64;
            Some((metrics.sessions.get(&session.id)?, gone))
        });
        let turn = figures.and_then(|(its, gone)| Running::of(its, gone));
        if let Some(turn) = turn.filter(|_| agent.state == NodeState::Working) {
            blocks.push(turn.detail(&turn_model(&turn, agent)));
        }
        blocks.push(now_part(about.now(agent.state)));
        let context = agent.context.and_then(context_bar);
        blocks.extend(context.map(Block::Bar));
        if let Some(plan) = &about.plan {
            let label = Label::new("Plan").note(format!("{}/{}", plan.done, plan.total));
            let mut done = vec![Block::Progress(plan.done as f64 / plan.total.max(1) as f64)];
            done.extend(plan.now.clone().map(Block::dim));
            blocks.push(part(PartKind::Plain, label, done));
        }
        if let Some(task) = &about.task {
            let task = vec![Block::dim(task.clone())];
            blocks.push(part(PartKind::Plain, Label::new("Asked to"), task));
        }
        let run = self.usage.run(&session.id);
        blocks.extend(run.and_then(last_turn));
        blocks.extend(figures.and_then(|(its, _)| perf::session(its)));
        blocks.extend(run.and_then(|run| run.setup.as_ref()).map(runs_with));
        let controls = Block::Controls(Box::new(Controls::of(session, self)));
        let label = Label::new("Its settings");
        blocks.push(part(PartKind::Plain, label, vec![controls]));
        blocks
    }

    fn turn_detail(&self, agent: &Agent) -> Vec<Block> {
        let sign = Sign::State(agent.state);
        let mut blocks = vec![head(sign, agent.title(), Self::state_chip(agent))];
        let Some((metrics, read_at)) = self.metrics else {
            return blocks;
        };
        let Some(its) = metrics.sessions.get(&agent.session.id) else {
            return blocks;
        };
        let turn = Running::of(its, (self.now - read_at).max(0) as f64);
        blocks.extend(turn.map(|turn| turn.detail(&turn_model(&turn, agent))));
        blocks.extend(perf::session(its));
        blocks
    }

    // ── What is made of agents ──

    fn minis<'b>(&self, agents: impl Iterator<Item = &'b Agent<'b>>) -> Block {
        let minis = agents.map(|agent| Mini {
            id: agent.session.id.clone(),
            state: agent.state,
            title: agent.title().to_owned(),
            sub: agent.about.line(agent.state),
            time: self.ago(agent.at),
        });
        Block::Agents(minis.collect())
    }

    fn project_detail(&self, project: &Project) -> Vec<Block> {
        let mut blocks = vec![head(Sign::Project, project.name, None)];
        if !project.path.is_empty() {
            blocks.push(Block::Facts(vec![Fact::new(project.path)]));
        }
        blocks.extend(self.pull.map(pull_part));
        let label = Label::new("Its agents").note(project.agents.len().to_string());
        let agents = self.minis(project.agents.iter());
        blocks.push(part(PartKind::Plain, label, vec![agents]));
        let mut branches: Vec<&str> = Vec::new();
        for agent in &project.agents {
            let branch = agent.session.worktree_branch.as_deref().unwrap_or_default();
            if !branch.is_empty() && !branches.contains(&branch) {
                branches.push(branch);
            }
        }
        if !branches.is_empty() {
            let label = Label::new("Branches").note(branches.len().to_string());
            let branches = branches.into_iter().map(Fact::new).collect();
            blocks.push(part(PartKind::Plain, label, vec![Block::Facts(branches)]));
        }
        blocks
    }

    /// How the fleet, an agent or a model performs.
    fn figures(&self, of: &Subject) -> Option<Vec<Block>> {
        let (metrics, _) = self.metrics?;
        let find = |groups: &'a [fleetify_client::protocol::TurnGroup], key: &str| {
            groups.iter().find(|group| group.key == key)
        };
        let (sign, title, sessions, summary) = match of {
            Subject::Tool(key) => {
                let its = find(&metrics.agents, key)?;
                let sign = Sign::Tool(key.clone());
                (sign, tool_name(key), its.sessions, &its.summary)
            }
            Subject::Model(key) => {
                let its = find(&metrics.models, key)?;
                (Sign::Model, name_of_model(key), its.sessions, &its.summary)
            }
            _ => {
                let sessions = metrics.agents.iter().map(|its| its.sessions).sum();
                let title = "The whole fleet".to_owned();
                (Sign::Fleet, title, sessions, &metrics.fleet)
            }
        };
        let note = format!("over {}", counted(sessions, "session"));
        let mut blocks = vec![head(sign, title, chip(self.since.chip(), Tone::Plain))];
        blocks.extend(perf::group(summary, note));
        Some(blocks)
    }

    fn account_detail(&self, account: &Account) -> Vec<Block> {
        let auth = account.listed.and_then(|listed| listed.auth.as_ref());
        let is_out = is_signed_out(account);
        let stands = match account.listed {
            None => chip("sign-in not read yet", Tone::Plain),
            Some(_) if is_out => chip("not signed in", Tone::Bad),
            Some(_) => chip("signed in", Tone::Plain),
        };
        let mut blocks = vec![head(account_sign(account), account_name(account), stands)];

        let method = auth.and_then(|auth| auth.method.as_deref());
        let method = method.map(|method| match method {
            "claude.ai" => "claude.ai login",
            "chatgpt" => "ChatGPT login",
            "api_key" => "API key",
            method => method,
        });
        let billing = match (account.billing, &account.plan) {
            (Some(Billing::Subscription), Some(plan)) => {
                format!("subscription · {}", plan_name(plan))
            }
            (Some(Billing::Subscription), None) => "subscription".to_owned(),
            (Some(Billing::Api), _) => "paid per use".to_owned(),
            _ => String::new(),
        };
        let ids = account.sessions.iter().map(|session| session.id.as_str());
        let runs: Vec<&Run> = ids.clone().filter_map(|id| self.usage.run(id)).collect();
        let setups = runs.iter().filter_map(|run| run.setup.as_ref());
        let newest = setups.max_by_key(|setup| setup.at);
        let version = newest.and_then(|setup| setup.version.as_ref());
        let facts = [
            method.unwrap_or_default().to_owned(),
            billing,
            auth.and_then(|auth| auth.org.clone()).unwrap_or_default(),
            version.map_or_else(String::new, |version| format!("CLI {version}")),
        ];
        let facts = facts.into_iter().filter(|fact| !fact.is_empty());
        // Their line is there without any too.
        blocks.push(Block::Facts(facts.map(Fact::new).collect()));

        match account.billing {
            Some(Billing::Subscription) => {
                let windows = if account.windows.is_empty() {
                    let none = "The limits show once an agent on this account reports them, as \
                                it runs.";
                    vec![Block::dim(none)]
                } else {
                    account.windows.iter().map(|w| self.window(w)).collect()
                };
                let label = Label::new("Plan limits");
                blocks.push(part(PartKind::Limits, label, windows));
            }
            Some(Billing::Api) => {
                let paid = self.paid_on(account);
                let paid = format!("${paid:.2} across the agents on this key.");
                let label = Label::new("Paid per use");
                blocks.push(part(PartKind::Plain, label, vec![Block::text(paid)]));
            }
            _ => {}
        }
        blocks.extend(recent_tokens(&runs));

        let mut its: Vec<&Agent> = self.agents.iter().collect();
        its.retain(|agent| ids.clone().any(|id| id == agent.session.id));
        let label = Label::new("Agents on it").note(its.len().to_string());
        let its = match its.is_empty() {
            true => Block::dim("None right now"),
            false => self.minis(its.into_iter()),
        };
        blocks.push(part(PartKind::Plain, label, vec![its]));
        blocks
    }

    // ── What it is set to and runs on ──

    fn setting_detail(&self, setting: Setting) -> Vec<Block> {
        let explained = |title: &str, text: &str, choices: Vec<Choice>| {
            let mut blocks = vec![head(Sign::Settings, title, None), Block::text(text)];
            if !choices.is_empty() {
                blocks.push(Block::Choices(choices));
            }
            blocks
        };
        match setting {
            Setting::Mode => {
                let modes = FleetMode::ALL.into_iter().map(|mode| Choice {
                    label: mode.name(),
                    hint: Some(mode.about()),
                    is_on: mode == self.mode,
                });
                explained(
                    "Fleet mode",
                    "How much Fleet does on its own when you send: nothing, rewriting your \
                     message, a decision card after each reply, or carrying on by itself within \
                     its cap.",
                    modes.collect(),
                )
            }
            Setting::Camera => {
                let is_still = self.camera == CameraMode::Still;
                let choice = |label, is_on| Choice {
                    label,
                    hint: None,
                    is_on,
                };
                explained(
                    "Camera",
                    "Following, the map moves to a question or a permission request as it comes \
                     in, never while you read. Still, it never moves on its own.",
                    vec![choice("Following", !is_still), choice("Still", is_still)],
                )
            }
            Setting::Rules => {
                let label = Label::new("Fleet rules").note("~/.fleetify/FLEET.md");
                let file = match self.rules {
                    Rules::Unreadable => {
                        let failed = "Couldn't read FLEET.md. It is left as it is.";
                        Block::dim(failed)
                    }
                    Rules::Reading | Rules::Read { .. } => Block::Rules,
                };
                vec![part(PartKind::Plain, label, vec![file])]
            }
            Setting::Effort => explained(
                "Effort for new sessions",
                "How hard a new agent thinks before it acts. Each session can still change its \
                 own.",
                EFFORTS
                    .into_iter()
                    .map(|level| Choice {
                        label: effort_label(level),
                        hint: None,
                        is_on: level == self.effort(),
                    })
                    .collect(),
            ),
            Setting::Model => explained(
                "Model for new sessions",
                &format!(
                    "{}. Pick the provider and model in Settings → Providers; until then a new \
                     session takes the last one used.",
                    self.model()
                ),
                Vec::new(),
            ),
        }
    }

    fn server_detail(&self, server: &McpServer) -> Vec<Block> {
        let probe = &server.status;
        let (says, tone) = match probe.status {
            McpStatus::Connected => ("connected", Tone::Active),
            McpStatus::AuthNeeded => ("auth needed", Tone::Bad),
            McpStatus::Failed => ("failed", Tone::Bad),
            McpStatus::Checking => ("checking", Tone::Plain),
            McpStatus::Unknown => ("unknown", Tone::Plain),
        };
        let says_some = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
        let mut blocks = vec![head(Sign::Server, server.name.clone(), chip(says, tone))];
        blocks.extend(says_some(&probe.error).map(|text| Block::Code {
            text,
            is_bad: false,
        }));
        blocks.extend(says_some(&probe.auth_hint).map(Block::text));
        if !probe.tools.is_empty() {
            let tools = probe.tools.iter().take(12).map(|tool| tool.name.as_str());
            blocks.push(Block::dim(tools.collect::<Vec<_>>().join(" · ")));
        }
        let probed = probe.probed_at.as_deref().and_then(clock::parse);
        if probed.is_some() {
            let checked = format!("checked {} ago", self.ago(probed));
            blocks.push(Block::Facts(vec![Fact::new(checked)]));
        }
        sheet(blocks)
    }
}

/// Details that stand a little closer.
fn sheet(blocks: Vec<Block>) -> Vec<Block> {
    vec![Block::Part(Part {
        kind: PartKind::Sheet,
        label: None,
        blocks,
    })]
}

fn key_detail(provider: &str, check: &KeyCheck) -> Vec<Block> {
    let (stands, says) = match check {
        KeyCheck::Ok {
            latency_ms,
            model_count,
        } => {
            let took = Fact::new(format!("{latency_ms} ms"));
            let models = model_count.map(|count| Fact::new(format!("{count} models")));
            let facts = [Some(took), models].into_iter().flatten().collect();
            (chip("ok", Tone::Active), Block::Facts(facts))
        }
        KeyCheck::NoKey => {
            let none = "This provider has no key yet. Add one in Settings → Providers.";
            (chip("no key", Tone::Plain), Block::text(none))
        }
        KeyCheck::Failed { .. } => {
            let why = Block::Code {
                text: why_not(check),
                is_bad: false,
            };
            (chip("failed", Tone::Bad), why)
        }
    };
    sheet(vec![head(Sign::Key, provider, stands), says])
}

fn turn_model(turn: &Running, agent: &Agent) -> String {
    match &turn.live.model {
        Some(model) => model_name(model),
        None => agent.model(),
    }
}

fn now_part(now: Now) -> Block {
    let code = |text, is_bad| Block::Code { text, is_bad };
    let (label, tone, says) = match now {
        Now::Wants(command) => ("Wants to run", Tone::Warning, code(command, false)),
        Now::Asks(question) => ("Asks", Tone::Warning, Block::text(question)),
        Now::Does(step) => ("Now", Tone::Plain, Block::text(step)),
        Now::Broke(why) => ("What went wrong", Tone::Bad, code(why, true)),
        Now::Said(gist) => ("Last said", Tone::Plain, Block::text(gist)),
        Now::Nothing => ("Now", Tone::Plain, Block::text("Nothing yet")),
    };
    let mut label = Label::new(label);
    label.tone = tone;
    part(PartKind::Plain, label, vec![says])
}

/// How full a chat's context is. `None` until its agent said how much it can
/// hold.
pub fn context_bar(context: Context) -> Option<Bar> {
    if context.most == 0 {
        return None;
    }
    let share = context.percent().min(100) as u32;
    let (tone, warns) = match share {
        92.. => (Tone::Bad, ". Nearly full: the agent is about to compact."),
        80.. => (
            Tone::Warning,
            ". Getting full: the agent will compact soon.",
        ),
        _ => (Tone::Plain, ""),
    };
    let (used, most) = (tokens(context.used), tokens(context.most));
    Some(Bar {
        name: "Context".to_owned(),
        is_named: true,
        share,
        value: format!("{share}%"),
        note: format!("{used} / {most}"),
        tone,
        title: Some(format!(
            "Context window: {used} of {most} tokens ({share}%){warns}"
        )),
    })
}

/// How the last turn went, with the usual time of the last ones.
fn last_turn(run: &Run) -> Option<Block> {
    let turn = run.turns.last()?;
    let count = run.turns.len();
    let whole: f64 = run.turns.iter().filter_map(|turn| turn.duration_ms).sum();
    let facts = [
        turn.duration_ms.map(|ms| format!("took {}", took(ms))),
        turn.api_ms.map(|ms| format!("API {}", took(ms))),
        turn.ttft_ms.map(|ms| format!("first token {}", took(ms))),
        turn.turns.map(|n| counted(n as usize, "model call")),
        (count > 1).then(|| format!("avg {} over {count}", took(whole / count as f64))),
    ];
    let mut blocks: Vec<_> = Block::facts(facts.into_iter().flatten().map(Fact::new))
        .into_iter()
        .collect();
    blocks.extend(turn.models.iter().map(|used| {
        let read = used.input + used.cache_read + used.cache_write;
        let searches = used.web_searches as usize;
        let mut figures = vec![read_line(read, used.cache_read)];
        figures.push(format!("{} out", tokens(used.output)));
        if searches > 0 {
            let es = if searches == 1 { "" } else { "es" };
            figures.push(format!("{searches} web search{es}"));
        }
        Block::Model {
            name: name_or_id(&used.model),
            figures,
        }
    }));
    let mut denied: Vec<&str> = Vec::new();
    for tool in &turn.denied {
        if !denied.contains(&tool.as_str()) {
            denied.push(tool);
        }
    }
    if !denied.is_empty() {
        let denied = format!("denied: {}", denied.join(", "));
        blocks.push(Block::Facts(vec![Fact::bad(denied)]));
    }
    let label = Label::new("Last turn");
    let label = match turn.stop_reason.as_deref() {
        _ if turn.is_error => label.bad_note("ended with an error"),
        None | Some("" | "end_turn") => label,
        Some(why) => label.note(why.replace('_', " ")),
    };
    Some(part(PartKind::Spaced, label, blocks))
}

fn read_line(read: u64, cached: u64) -> String {
    let cached = when(cached > 0, || format!(" ({} cached)", tokens(cached)));
    format!("{} in{cached}", tokens(read))
}

fn name_or_id(model: &str) -> String {
    match model_name(model) {
        name if name.is_empty() => model.to_owned(),
        name => name,
    }
}

/// What the last turns used of each model, the most first.
fn recent_tokens(runs: &[&Run]) -> Option<Block> {
    #[derive(Default)]
    struct Used {
        read: u64,
        written: u64,
        cached: u64,
        searches: u64,
        nth: usize,
    }
    let turns = runs.iter().flat_map(|run| &run.turns);
    let count = turns.clone().count();
    let mut by_model: HashMap<&str, Used> = HashMap::new();
    for used in turns.flat_map(|turn| &turn.models) {
        let nth = by_model.len();
        let sum = by_model.entry(&used.model).or_insert(Used {
            nth,
            ..Used::default()
        });
        sum.read += used.input + used.cache_read + used.cache_write;
        sum.written += used.output;
        sum.cached += used.cache_read;
        sum.searches += used.web_searches;
    }
    if by_model.is_empty() {
        return None;
    }
    let mut by_model: Vec<_> = by_model.into_iter().collect();
    by_model.sort_by_key(|(_, used)| (std::cmp::Reverse(used.read), used.nth));
    let models = by_model.into_iter().map(|(model, used)| {
        let mut figures = vec![
            read_line(used.read, used.cached),
            format!("{} out", tokens(used.written)),
        ];
        if used.searches > 0 {
            figures.push(format!("{} web searches", used.searches));
        }
        Block::Model {
            name: name_or_id(model),
            figures,
        }
    });
    let label = Label::new("Tokens in recent turns").note(count.to_string());
    Some(part(PartKind::Spaced, label, models.collect()))
}

/// What a session's agent runs with.
fn runs_with(setup: &Setup) -> Block {
    let servers: Vec<_> = setup
        .servers
        .iter()
        .map(|server| Server {
            name: server.name.clone(),
            status: server.status.clone(),
            is_up: match server.status.as_str() {
                "connected" => Some(true),
                "pending" => None,
                _ => Some(false),
            },
        })
        .collect();
    let some = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
    let facts = [
        some(&setup.version).map(|version| format!("CLI {version}")),
        some(&setup.permission_mode).map(|mode| format!("permissions: {mode}")),
        (setup.tools > 0).then(|| format!("{} tools", setup.tools)),
        (setup.skills > 0).then(|| counted(setup.skills, "skill")),
        (setup.plugins > 0).then(|| counted(setup.plugins, "plugin")),
        (setup.agents > 0).then(|| counted(setup.agents, "sub-agent")),
    ];
    let facts = Block::facts(facts.into_iter().flatten().map(Fact::new));
    let mut blocks: Vec<_> = facts.into_iter().collect();
    let down = servers.iter().filter(|s| s.is_up == Some(false)).count();
    if !servers.is_empty() {
        blocks.push(Block::Servers(servers));
    }
    let mut label = Label::new("Runs with");
    if down > 0 {
        label = label.bad_note(format!("{} down", counted(down, "MCP server")));
    }
    part(PartKind::Spaced, label, blocks)
}

fn pull_part(pull: &Pull) -> Block {
    let checks = pull.checks;
    let draft = if pull.is_draft { "Draft · " } else { "" };
    let mut facts = Vec::new();
    if checks.total > 0 {
        facts.push(Fact {
            text: joined([
                format!("checks {}/{}", checks.passing, checks.total),
                when(checks.failing > 0, || format!("{} failing", checks.failing)),
                when(checks.pending > 0, || format!("{} running", checks.pending)),
            ]),
            is_bad: checks.failing > 0,
        });
    }
    if pull.has_conflicts {
        facts.push(Fact::bad("conflicts"));
    }
    if pull.comments > 0 {
        facts.push(Fact::new(format!("{} comments", pull.comments)));
    }
    let says = format!(
        "{draft}{} · {} → {}",
        pull.state.to_lowercase(),
        pull.head,
        pull.base
    );
    let mut blocks = vec![Block::text(says)];
    blocks.extend(Block::facts(facts));
    let label = Label::new("Pull request").note(format!("#{}", pull.number));
    part(PartKind::Plain, label, blocks)
}
