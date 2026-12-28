//! The library: what the user wrote for the agents, and what the installed
//! plugins bring. Swift holds one while its page is open, and has it
//! [`look`](Library::look) after each [`next`](Library::next).

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::{
    HandlerFile, HookMode, LibraryItem, LibraryKind as Kind, LibraryScope as Scope, RuleFormat,
};
use fleetify_desktop::system;
use fleetify_host::library::{Known, LibraryStore, Picked};
use fleetify_viewmodel::library::{
    agent_title, agents_for, command_for, cut_about, is_found, kind_name, name_of_file, origin,
    rule_place, seconds_of, slug_of, HookForm, ItemForm, Names, RuleForm, Section, GATEWAY_EVENTS,
    LONGEST_ABOUT,
};
use fleetify_viewmodel::plugins::{names_no_file, title};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};

use crate::core::Core;

/// A page of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum LibrarySection {
    Prompts,
    Skills,
    Subagents,
    Hooks,
    Rules,
    Workflows,
    Templates,
    Mcp,
}

impl From<Section> for LibrarySection {
    fn from(section: Section) -> Self {
        match section {
            Section::Prompts => Self::Prompts,
            Section::Skills => Self::Skills,
            Section::Subagents => Self::Subagents,
            Section::Hooks => Self::Hooks,
            Section::Rules => Self::Rules,
            Section::Workflows => Self::Workflows,
            Section::Templates => Self::Templates,
            Section::Mcp => Self::Mcp,
        }
    }
}

impl From<LibrarySection> for Section {
    fn from(section: LibrarySection) -> Self {
        match section {
            LibrarySection::Prompts => Self::Prompts,
            LibrarySection::Skills => Self::Skills,
            LibrarySection::Subagents => Self::Subagents,
            LibrarySection::Hooks => Self::Hooks,
            LibrarySection::Rules => Self::Rules,
            LibrarySection::Workflows => Self::Workflows,
            LibrarySection::Templates => Self::Templates,
            LibrarySection::Mcp => Self::Mcp,
        }
    }
}

/// What an item of the library is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum LibraryKind {
    Prompt,
    Skill,
    Hook,
    Template,
    Subagent,
    Rule,
}

impl From<Kind> for LibraryKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Prompt => Self::Prompt,
            Kind::Skill => Self::Skill,
            Kind::Hook => Self::Hook,
            Kind::Template => Self::Template,
            Kind::Subagent => Self::Subagent,
            Kind::Rule => Self::Rule,
        }
    }
}

impl From<LibraryKind> for Kind {
    fn from(kind: LibraryKind) -> Self {
        match kind {
            LibraryKind::Prompt => Self::Prompt,
            LibraryKind::Skill => Self::Skill,
            LibraryKind::Hook => Self::Hook,
            LibraryKind::Template => Self::Template,
            LibraryKind::Subagent => Self::Subagent,
            LibraryKind::Rule => Self::Rule,
        }
    }
}

/// What is known of the library at one moment.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryLook {
    /// In the order they are listed.
    pub parts: Vec<LibraryPart>,
    /// The items have been read, and the plugins.
    pub is_listed: bool,
    pub has_plugins: bool,
    /// Why the one or the other couldn't be read the last time.
    pub error: Option<String>,
    pub plugins_error: Option<String>,
}

/// A section, and how much it has.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryPart {
    pub section: LibrarySection,
    pub name: String,
    pub about: String,
    pub count: u32,
    /// What the user can write there, and what that is called in a sentence.
    pub kind: Option<LibraryKind>,
    pub kind_name: Option<String>,
}

/// An item in its list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryRow {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub about: Option<String>,
    /// Who it is from.
    pub origin: String,
    /// The agents that it is written for.
    pub agents: Vec<LibraryAgent>,
    /// Where a rule goes.
    pub rule: Option<LibraryRulePlace>,
    /// The file that says most about it.
    pub path: Option<String>,
    /// The user can change it.
    pub is_editable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryAgent {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryRulePlace {
    pub format: String,
    pub place: String,
    pub globs: Option<String>,
}

/// A plugin that brings something to a section.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryPlugin {
    pub id: String,
    pub title: String,
    pub version: String,
    pub about: Option<String>,
    pub count: u32,
    /// Its picture, as a `data:` address, if it says one.
    pub icon: Option<String>,
}

fn agent(id: &str) -> LibraryAgent {
    LibraryAgent {
        id: id.to_owned(),
        title: agent_title(id).to_owned(),
    }
}

fn some(text: Option<&String>) -> Option<String> {
    text.filter(|text| !text.is_empty()).cloned()
}

impl From<&LibraryItem> for LibraryRow {
    fn from(item: &LibraryItem) -> Self {
        let rule = item.rule_spec.as_ref().map(|rule| {
            let (format, place) = rule_place(rule);
            LibraryRulePlace {
                format: format.to_owned(),
                place,
                globs: some(rule.globs.as_ref()),
            }
        });
        Self {
            id: item.id.clone(),
            name: item.name.clone(),
            slug: item.slug.clone(),
            about: some(item.description.as_ref()),
            origin: origin(item).to_owned(),
            agents: item.providers.iter().map(|id| agent(id)).collect(),
            rule,
            path: item.primary_path.clone(),
            is_editable: item.editable,
        }
    }
}

/// Whether an SVG that a plugin shows refers to nothing outside of itself. One
/// that does must not be drawn: it would open files.
#[uniffi::export]
pub fn svg_names_no_file(svg: &str) -> bool {
    names_no_file(svg)
}

/// See the module's words.
#[derive(uniffi::Object)]
pub struct Library {
    store: LibraryStore,
    runtime: Handle,
    /// Held by whoever waits for the next change.
    changes: tokio::sync::Mutex<watch::Receiver<Known>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    /// Opens the library, and reads it again.
    pub fn library(&self) -> Library {
        self.library.read();
        Library {
            changes: tokio::sync::Mutex::new(self.library.watch()),
            store: self.library.clone(),
            runtime: self.link.handle().clone(),
            closed: Notify::new(),
        }
    }
}

#[uniffi::export]
impl Library {
    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.closed.notify_one();
    }

    pub fn look(&self) -> LibraryLook {
        let now = self.store.watch();
        let now = now.borrow();
        let parts = Section::ALL.map(|section| LibraryPart {
            section: section.into(),
            name: section.name().to_owned(),
            about: section.about().to_owned(),
            count: u32::try_from(now.library.count(section)).unwrap_or(u32::MAX),
            kind: section.kind().map(Into::into),
            kind_name: section.kind().map(|kind| kind_name(kind).to_owned()),
        });
        LibraryLook {
            parts: parts.into(),
            is_listed: now.library.is_listed(),
            has_plugins: now.library.has_plugins(),
            error: now.error.clone(),
            plugins_error: now.plugins_error.clone(),
        }
    }

    /// The items of a kind that `query` looks for.
    pub fn items(&self, kind: LibraryKind, query: &str) -> Vec<LibraryRow> {
        let now = self.store.watch();
        let now = now.borrow();
        let all = now.library.of_kind(kind.into()).into_iter();
        let found = all.filter(|item| is_found(item, query));
        found.map(Into::into).collect()
    }

    /// The plugins that bring something to a section, the one that brings the
    /// most first.
    pub fn plugins(&self, section: LibrarySection) -> Vec<LibraryPlugin> {
        let now = self.store.watch();
        let now = now.borrow();
        let all = now.library.contributors(section.into()).into_iter();
        all.map(|(plugin, count)| LibraryPlugin {
            id: plugin.id.clone(),
            title: title(&plugin.manifest).to_owned(),
            version: plugin.manifest.version.clone(),
            about: some(plugin.manifest.description.as_ref()),
            count: u32::try_from(count).unwrap_or(u32::MAX),
            icon: some(plugin.manifest.icon.as_ref()),
        })
        .collect()
    }

    /// The form for something new of this kind.
    pub fn write(&self, kind: LibraryKind) -> LibraryWriting {
        self.writing(
            None,
            match kind {
                LibraryKind::Rule => First::Rule(RuleForm::default()),
                LibraryKind::Hook => First::Hook(HookForm::default()),
                kind => First::Item(ItemForm::new(kind.into())),
            },
        )
    }

    /// The form to change the item `id`. None if it is gone.
    pub fn edit(&self, id: &str) -> Option<Arc<LibraryWriting>> {
        let now = self.store.watch();
        let item = now.borrow().library.item(id).cloned()?;
        let first = match item.kind {
            Kind::Rule => First::Rule(RuleForm::of(&item)),
            Kind::Hook => First::Hook(HookForm::of(&item)),
            _ => First::Item(ItemForm::of(&item)),
        };
        Some(Arc::new(self.writing(Some(item.id), first)))
    }

    /// Deletes the item `id`, and what was written for the agents from it.
    /// Returns why not.
    pub async fn delete(&self, id: String) -> Option<String> {
        said(self.store.remove(id).await)
    }

    /// Shows a file where it lies. Returns why not.
    pub async fn show_file(&self, path: String) -> Option<String> {
        self.hand_over(system::show_item_in_folder(path)).await
    }

    /// Opens a file in what the user has for it. Returns why not.
    pub async fn open_file(&self, path: String) -> Option<String> {
        self.hand_over(system::open_path(path)).await
    }
}

/// What came of something that was carried out elsewhere: why it didn't work.
fn said(done: Result<Result<(), String>, tokio::task::JoinError>) -> Option<String> {
    done.unwrap_or_else(|error| Err(error.to_string())).err()
}

impl Library {
    fn writing(&self, id: Option<String>, first: First) -> LibraryWriting {
        LibraryWriting {
            store: self.store.clone(),
            runtime: self.runtime.clone(),
            id,
            first,
            handler: Mutex::default(),
        }
    }

    /// Has another program take a file. Returns why none does.
    async fn hand_over(
        &self,
        call: impl Future<Output = Value> + Send + 'static,
    ) -> Option<String> {
        match self.runtime.spawn(call).await {
            Ok(answer) if answer["ok"] == true => None,
            Ok(answer) => Some(answer["error"].as_str().unwrap_or_default().to_owned()),
            Err(error) => Some(error.to_string()),
        }
    }
}

// ── The forms ──

/// Which files a rule goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LibraryFormat {
    /// `CLAUDE.md`, `GEMINI.md` or `AGENTS.md`.
    General,
    /// GitHub Copilot's own.
    Copilot,
}

/// Where a rule or a hook is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LibraryScope {
    Global,
    Folder,
}

impl From<Scope> for LibraryScope {
    fn from(scope: Scope) -> Self {
        match scope {
            Scope::Global => Self::Global,
            Scope::Folder => Self::Folder,
        }
    }
}

impl From<LibraryScope> for Scope {
    fn from(scope: LibraryScope) -> Self {
        match scope {
            LibraryScope::Global => Self::Global,
            LibraryScope::Folder => Self::Folder,
        }
    }
}

/// How a hook is run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LibraryHookMode {
    /// The agent runs a command.
    Command,
    /// It is a file that `OpenCode` loads.
    Plugin,
    /// It is a file that Hermes's gateway calls.
    Gateway,
}

/// A form as it is filled in. Each kind has some of it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryForm {
    pub name: String,
    pub slug: String,
    pub about: String,
    /// In the order they were picked. A hook has one at the most.
    pub agents: Vec<String>,
    /// What it says. Left empty, a saved one keeps what it has.
    pub body: String,
    // ── A rule and a hook ──
    pub scope: LibraryScope,
    pub folder: String,
    // ── A rule ──
    pub format: LibraryFormat,
    pub globs: String,
    // ── A hook ──
    /// When its command runs. It stays while an agent is picked that doesn't
    /// have it.
    pub trigger: String,
    pub matcher: String,
    pub command: String,
    /// In seconds.
    pub timeout: String,
    pub events: Vec<String>,
}

/// What there is to say of a form as it is filled in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryFormLook {
    /// All that is needed is there.
    pub is_ready: bool,
    /// Something was filled in since it opened.
    pub is_changed: bool,
    /// The slug is one that the backend refuses.
    pub has_wrong_slug: bool,
    /// The files that a rule is for have no folder that they would be in.
    pub has_loose_globs: bool,
    pub mode: LibraryHookMode,
    /// What a hook of its agent can run at.
    pub triggers: Vec<LibraryTrigger>,
    /// What it runs at calls tools, of which it can name some.
    pub takes_tools: bool,
    /// The file that a hook is sent with.
    pub file: Option<String>,
    /// A file has to be picked before it can be saved.
    pub lacks_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryTrigger {
    pub id: String,
    pub name: String,
}

/// What came of reading a file that the user picked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LibraryPicked {
    /// What it says, and a name after it.
    Text {
        text: String,
        name: String,
    },
    Failed {
        why: String,
    },
}

/// The same of a hook's file, which is kept to be sent with it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LibraryHandler {
    /// How a file of its kind is usually run.
    Kept {
        command: String,
    },
    Failed {
        why: String,
    },
}

/// What the forms say that never changes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryLimits {
    /// The longest description that an agent decides by.
    pub about: u32,
    /// What Hermes's gateway can call a hook at.
    pub events: Vec<String>,
}

#[uniffi::export]
pub fn library_limits() -> LibraryLimits {
    LibraryLimits {
        about: u32::try_from(LONGEST_ABOUT).unwrap_or(u32::MAX),
        events: GATEWAY_EVENTS.map(str::to_owned).into(),
    }
}

/// The slug that is made of a name.
#[uniffi::export]
pub fn library_slug(name: &str) -> String {
    slug_of(name)
}

/// What a description that an agent decides by keeps of what is typed.
#[uniffi::export]
pub fn library_about(typed: &str) -> String {
    cut_about(typed).to_owned()
}

/// What the field for a number of seconds keeps of what is typed.
#[uniffi::export]
pub fn library_seconds(typed: &str) -> String {
    seconds_of(typed)
}

/// Something that is written for the library, or changed.
#[derive(uniffi::Object)]
pub struct LibraryWriting {
    store: LibraryStore,
    runtime: Handle,
    /// The item that is changed.
    id: Option<String>,
    first: First,
    /// The file that a hook is sent with.
    handler: Mutex<Option<HandlerFile>>,
}

/// The form as it opened.
#[derive(Debug, Clone, PartialEq, Eq)]
enum First {
    Item(ItemForm),
    Rule(RuleForm),
    Hook(HookForm),
}

#[uniffi::export]
impl LibraryWriting {
    pub fn kind(&self) -> LibraryKind {
        match &self.first {
            First::Item(form) => form.kind.into(),
            First::Rule(_) => LibraryKind::Rule,
            First::Hook(_) => LibraryKind::Hook,
        }
    }

    /// It is of an item that is saved, whose slug stays.
    pub fn is_saved(&self) -> bool {
        self.id.is_some()
    }

    /// An agent decides by its description when to use it.
    pub fn needs_about(&self) -> bool {
        matches!(&self.first, First::Item(form) if form.needs_about())
    }

    /// The file that a saved hook has.
    pub fn saved_file(&self) -> Option<String> {
        match &self.first {
            First::Hook(form) => form.saved_file.clone(),
            _ => None,
        }
    }

    /// The agents that it can be for. None where every agent has it.
    pub fn offered(&self) -> Vec<LibraryAgent> {
        let all = agents_for(self.kind().into()).iter();
        all.map(|id| agent(id)).collect()
    }

    pub fn form(&self) -> LibraryForm {
        let form = |names: &Names, about: &str| LibraryForm {
            name: names.name.clone(),
            slug: names.slug.clone(),
            about: about.to_owned(),
            agents: Vec::new(),
            body: String::new(),
            scope: LibraryScope::Global,
            folder: String::new(),
            format: LibraryFormat::General,
            globs: String::new(),
            trigger: String::new(),
            matcher: String::new(),
            command: String::new(),
            timeout: String::new(),
            events: Vec::new(),
        };
        match &self.first {
            First::Item(first) => LibraryForm {
                agents: first.agents.clone(),
                ..form(&first.names, &first.about)
            },
            First::Rule(first) => LibraryForm {
                agents: first.agents.clone(),
                scope: first.scope.into(),
                folder: first.folder.clone(),
                format: match first.format {
                    RuleFormat::General => LibraryFormat::General,
                    RuleFormat::Copilot => LibraryFormat::Copilot,
                },
                globs: first.globs.clone(),
                ..form(&first.names, &first.about)
            },
            First::Hook(first) => LibraryForm {
                agents: first.agent.iter().cloned().collect(),
                scope: first.scope.into(),
                folder: first.folder.clone(),
                trigger: first.trigger.clone(),
                matcher: first.matcher.clone(),
                command: first.command.clone(),
                timeout: first.timeout.clone(),
                events: first.events.clone(),
                ..form(&first.names, &first.about)
            },
        }
    }

    pub fn look(&self, form: LibraryForm) -> LibraryFormLook {
        let filled = self.filled(form);
        let is_changed = filled != self.first;
        let mut look = LibraryFormLook {
            is_ready: false,
            is_changed,
            has_wrong_slug: false,
            has_loose_globs: false,
            mode: LibraryHookMode::Command,
            triggers: Vec::new(),
            takes_tools: false,
            file: None,
            lacks_file: false,
        };
        match filled {
            First::Item(form) => {
                look.is_ready = form.is_ready();
                look.has_wrong_slug = form.names.has_wrong_slug();
            }
            First::Rule(form) => {
                look.is_ready = form.is_ready();
                look.has_wrong_slug = form.names.has_wrong_slug();
                look.has_loose_globs = form.has_loose_globs();
            }
            First::Hook(form) => {
                look.is_ready = form.is_ready();
                look.has_wrong_slug = form.names.has_wrong_slug();
                look.mode = match form.mode() {
                    HookMode::Command => LibraryHookMode::Command,
                    HookMode::Plugin => LibraryHookMode::Plugin,
                    HookMode::Gateway => LibraryHookMode::Gateway,
                };
                let triggers = form.triggers().map(|(trigger, name)| LibraryTrigger {
                    id: trigger.id.to_owned(),
                    name: name.to_owned(),
                });
                look.triggers = triggers.collect();
                look.takes_tools = form.picked().is_some_and(|trigger| trigger.is_for_tools);
                look.lacks_file = form.lacks_file();
                look.file = form.handler.map(|file| file.name);
            }
        }
        look
    }

    /// Saves it as it is filled in. Done once the list has it. Returns why not.
    pub async fn save(&self, form: LibraryForm) -> Option<String> {
        let draft = match self.filled(form) {
            First::Item(form) => form.draft(),
            First::Rule(form) => form.draft(),
            First::Hook(form) => form.draft(),
        };
        said(self.store.save(self.id.clone(), draft).await)
    }

    /// Reads what a file says.
    pub async fn read(&self, path: String) -> LibraryPicked {
        match self.picked(path).await {
            Ok(file) => LibraryPicked::Text {
                text: file.text(),
                name: name_of_file(&file.name).to_owned(),
            },
            Err(why) => LibraryPicked::Failed { why },
        }
    }

    /// Reads the file that a hook is to be sent with.
    pub async fn take_handler(&self, path: String) -> LibraryHandler {
        match self.picked(path).await {
            Ok(file) => {
                let command = command_for(&file.name).to_owned();
                *self.handler() = Some(file.into_handler());
                LibraryHandler::Kept { command }
            }
            Err(why) => LibraryHandler::Failed { why },
        }
    }

    pub fn drop_handler(&self) {
        *self.handler() = None;
    }
}

impl LibraryWriting {
    fn handler(&self) -> MutexGuard<'_, Option<HandlerFile>> {
        self.handler.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn picked(&self, path: String) -> Result<Picked, String> {
        let read = async move { Picked::read(Path::new(&path)).await };
        let read = self.runtime.spawn(read).await;
        read.unwrap_or_else(|error| Err(error.to_string()))
    }

    /// The form that this one is, filled in like that.
    fn filled(&self, form: LibraryForm) -> First {
        let names = Names {
            name: form.name,
            slug: form.slug,
        };
        match &self.first {
            First::Item(first) => First::Item(ItemForm {
                names,
                about: form.about,
                agents: form.agents,
                body: form.body,
                ..first.clone()
            }),
            First::Rule(first) => First::Rule(RuleForm {
                is_saved: first.is_saved,
                format: match form.format {
                    LibraryFormat::General => RuleFormat::General,
                    LibraryFormat::Copilot => RuleFormat::Copilot,
                },
                scope: form.scope.into(),
                folder: form.folder,
                names,
                agents: form.agents,
                about: form.about,
                globs: form.globs,
                body: form.body,
            }),
            First::Hook(first) => First::Hook(HookForm {
                is_saved: first.is_saved,
                agent: form.agents.into_iter().next(),
                names,
                scope: form.scope.into(),
                folder: form.folder,
                trigger: form.trigger,
                matcher: form.matcher,
                command: form.command,
                timeout: form.timeout,
                events: form.events,
                handler: self.handler().clone(),
                saved_file: first.saved_file.clone(),
                about: form.about,
            }),
        }
    }
}
