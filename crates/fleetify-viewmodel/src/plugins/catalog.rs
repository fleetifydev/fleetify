//! What the page to discover plugins shows (`browse/BrowseTab.tsx`).

use std::collections::HashSet;

use fleetify_client::protocol::{CatalogPlugin, Declares, PluginManifest};

use crate::js::trim;

/// The plugins that Fleetify installs itself and keeps.
const BUILT_IN: [&str; 1] = ["github"];
/// The tags of what is for writing code.
const CODE_TAGS: [&str; 4] = ["productivity", "infrastructure", "dev", "data"];
/// The most that the shelf of picks, and the one for code, hold.
const PICKS: usize = 8;
const CODE: usize = 6;

/// Whether Fleetify installs the plugin `name` itself, and keeps it.
pub fn is_built_in(name: &str, is_official: bool) -> bool {
    is_official && BUILT_IN.contains(&name)
}

/// A kind of thing in a plugin, by which the user narrows the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provides {
    Mcp,
    Skills,
    Prompts,
    Hooks,
    Subagents,
    Workflows,
}

impl Provides {
    /// In the order they are listed.
    pub const ALL: [Self; 6] = [
        Self::Mcp,
        Self::Skills,
        Self::Prompts,
        Self::Hooks,
        Self::Subagents,
        Self::Workflows,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Mcp => "MCP Server",
            Self::Skills => "Skills",
            Self::Prompts => "Prompts",
            Self::Hooks => "Hooks",
            Self::Subagents => "Subagents",
            Self::Workflows => "Workflows",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Mcp => "mcp",
            Self::Skills => "skills",
            Self::Prompts => "prompts",
            Self::Hooks => "hooks",
            Self::Subagents => "subagents",
            Self::Workflows => "workflows",
        }
    }

    /// Whether there is some of it in a plugin.
    pub fn is_in(self, plugin: &PluginManifest) -> bool {
        if plugin.provides.is_empty() {
            self.is_declared(&plugin.declares)
        } else {
            plugin.provides.iter().any(|kind| kind == self.id())
        }
    }

    fn is_declared(self, declares: &Declares) -> bool {
        let mut agents = declares.providers.values();
        match self {
            Self::Mcp => declares.mcp_servers > 0,
            Self::Skills => agents.any(|agent| agent.skills > 0),
            Self::Prompts => declares.prompts > 0,
            Self::Hooks => agents.any(|agent| agent.hooks > 0),
            Self::Subagents => declares.templates > 0,
            Self::Workflows => declares.workflows > 0,
        }
    }

    /// How many plugins of the whole catalog have some of it.
    pub fn count(self, catalog: &[CatalogPlugin]) -> usize {
        let all = catalog.iter();
        all.filter(|entry| self.is_in(&entry.manifest)).count()
    }
}

/// What the user looks for.
#[derive(Debug, Clone, Default)]
pub struct Search {
    pub query: String,
    pub kinds: HashSet<Provides>,
}

impl Search {
    /// Whether they look for anything.
    pub fn is_on(&self) -> bool {
        self.has_query() || !self.kinds.is_empty()
    }

    pub fn has_query(&self) -> bool {
        !trim(&self.query).is_empty()
    }

    pub fn toggle(&mut self, kind: Provides) {
        if !self.kinds.remove(&kind) {
            self.kinds.insert(kind);
        }
    }

    /// The plugins with all the words, and with any of the kinds.
    pub fn found<'a>(&self, catalog: &'a [CatalogPlugin]) -> Vec<&'a CatalogPlugin> {
        let query = trim(&self.query).to_lowercase();
        let all = catalog.iter();
        all.filter(|entry| {
            let plugin = &entry.manifest;
            let is_kind = |kind: &Provides| kind.is_in(plugin);
            (query.is_empty() || words(plugin).contains(&query))
                && (self.kinds.is_empty() || self.kinds.iter().any(is_kind))
        })
        .collect()
    }
}

/// What is looked through for the user's words.
fn words(plugin: &PluginManifest) -> String {
    let tags = plugin.tags.join(" ");
    let texts = [
        &plugin.name,
        plugin.display_name.as_deref().unwrap_or_default(),
        plugin.description.as_deref().unwrap_or_default(),
        &tags,
    ];
    texts.join(" ").to_lowercase()
}

/// The page as it is laid out while the user looks for nothing. Each plugin is
/// in one place only.
#[derive(Debug, Default)]
pub struct Shelves<'a> {
    pub built_in: Vec<&'a CatalogPlugin>,
    pub connectors: Vec<&'a CatalogPlugin>,
    pub hero: Option<&'a CatalogPlugin>,
    pub picks: Vec<&'a CatalogPlugin>,
    pub code: Vec<&'a CatalogPlugin>,
    pub rest: Vec<&'a CatalogPlugin>,
}

impl<'a> Shelves<'a> {
    pub fn of(catalog: &'a [CatalogPlugin]) -> Self {
        let mut shelves = Self::default();
        let mut others = Vec::new();
        for entry in catalog {
            if is_built_in(&entry.manifest.name, entry.source_is_official) {
                shelves.built_in.push(entry);
            } else if entry.connector {
                shelves.connectors.push(entry);
            } else {
                others.push(entry);
            }
        }
        if !others.is_empty() {
            let hero = others.iter().position(|entry| entry.featured);
            shelves.hero = Some(others.remove(hero.unwrap_or_default()));
        }
        for entry in others {
            let mut tags = entry.manifest.tags.iter();
            let is_for_code = tags.any(|tag| CODE_TAGS.contains(&&**tag));
            if entry.featured && shelves.picks.len() < PICKS {
                shelves.picks.push(entry);
            } else if is_for_code && shelves.code.len() < CODE {
                shelves.code.push(entry);
            } else {
                shelves.rest.push(entry);
            }
        }
        shelves
    }
}
