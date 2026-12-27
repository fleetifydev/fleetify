//! What is filled in to write something for the library, or to change it
//! (`library/create-item-dialog.tsx`, `rule-form.tsx`, `hook-form.tsx`).

use fleetify_client::protocol::{
    HandlerFile, HookDraft, HookMode, LibraryDraft, LibraryItem, LibraryKind, LibraryScope,
    RuleDraft, RuleFormat,
};
use icu_normalizer::DecomposingNormalizer;

use super::hooks::{command_for, triggers, Trigger};
use crate::js::{head, len, trim};

/// How long the description of a skill or a subagent can be. The agents that
/// read it have that limit.
pub const LONGEST_ABOUT: usize = 1024;

/// As much of `text` as such a description can have.
pub fn cut_about(text: &str) -> &str {
    head(text, LONGEST_ABOUT)
}

/// The one agent whose rules have a form of their own.
const COPILOT: &str = "github-copilot";
const OPENCODE: &str = "opencode";
const HERMES: &str = "hermes-agent";

/// The agents that something of this kind can be written for. A prompt or a
/// template is for all of them.
pub fn agents_for(kind: LibraryKind) -> &'static [&'static str] {
    match kind {
        LibraryKind::Skill => &[
            "claude-code",
            "codex-cli",
            "kimi-code",
            OPENCODE,
            COPILOT,
            HERMES,
            "antigravity-cli",
            "grok-build",
        ],
        LibraryKind::Hook => &[
            "claude-code",
            "codex-cli",
            "kimi-code",
            "antigravity-cli",
            COPILOT,
            OPENCODE,
            HERMES,
        ],
        LibraryKind::Subagent => &[
            "claude-code",
            "codex-cli",
            OPENCODE,
            COPILOT,
            "antigravity-cli",
        ],
        LibraryKind::Rule => &[
            "claude-code",
            "codex-cli",
            "kimi-code",
            OPENCODE,
            "antigravity-cli",
            "grok-build",
        ],
        LibraryKind::Prompt | LibraryKind::Template => &[],
    }
}

/// The agents of a saved item that its kind still offers.
fn agents_of(item: &LibraryItem) -> Vec<String> {
    let offered = agents_for(item.kind);
    let agents = item.providers.iter();
    agents
        .filter(|agent| offered.contains(&agent.as_str()))
        .cloned()
        .collect()
}

/// The slug that a name gives: small letters and digits, with a hyphen for
/// whatever is between them.
pub fn slug_of(name: &str) -> String {
    let plain = DecomposingNormalizer::new_nfkd().normalize(name);
    let is_accent = |c: &char| ('\u{300}'..='\u{36f}').contains(c);
    let plain: String = plain.chars().filter(|c| !is_accent(c)).collect();
    let plain = plain.to_lowercase();
    let words = plain.split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join("-")
}

/// What a file with this name is called without its kind.
pub fn name_of_file(file: &str) -> &str {
    match file.rsplit_once('.') {
        Some((name, kind)) if !kind.is_empty() => name,
        _ => file,
    }
}

fn is_slug(slug: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    slug.starts_with(is_plain) && slug.chars().all(|c| is_plain(c) || c == '-')
}

fn some(text: &str) -> Option<String> {
    let text = trim(text);
    (!text.is_empty()).then(|| text.to_owned())
}

/// What an item is called.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub name: String,
    pub slug: String,
}

impl Names {
    fn of(item: &LibraryItem) -> Self {
        Self {
            name: item.name.clone(),
            slug: item.slug.clone(),
        }
    }

    /// Whether the slug is one that the backend refuses. None yet isn't wrong,
    /// only missing.
    pub fn has_wrong_slug(&self) -> bool {
        !self.slug.is_empty() && !is_slug(&self.slug)
    }

    fn are_ready(&self) -> bool {
        !trim(&self.name).is_empty() && is_slug(&self.slug)
    }

    fn draft(&self, kind: LibraryKind, about: &str) -> LibraryDraft {
        LibraryDraft {
            kind,
            name: trim(&self.name).to_owned(),
            slug: self.slug.clone(),
            description: some(about),
            providers: Vec::new(),
            body: String::new(),
            rule: None,
            hook: None,
        }
    }
}

/// The form of a prompt, a skill, a subagent or a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemForm {
    pub kind: LibraryKind,
    /// Whether it changes a saved one.
    pub is_saved: bool,
    pub names: Names,
    pub about: String,
    pub agents: Vec<String>,
    /// What it says. Left empty, a saved one keeps what it has.
    pub body: String,
}

impl ItemForm {
    pub fn new(kind: LibraryKind) -> Self {
        Self {
            kind,
            is_saved: false,
            names: Names::default(),
            about: String::new(),
            agents: Vec::new(),
            body: String::new(),
        }
    }

    /// To change a saved one.
    pub fn of(item: &LibraryItem) -> Self {
        Self {
            is_saved: true,
            names: Names::of(item),
            about: item.description.clone().unwrap_or_default(),
            agents: agents_of(item),
            ..Self::new(item.kind)
        }
    }

    /// Whether it needs a description, by which an agent decides when to use it.
    pub fn needs_about(&self) -> bool {
        matches!(self.kind, LibraryKind::Skill | LibraryKind::Subagent)
    }

    pub fn is_ready(&self) -> bool {
        let about = len(trim(&self.about));
        self.names.are_ready()
            && (self.is_saved || !trim(&self.body).is_empty())
            && (agents_for(self.kind).is_empty() || !self.agents.is_empty())
            && (!self.needs_about() || (1..=LONGEST_ABOUT).contains(&about))
    }

    pub fn draft(&self) -> LibraryDraft {
        LibraryDraft {
            providers: self.agents.clone(),
            body: self.body.clone(),
            ..self.names.draft(self.kind, &self.about)
        }
    }
}

/// The form of a rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleForm {
    /// Whether it changes a saved one.
    pub is_saved: bool,
    pub format: RuleFormat,
    pub scope: LibraryScope,
    pub folder: String,
    pub names: Names,
    pub agents: Vec<String>,
    pub about: String,
    pub globs: String,
    /// What it says. Left empty, a saved one keeps what it has.
    pub body: String,
}

impl RuleForm {
    /// To change a saved one.
    pub fn of(item: &LibraryItem) -> Self {
        let spec = item.rule_spec.clone().unwrap_or_default();
        let agents = match spec.format {
            RuleFormat::General => agents_of(item),
            RuleFormat::Copilot => Vec::new(),
        };
        Self {
            is_saved: true,
            format: spec.format,
            scope: spec.scope,
            folder: spec.folder.unwrap_or_default(),
            names: Names::of(item),
            agents,
            about: item.description.clone().unwrap_or_default(),
            globs: spec.globs.unwrap_or_default(),
            body: String::new(),
        }
    }

    /// Whether the files it is for have no folder that they would be in.
    pub fn has_loose_globs(&self) -> bool {
        self.scope == LibraryScope::Global && !trim(&self.globs).is_empty()
    }

    pub fn is_ready(&self) -> bool {
        self.names.are_ready()
            && (self.is_saved || !trim(&self.body).is_empty())
            && (self.scope == LibraryScope::Global || !trim(&self.folder).is_empty())
            && (self.format == RuleFormat::Copilot || !self.agents.is_empty())
    }

    pub fn draft(&self) -> LibraryDraft {
        let is_general = self.format == RuleFormat::General;
        let folder = some(&self.folder).filter(|_| self.scope == LibraryScope::Folder);
        LibraryDraft {
            providers: if is_general {
                self.agents.clone()
            } else {
                vec![COPILOT.to_owned()]
            },
            body: self.body.clone(),
            rule: Some(RuleDraft {
                rule_format: self.format,
                scope: self.scope,
                folder,
                globs: some(&self.globs).filter(|_| !is_general),
            }),
            ..self.names.draft(LibraryKind::Rule, &self.about)
        }
    }
}

/// The digits of what is `typed` for a number of seconds.
pub fn seconds_of(typed: &str) -> String {
    const MOST: usize = 9;
    let digits = typed.chars().filter(char::is_ascii_digit);
    digits.take(MOST).collect()
}

/// The form of a hook. It is for one agent, which says how the hook is run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookForm {
    /// Whether it changes a saved one.
    pub is_saved: bool,
    pub agent: Option<String>,
    pub names: Names,
    pub scope: LibraryScope,
    pub folder: String,
    /// When its command runs, by the backend's name. It stays while an agent
    /// is picked that doesn't have it.
    pub trigger: String,
    pub matcher: String,
    pub command: String,
    /// In seconds.
    pub timeout: String,
    /// When Hermes's gateway calls it.
    pub events: Vec<String>,
    /// The file it is sent with.
    pub handler: Option<HandlerFile>,
    /// The name of the file that a saved one has.
    pub saved_file: Option<String>,
    pub about: String,
}

impl HookForm {
    /// To change a saved one.
    pub fn of(item: &LibraryItem) -> Self {
        let spec = item.hook_spec.clone().unwrap_or_default();
        let timeout = spec.timeout.filter(|seconds| *seconds > 0);
        Self {
            is_saved: true,
            agent: agents_of(item).into_iter().next(),
            names: Names::of(item),
            scope: spec.scope,
            folder: spec.folder.unwrap_or_default(),
            trigger: spec.trigger.unwrap_or_default(),
            matcher: spec.matcher.unwrap_or_default(),
            command: spec.command.unwrap_or_default(),
            timeout: timeout
                .map(|seconds| seconds.to_string())
                .unwrap_or_default(),
            events: spec.events,
            handler: None,
            saved_file: spec.handler_file,
            about: item.description.clone().unwrap_or_default(),
        }
    }

    pub fn is_for_hermes(&self) -> bool {
        self.agent.as_deref() == Some(HERMES)
    }

    pub fn mode(&self) -> HookMode {
        match self.agent.as_deref() {
            Some(OPENCODE) => HookMode::Plugin,
            Some(HERMES) => HookMode::Gateway,
            _ => HookMode::Command,
        }
    }

    /// What it can run at, with the names of its agent.
    pub fn triggers(&self) -> impl Iterator<Item = (&'static Trigger, &'static str)> + '_ {
        triggers(self.agent.as_deref().unwrap_or_default())
    }

    /// What it runs at, if its agent has that.
    pub fn picked(&self) -> Option<&'static Trigger> {
        let mut all = self.triggers();
        all.find(|(trigger, _)| trigger.id == self.trigger)
            .map(|(trigger, _)| trigger)
    }

    /// The command that it runs. Without one of the user's, a file is run as
    /// its kind usually is: the backend writes no hook without a command.
    fn runs(&self) -> Option<String> {
        let usual = || Some(command_for(&self.handler.as_ref()?.name).to_owned());
        some(&self.command).or_else(usual)
    }

    /// Whether a file has to be picked before it can be saved. That of a saved
    /// one too: the backend keeps it only with what it is sent with.
    pub fn lacks_file(&self) -> bool {
        let needs = match self.mode() {
            HookMode::Command => {
                let had_one = trim(&self.command).is_empty() && self.saved_file.is_some();
                had_one || self.command.contains("${file}")
            }
            HookMode::Plugin | HookMode::Gateway => true,
        };
        needs && self.handler.is_none()
    }

    pub fn is_ready(&self) -> bool {
        let is_whole = match self.mode() {
            HookMode::Command => self.picked().is_some() && self.runs().is_some(),
            HookMode::Plugin => true,
            HookMode::Gateway => !self.events.is_empty(),
        };
        self.names.are_ready()
            && self.agent.is_some()
            && (self.scope == LibraryScope::Global || !trim(&self.folder).is_empty())
            && is_whole
            && !self.lacks_file()
    }

    pub fn draft(&self) -> LibraryDraft {
        let mode = self.mode();
        let runs = mode == HookMode::Command;
        let trigger = self.picked().filter(|_| runs);
        let matcher = trigger.filter(|trigger| trigger.is_for_tools);
        let folder = some(&self.folder).filter(|_| self.scope == LibraryScope::Folder);
        LibraryDraft {
            providers: self.agent.iter().cloned().collect(),
            hook: Some(HookDraft {
                hook_mode: mode,
                hook_trigger: trigger.map(|trigger| trigger.id.to_owned()),
                hook_events: if mode == HookMode::Gateway {
                    self.events.clone()
                } else {
                    Vec::new()
                },
                hook_matcher: matcher.and_then(|_| some(&self.matcher)),
                command: self.runs().filter(|_| runs),
                timeout: trim(&self.timeout).parse().ok(),
                scope: self.scope,
                folder,
                handler_file: self.handler.clone(),
            }),
            ..self.names.draft(LibraryKind::Hook, &self.about)
        }
    }
}
