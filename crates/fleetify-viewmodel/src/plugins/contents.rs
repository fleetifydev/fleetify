//! What is in a plugin, in words (`install/InstallDialog.tsx`,
//! `install/InventoryReview.tsx`, `detail/PluginDetailPage.tsx`).

use fleetify_client::protocol::{
    Declares, PluginInventory, PluginManifest, PluginServer, ProviderDeclares,
};

use crate::library::agent_title;

/// How many there are of `name`, or nothing where there are none.
fn counted(count: usize, name: &'static str) -> Option<(usize, String)> {
    let ending = if count == 1 { "" } else { "s" };
    (count > 0).then(|| (count, format!("{name}{ending}")))
}

/// "1 hook", "2 hooks".
pub fn amount(count: usize, name: &str) -> String {
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} {name}{ending}")
}

/// What a plugin says it brings, a line for each kind.
pub fn promises(plugin: &PluginManifest) -> Vec<String> {
    let all = &plugin.declares;
    let agents = |count: fn(&ProviderDeclares) -> usize| -> usize {
        all.providers.values().map(count).sum()
    };
    let kinds = [
        (all.mcp_servers, "MCP server"),
        (all.templates, "agent template"),
        (all.workflows, "workflow"),
        (agents(|agent| agent.skills), "skill"),
        (agents(|agent| agent.commands), "command"),
        (all.prompts, "Codex prompt"),
        (agents(|agent| agent.hooks), "hook"),
    ];
    let kinds = kinds.into_iter().filter(|(count, _)| *count > 0);
    kinds.map(|(count, name)| amount(count, name)).collect()
}

/// How much a plugin brings in all.
pub fn components(declares: &Declares) -> usize {
    let agents = declares.providers.values();
    let of_agents: usize = agents.map(|agent| agent.skills + agent.hooks).sum();
    declares.mcp_servers + declares.templates + declares.workflows + declares.prompts + of_agents
}

/// What an agent gets of a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRow {
    /// Nothing where it is for whichever agent there is.
    pub agent: Option<String>,
    pub title: &'static str,
    /// How many of what.
    pub counts: Vec<(usize, String)>,
}

/// What each agent gets that a plugin is for.
pub fn provider_rows(plugin: &PluginManifest) -> Vec<ProviderRow> {
    let all = &plugin.declares;
    let for_all = [
        counted(all.mcp_servers, "MCP server"),
        counted(all.workflows, "workflow"),
        counted(all.templates, "template"),
        counted(all.prompts, "prompt"),
    ];
    let for_all = || for_all.iter().flatten().cloned();
    let mut agents: Vec<&String> = Vec::new();
    for agent in plugin.providers.iter().chain(all.providers.keys()) {
        if !agents.contains(&agent) {
            agents.push(agent);
        }
    }
    let rows = agents.into_iter().map(|agent| {
        let own = all.providers.get(agent).copied().unwrap_or_default();
        let own = [counted(own.skills, "skill"), counted(own.hooks, "hook")];
        ProviderRow {
            agent: Some(agent.clone()),
            title: agent_title(agent),
            counts: own.into_iter().flatten().chain(for_all()).collect(),
        }
    });
    let mut rows: Vec<_> = rows.filter(|row| !row.counts.is_empty()).collect();
    if rows.is_empty() && for_all().next().is_some() {
        rows.push(ProviderRow {
            agent: None,
            title: "All agents",
            counts: for_all().collect(),
        });
    }
    rows
}

/// What a kind of thing is called of which there is more than a plugin says.
pub fn excess_name(kind: &str) -> &str {
    match kind {
        "mcp_servers" => "MCP servers",
        "subagents" => "sub-agents",
        "templates" => "agent templates and sub-agents",
        kind => kind,
    }
}

/// An MCP server that a plugin installs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerRow {
    pub name: String,
    /// Where it is, or what is run for it.
    pub what: String,
    /// What else it is given.
    pub notes: Vec<String>,
}

impl ServerRow {
    fn of(server: &PluginServer) -> Self {
        let command = server.command.iter().chain(&server.args);
        let command: Vec<_> = command.map(String::as_str).collect();
        let named = |name: &str, all: &[String]| {
            (!all.is_empty()).then(|| format!("{name}: {}", all.join(", ")))
        };
        let oauth = named("oauth", &server.oauth);
        let oauth =
            oauth.map(|oauth| format!("{oauth} (not used: sign-in runs through discovery)"));
        let notes = [
            named("env", &server.env),
            named("headers", &server.headers),
            oauth,
        ];
        let runs = server.runs.iter().map(|run| format!("runs {run}"));
        Self {
            name: server.name.clone(),
            what: server.url.clone().unwrap_or_else(|| command.join(" ")),
            notes: notes.into_iter().flatten().chain(runs).collect(),
        }
    }
}

/// All that is really in a plugin: its servers, and the names of the rest under
/// what they are.
pub fn inventory(held: &PluginInventory) -> (Vec<ServerRow>, Vec<(&'static str, &[String])>) {
    let servers = held.mcp_servers.iter().map(ServerRow::of).collect();
    let rest: [(&str, &[String]); 6] = [
        ("Hooks", &held.hooks),
        ("Commands", &held.commands),
        ("Skills", &held.skills),
        ("Sub-agents", &held.subagents),
        ("Agent templates", &held.templates),
        ("Workflows", &held.workflows),
    ];
    let rest = rest.into_iter().filter(|(_, names)| !names.is_empty());
    (servers, rest.collect())
}
