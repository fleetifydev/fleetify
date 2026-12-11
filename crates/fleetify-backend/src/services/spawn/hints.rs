//! Free-text hints resolved to catalog ids: the provider, the model, the
//! template, the effort, the project and the server mode.

/// Lowercase + keep only ASCII alphanumerics. `"Claude Code"` → `"claudecode"`,
/// `"opus 4.8"` → `"opus48"`. Used for tolerant fuzzy comparison.
pub(super) fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Fuzzy-match a free-text provider name to a catalog provider id.
pub fn resolve_tool(hint: &str) -> Option<&'static str> {
    let n = norm(hint);
    if n.is_empty() {
        return None;
    }
    // 1. exact id
    if let Some(p) = crate::providers::find_provider(hint.trim().to_lowercase().as_str()) {
        return Some(p.id);
    }
    // 2. exact normalized id or display_name
    for p in crate::providers::CATALOG {
        if norm(p.id) == n || norm(p.display_name) == n {
            return Some(p.id);
        }
    }
    // 3. curated aliases
    let alias = match n.as_str() {
        "claudecode" | "cc" => Some("claude-code"),
        "gpt" | "chatgpt" => Some("openai"),
        "codexcli" => Some("codex-cli"),
        _ => None,
    };
    if alias.is_some() {
        return alias;
    }
    // 4. the hint normalized-contains a provider id (longest id wins to avoid
    //    short-id false positives)
    let mut best: Option<&'static str> = None;
    for p in crate::providers::CATALOG {
        if n.contains(&norm(p.id)) && best.is_none_or(|b| norm(p.id).len() > norm(b).len()) {
            best = Some(p.id);
        }
    }
    best
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelResolution {
    None,
    One(&'static str),
    Many(Vec<&'static str>),
}

/// Scan a set of providers' models for a normalized hint. Exact (normalized)
/// id/label match wins outright; otherwise normalized-substring matches are
/// collected and deduped.
pub(super) fn scan_models(
    providers: &[&'static crate::providers::ProviderSpec],
    n: &str,
) -> ModelResolution {
    scan_pairs(
        providers
            .iter()
            .flat_map(|p| p.default_models.iter().map(|m| (m.id, m.label))),
        n,
    )
}

/// [`scan_models`] over `(id, label)` pairs.
pub(super) fn scan_pairs(
    models: impl IntoIterator<Item = (&'static str, &'static str)>,
    n: &str,
) -> ModelResolution {
    let mut hits: Vec<&'static str> = Vec::new();
    for (id, label) in models {
        if norm(id) == n || norm(label) == n {
            return ModelResolution::One(id);
        }
        if norm(id).contains(n) || norm(label).contains(n) {
            hits.push(id);
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits.len() {
        0 => ModelResolution::None,
        1 => ModelResolution::One(hits[0]),
        _ => ModelResolution::Many(hits),
    }
}

/// `(id, label)` of each model the embedded catalog snapshot lists for
/// `provider_id`.
pub(super) fn snapshot_models(provider_id: &str) -> Vec<(&'static str, &'static str)> {
    crate::providers::catalog_snapshot::snapshot_providers()
        .and_then(|p| p.get(provider_id))
        .and_then(|p| p.get("models"))
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = m.get("id")?.as_str()?;
                    let label = m.get("label").and_then(|l| l.as_str()).unwrap_or(id);
                    Some((id, label))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Fuzzy-match a model hint to a catalog model id. Tries the scoped provider
/// first, then falls back to a global scan. CLI agents (claude/codex)
/// carry empty `default_models` in the backend catalog — their picker lists
/// live frontend-side — but the canonical dash-form ids (exactly what the CLI
/// dispatches, e.g. `claude-opus-4-8`) live on the API-provider consts, so the
/// global fallback is what actually resolves a CLI agent's model. OpenRouter
/// sits out of that scan: its `vendor/model` slugs mirror other providers'
/// models (`anthropic/claude-opus-4.8` next to `claude-opus-4-8`), so they
/// would turn a clear hint ambiguous, and no CLI agent dispatches them. A hint
/// scoped to OpenRouter still matches them.
pub fn resolve_model(provider_id: Option<&str>, hint: &str) -> ModelResolution {
    let n = norm(hint);
    if n.is_empty() {
        return ModelResolution::None;
    }
    if let Some(p) = provider_id.and_then(crate::providers::find_provider) {
        match scan_models(&[p], n.as_str()) {
            ModelResolution::None => {} // fall through
            hit => return hit,
        }
        // An ACP agent lists its models live, so the static catalog has none
        // for it; the embedded snapshot carries the ids it reports (the
        // Antigravity CLI's Gemini 4 Hydrogen tiers).
        if p.default_models.is_empty() && crate::bridges::acp_agent::profile(p.id).is_some() {
            match scan_pairs(snapshot_models(p.id), n.as_str()) {
                ModelResolution::None => {} // fall through to global
                hit => return hit,
            }
        }
    }
    let all: Vec<&'static crate::providers::ProviderSpec> = crate::providers::CATALOG
        .iter()
        .filter(|p| p.id != "openrouter")
        .collect();
    scan_models(&all, n.as_str())
}

/// True if `id` is a real backend builtin template (so we never set an
/// invalid `agent_template`). NB: `code_review` is a frontend UX preset,
/// not a backend template — only `reverse_engineering` validates today.
pub(super) fn valid_template(id: &str) -> bool {
    let id = id.trim();
    crate::intelligence::installed()
        .personas()
        .iter()
        .any(|p| p.id == id)
}

/// Best-effort keyword → builtin-template id. Optional field: returns
/// `None` (never a gap) when nothing maps to a *real* backend template.
pub fn resolve_template(hint: &str) -> Option<&'static str> {
    let h = hint.trim().to_lowercase();
    if h.is_empty() {
        return None;
    }
    let id = if h.contains("review") {
        "code_review"
    } else if h.contains("revers") || h.contains("reveng") {
        "reverse_engineering"
    } else {
        return None;
    };
    // Only return ids that resolve to a real backend template; a reviewer
    // with no backend template is still a reviewer by title + first task.
    if valid_template(id) {
        Some(id)
    } else {
        None
    }
}

/// Default model id for a CLI agent spawned WITHOUT an explicit model, so the
/// agent starts on a concrete, real model from its available lineup instead of
/// the CLI's own opaque "auto" default. Only agents we deliberately pin return
/// `Some`; `None` keeps the agent on its built-in default (the prior
/// behaviour). No agent is currently pinned.
pub fn default_model_for(_tool: &str) -> Option<&'static str> {
    None
}

/// Map an effort hint to a canonical level. Optional field (never a gap).
pub fn resolve_effort(hint: &str) -> Option<&'static str> {
    match hint.trim().to_lowercase().as_str() {
        "low" => Some("low"),
        "medium" | "med" => Some("medium"),
        "high" => Some("high"),
        "extra_high" | "xhigh" | "extra high" => Some("extra_high"),
        "max" | "maximum" => Some("max"),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectResolution {
    None,
    One(String),
    Many(Vec<String>),
}

/// Resolve a free-text project hint. An absolute path that exists on disk
/// wins outright, `~/…` read as a folder under the user's home, the way
/// people (and Fleet) write it. Otherwise match by basename/substring
/// against the known project paths (the caller's existing sessions).
/// Exactly one match → `One`; zero → `None`; many → `Many` (the form
/// surfaces candidates).
pub fn resolve_project(hint: &str, known: &[String]) -> ProjectResolution {
    let raw = hint.trim();
    if raw.is_empty() {
        return ProjectResolution::None;
    }
    let path = under_home(raw);
    if std::path::Path::new(&path).is_dir() {
        return ProjectResolution::One(path);
    }
    match_known(raw, known)
}

/// `~` and `~/…` (`~\…` too) as the user's home and a folder in it; any
/// other path as it is.
fn under_home(path: &str) -> String {
    if path == "~" {
        return fleetify_core::user_home().to_string_lossy().into_owned();
    }
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => fleetify_core::user_home()
            .join(rest)
            .to_string_lossy()
            .into_owned(),
        None => path.to_string(),
    }
}

/// Match a free-text project hint by basename/substring against `known`
/// folders, ignoring case. Exactly one match → `One`; zero → `None`; many →
/// `Many`, sorted and deduplicated. Never looks at the disk.
pub fn match_known(hint: &str, known: &[String]) -> ProjectResolution {
    let h = hint.trim().to_lowercase();
    if h.is_empty() {
        return ProjectResolution::None;
    }
    let mut hits: Vec<String> = known
        .iter()
        .filter(|kp| {
            let base = std::path::Path::new(kp)
                .file_name()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_lowercase();
            base == h || base.contains(&h) || kp.to_lowercase().contains(&h)
        })
        .cloned()
        .collect();
    hits.sort_unstable();
    hits.dedup();
    match hits.len() {
        0 => ProjectResolution::None,
        1 => ProjectResolution::One(hits.remove(0)),
        _ => ProjectResolution::Many(hits),
    }
}

/// Map a free-text mode hint to `run` (the agent runs on the server) or
/// `attach` (it runs here with the server's tools). Anything else → `None`,
/// and the server's default mode applies.
pub fn resolve_mode(hint: &str) -> Option<&'static str> {
    match norm(hint).as_str() {
        "run" | "runonserver" | "onserver" | "server" | "remote" | "there" => Some("run"),
        "attach" | "attached" | "attachserver" | "here" | "local" | "tools" => Some("attach"),
        _ => None,
    }
}
