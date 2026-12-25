//! The library (`library-page.tsx`): what the user wrote for the agents, and
//! what the installed plugins bring.

mod form;
mod hooks;

use std::cmp::Reverse;

use fleetify_client::protocol::{
    LibraryItem, LibraryKind, LibraryScope, PluginInstall, PluginManifest, RuleFormat, RuleSpec,
};
use fleetify_client::ClientError;
use serde_json::Value;

pub use self::form::{
    agents_for, cut_about, name_of_file, slug_of, HookForm, ItemForm, Names, RuleForm,
    LONGEST_ABOUT,
};
pub use self::hooks::{command_for, Trigger, GATEWAY_EVENTS};
use crate::fleet::face::agent_name;
use crate::js::trim;

/// A page of the library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Section {
    #[default]
    Prompts,
    Skills,
    Subagents,
    Hooks,
    Rules,
    Workflows,
    Templates,
    Mcp,
}

impl Section {
    /// In the order they are listed.
    pub const ALL: [Self; 8] = [
        Self::Prompts,
        Self::Skills,
        Self::Subagents,
        Self::Hooks,
        Self::Rules,
        Self::Workflows,
        Self::Templates,
        Self::Mcp,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Prompts => "Prompts",
            Self::Skills => "Skills",
            Self::Subagents => "Subagents",
            Self::Hooks => "Hooks",
            Self::Rules => "Rules",
            Self::Workflows => "Workflows",
            Self::Templates => "Templates",
            Self::Mcp => "MCP",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Prompts => "Reusable prompt schemas materialised to ~/.fleetify/prompts/.",
            Self::Skills => "Skill packs auto-attached to your agents' system prompt.",
            Self::Subagents => "Delegate agents materialised to each provider's agents/ dir.",
            Self::Hooks => "Lifecycle hook handlers wired into the agent's tool calls.",
            Self::Rules => "Always-on instructions merged into each provider's rule file.",
            Self::Workflows => "Reusable multi-step automations runnable from a session.",
            Self::Templates => "Pre-configured agent presets surfaced in NewAgentDialog.",
            Self::Mcp => "MCP servers a session can call out to during tool runs.",
        }
    }

    /// What the user can write there. Workflows come with plugins only, and MCP
    /// servers are in the settings.
    pub fn kind(self) -> Option<LibraryKind> {
        match self {
            Self::Prompts => Some(LibraryKind::Prompt),
            Self::Skills => Some(LibraryKind::Skill),
            Self::Subagents => Some(LibraryKind::Subagent),
            Self::Hooks => Some(LibraryKind::Hook),
            Self::Rules => Some(LibraryKind::Rule),
            Self::Templates => Some(LibraryKind::Template),
            Self::Workflows | Self::Mcp => None,
        }
    }

    /// How much a plugin brings to a section that has no items.
    fn brought_by(self, plugin: &PluginInstall) -> usize {
        let declares = &plugin.manifest.declares;
        match self {
            Self::Workflows => declares.workflows,
            Self::Mcp => declares.mcp_servers,
            _ => 0,
        }
    }
}

/// What an item is called in a sentence.
pub fn kind_name(kind: LibraryKind) -> &'static str {
    match kind {
        LibraryKind::Prompt => "prompt",
        LibraryKind::Skill => "skill",
        LibraryKind::Hook => "hook",
        LibraryKind::Template => "template",
        LibraryKind::Subagent => "subagent",
        LibraryKind::Rule => "rule",
    }
}

/// What is known of the library.
#[derive(Debug, Default)]
pub struct Library {
    /// Nothing until they are read.
    items: Option<Vec<LibraryItem>>,
    plugins: Option<Vec<PluginInstall>>,
}

impl Library {
    pub fn list(&mut self, items: Vec<LibraryItem>) {
        self.items = Some(items);
    }

    pub fn list_plugins(&mut self, plugins: Vec<PluginInstall>) {
        self.plugins = Some(plugins);
    }

    /// Whether the items have been read.
    pub fn is_listed(&self) -> bool {
        self.items.is_some()
    }

    /// Whether the plugins have.
    pub fn has_plugins(&self) -> bool {
        self.plugins.is_some()
    }

    pub fn item(&self, id: &str) -> Option<&LibraryItem> {
        self.items().find(|item| item.id == id)
    }

    fn items(&self) -> impl Iterator<Item = &LibraryItem> {
        self.items.iter().flatten()
    }

    fn plugins(&self) -> impl Iterator<Item = &PluginInstall> {
        self.plugins.iter().flatten()
    }

    /// How much there is of a section.
    pub fn count(&self, section: Section) -> usize {
        let brought = self.plugins().map(|plugin| section.brought_by(plugin));
        let items = self
            .items()
            .filter(|item| Some(item.kind) == section.kind());
        brought.sum::<usize>() + items.count()
    }

    /// The items of a kind.
    pub fn of_kind(&self, kind: LibraryKind) -> Vec<&LibraryItem> {
        self.items().filter(|item| item.kind == kind).collect()
    }

    /// The plugins that bring something to a section, with how much. The one
    /// that brings the most is first.
    pub fn contributors(&self, section: Section) -> Vec<(&PluginInstall, usize)> {
        let all = self.plugins();
        let all = all.map(|plugin| (plugin, section.brought_by(plugin)));
        let mut all: Vec<_> = all.filter(|(_, count)| *count > 0).collect();
        all.sort_by_key(|(_, count)| Reverse(*count));
        all
    }
}

/// Whether an item is among those that `query` looks for.
pub fn is_found(item: &LibraryItem, query: &str) -> bool {
    let query = trim(query).to_lowercase();
    let about = item.description.as_deref().unwrap_or_default();
    let mut texts = [&*item.name, &*item.slug, about].into_iter();
    texts.any(|text| text.to_lowercase().contains(&query))
}

/// Who an item is from.
pub fn origin(item: &LibraryItem) -> &str {
    if item.editable {
        "You"
    } else {
        item.source.as_deref().unwrap_or("plugin")
    }
}

/// What an agent is called.
pub fn agent_title(id: &str) -> &'static str {
    match agent_name(id) {
        "" => "Custom",
        name => name,
    }
}

/// What a rule goes to, and where that is.
pub fn rule_place(rule: &RuleSpec) -> (&'static str, String) {
    let format = match rule.format {
        RuleFormat::General => "General",
        RuleFormat::Copilot => "GitHub Copilot",
    };
    let place = match rule.scope {
        LibraryScope::Global => "Global".to_owned(),
        LibraryScope::Folder => {
            let path = rule.folder.as_deref().filter(|path| !path.is_empty());
            let last = path.map(|path| {
                let mut parts = path.rsplit(['/', '\\']);
                parts.find(|part| !part.is_empty()).unwrap_or(path)
            });
            format!("Folder: {}", last.unwrap_or("…"))
        }
    };
    (format, place)
}

/// What a plugin is called.
pub fn plugin_title(plugin: &PluginManifest) -> &str {
    let title = plugin.display_name.as_deref();
    title
        .filter(|title| !trim(title).is_empty())
        .unwrap_or(&plugin.name)
}

/// What to say of a call about the library that didn't work.
pub fn refusal(error: &ClientError) -> String {
    let ClientError::Refused { status, message } = error else {
        return error.to_string();
    };
    let message = trim(message);
    let answer: Value = serde_json::from_str(message).unwrap_or_default();
    let said = ["error", "message"].map(|name| answer[name].as_str().unwrap_or_default());
    let said = said.into_iter().find(|said| !said.is_empty());
    let plain = (answer.is_null() && !message.is_empty()).then_some(message);
    said.or(plain)
        .map_or_else(|| format!("HTTP {status}"), str::to_owned)
}
