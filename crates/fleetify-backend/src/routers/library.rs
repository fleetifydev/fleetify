//! `/api/library/*` — CRUD for user-authored library items. Items live under
//! `~/.fleetify/library/` (NOT a plugin) and materialize to the selected
//! providers' on-disk locations via the shared `services::plugins::materializers`
//! writers. Cleanup on delete reverses the recorded paths.

use std::path::{Path, PathBuf};

use axum::extract::{Path as AxPath, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::routers::{ApiError, AppState};
use crate::services::extensions::library::types::{
    is_valid_slug, CursorRuleType, HookMode, HookScope, HookSpec, LibraryItem, LibraryKind,
    RuleFormat, RuleScope, RuleSpec,
};
use crate::services::extensions::library::{enumerate, materialize, store};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/library/items", get(list_items).post(create_item))
        .route(
            "/library/items/{id}",
            get(get_item).put(update_item).delete(delete_item),
        )
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    kind: Option<String>,
}

/// A list row: the item plus its origin (`"user"` or a plugin name) and whether
/// the renderer may edit/delete it (plugin-contributed items are read-only).
#[derive(serde::Serialize)]
struct ItemRow {
    #[serde(flatten)]
    item: LibraryItem,
    source: String,
    editable: bool,
    /// The single most-useful on-disk file for this item — drives the row's
    /// open-file-location / open-raw-file / copy-path actions. None for
    /// read-only plugin rows.
    primary_path: Option<String>,
}

async fn list_items(Query(q): Query<ListQuery>) -> Result<Json<Value>, ApiError> {
    let kind = match q.kind.as_deref() {
        Some(s) => Some(
            LibraryKind::parse(s)
                .ok_or_else(|| ApiError::BadRequest(format!("unknown kind: {s}")))?,
        ),
        None => None,
    };
    let mut rows: Vec<ItemRow> = store::list(kind)
        .into_iter()
        .map(|item| ItemRow {
            primary_path: item_primary_path(&item),
            item,
            source: "user".to_string(),
            editable: true,
        })
        .collect();
    // Plugin-contributed items (read-only): the requested kind, or all
    // enumerable kinds when unfiltered.
    let kinds = match kind {
        Some(k) => vec![k],
        None => vec![
            LibraryKind::Skill,
            LibraryKind::Subagent,
            LibraryKind::Template,
        ],
    };
    for k in kinds {
        for (plugin, item) in enumerate::plugin_items(k) {
            rows.push(ItemRow {
                primary_path: None,
                item,
                source: plugin,
                editable: false,
            });
        }
    }
    Ok(Json(serde_json::to_value(rows)?))
}

/// A library item's id from a request path. Items get UUIDs
/// (`create_item`), and the id names the item's folder, which delete
/// removes: anything that isn't a UUID, `..%2F..` for one, is refused (400)
/// before a path is built from it. Displays in the hyphenated lowercase form
/// the folders are named in.
#[derive(Debug, Clone, Copy)]
struct ItemId(uuid::Uuid);

impl<'de> Deserialize<'de> for ItemId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        uuid::Uuid::try_parse(&raw)
            .map(ItemId)
            .map_err(|_| serde::de::Error::custom("a library item id is a UUID"))
    }
}

impl std::fmt::Display for ItemId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.hyphenated().fmt(f)
    }
}

async fn get_item(AxPath(id): AxPath<ItemId>) -> Result<Json<Value>, ApiError> {
    let id = id.to_string();
    let item = store::get(&id)
        .ok_or_else(|| ApiError::NotFound(format!("library item {id} not found")))?;
    Ok(Json(serde_json::to_value(item)?))
}

#[derive(Deserialize)]
struct CreateBody {
    kind: String,
    name: String,
    slug: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    providers: Vec<String>,
    /// The authored payload body: SKILL.md / command md / prompt md / hook json
    /// / template json, depending on `kind`.
    #[serde(default)]
    body: String,
    // ── Rule-only fields (ignored for other kinds) ──
    /// Which rule format/tab: `general` | `cursor` | `copilot`.
    #[serde(default)]
    rule_format: Option<RuleFormat>,
    /// Rule scope: `global` (home files) | `folder` (a chosen project dir).
    #[serde(default)]
    scope: Option<RuleScope>,
    /// Absolute folder path when `scope == folder`.
    #[serde(default)]
    folder: Option<String>,
    /// Cursor rule type: `always` | `intelligent` | `specific` | `manual`.
    #[serde(default)]
    cursor_rule_type: Option<CursorRuleType>,
    /// Globs — Cursor "specific files" / Copilot `applyTo` (comma-separated).
    #[serde(default)]
    globs: Option<String>,
    // ── Hook-only fields (ignored for other kinds; scope/folder shared above) ──
    #[serde(default)]
    hook_mode: Option<HookMode>,
    #[serde(default)]
    hook_trigger: Option<String>,
    #[serde(default)]
    hook_events: Vec<String>,
    #[serde(default)]
    hook_matcher: Option<String>,
    /// Shell command; may contain `${file}`.
    #[serde(default)]
    command: Option<String>,
    /// Timeout in seconds.
    #[serde(default)]
    timeout: Option<u32>,
    /// Base64 of an attached handler file + its filename.
    #[serde(default)]
    handler_file: Option<HandlerFileInput>,
}

/// Build a rule's `RuleSpec` from the request (only meaningful for `Rule`).
fn build_rule_spec(b: &CreateBody) -> RuleSpec {
    RuleSpec {
        format: b.rule_format.unwrap_or_default(),
        scope: b.scope.unwrap_or_default(),
        folder: b.folder.clone().filter(|f| !f.trim().is_empty()),
        cursor_rule_type: b.cursor_rule_type,
        globs: b.globs.clone().filter(|g| !g.trim().is_empty()),
    }
}

/// Validate a rule's spec against its body/description. Returns the 400 message
/// on a missing required field (folder for folder scope; description/globs for
/// the Cursor rule types that need them).
fn validate_rule(b: &CreateBody, spec: &RuleSpec) -> Result<(), ApiError> {
    if spec.scope == RuleScope::Folder && spec.folder.is_none() {
        return Err(ApiError::BadRequest(
            "a folder-scoped rule needs a folder path".into(),
        ));
    }
    if spec.format == RuleFormat::Cursor {
        match spec.cursor_rule_type.unwrap_or_default() {
            CursorRuleType::Intelligent
                if b.description.as_deref().unwrap_or("").trim().is_empty() =>
            {
                return Err(ApiError::BadRequest(
                    "an 'Apply Intelligently' Cursor rule needs a description".into(),
                ));
            }
            CursorRuleType::Specific if spec.globs.is_none() => {
                return Err(ApiError::BadRequest(
                    "an 'Apply to Specific Files' Cursor rule needs globs".into(),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// A base64-encoded handler file attached to a hook.
#[derive(Deserialize)]
struct HandlerFileInput {
    name: String,
    content_base64: String,
}

/// Keep only the basename and a safe charset (block path traversal in an
/// attached filename). Falls back to `handler` when empty.
fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if cleaned.is_empty() {
        "handler".to_string()
    } else {
        cleaned
    }
}

/// Build a hook's `HookSpec` from the request (`scope`/`folder` reuse the rule
/// fields). The handler filename is recorded; the bytes are written separately.
fn build_hook_spec(b: &CreateBody) -> HookSpec {
    HookSpec {
        mode: b.hook_mode.unwrap_or_default(),
        trigger: b.hook_trigger.clone().filter(|t| !t.trim().is_empty()),
        events: b.hook_events.clone(),
        matcher: b.hook_matcher.clone().filter(|m| !m.trim().is_empty()),
        command: b.command.clone().filter(|c| !c.trim().is_empty()),
        timeout: b.timeout,
        handler_file: b.handler_file.as_ref().map(|h| sanitize_filename(&h.name)),
        // `scope`/`folder` are shared with rules (RuleScope on the wire); bridge
        // the identical-variant enum to HookScope.
        scope: match b.scope.unwrap_or_default() {
            RuleScope::Folder => HookScope::Folder,
            RuleScope::Global => HookScope::Global,
        },
        folder: b.folder.clone().filter(|f| !f.trim().is_empty()),
    }
}

/// Validate a hook spec. 400s on the per-mode required fields.
fn validate_hook(spec: &HookSpec) -> Result<(), ApiError> {
    if spec.scope == HookScope::Folder && spec.folder.is_none() {
        return Err(ApiError::BadRequest(
            "a folder-scoped hook needs a folder path".into(),
        ));
    }
    match spec.mode {
        HookMode::Command => {
            if spec.trigger.is_none() {
                return Err(ApiError::BadRequest("a hook needs a trigger".into()));
            }
            if spec.command.is_none() && spec.handler_file.is_none() {
                return Err(ApiError::BadRequest(
                    "a hook needs a command or a handler file".into(),
                ));
            }
        }
        HookMode::Plugin => {
            if spec.handler_file.is_none() {
                return Err(ApiError::BadRequest(
                    "an OpenCode plugin hook needs a .ts file".into(),
                ));
            }
        }
        HookMode::Gateway => {
            if spec.handler_file.is_none() || spec.events.is_empty() {
                return Err(ApiError::BadRequest(
                    "a gateway hook needs a handler file and at least one event".into(),
                ));
            }
        }
    }
    Ok(())
}

/// Decode a base64 handler file.
fn base64_decode(s: &str) -> anyhow::Result<Vec<u8>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    Ok(STANDARD.decode(s)?)
}

async fn create_item(
    State(_st): State<AppState>,
    Json(b): Json<CreateBody>,
) -> Result<Json<Value>, ApiError> {
    let kind = LibraryKind::parse(&b.kind)
        .ok_or_else(|| ApiError::BadRequest(format!("unknown kind: {}", b.kind)))?;
    if !is_valid_slug(&b.slug) {
        return Err(ApiError::BadRequest(
            "slug must match ^[a-z0-9][a-z0-9-]*$".into(),
        ));
    }
    if kind.is_provider_scoped() && b.providers.is_empty() {
        return Err(ApiError::BadRequest(format!(
            "{} items need at least one provider",
            b.kind
        )));
    }
    if store::slug_taken(kind, &b.slug, None) {
        return Err(ApiError::Conflict(
            json!({ "error": format!("a {} named '{}' already exists", b.kind, b.slug) }),
        ));
    }

    // Rule items carry a typed spec (format/scope/folder/cursor-type/globs).
    let rule_spec = if kind == LibraryKind::Rule {
        let spec = build_rule_spec(&b);
        validate_rule(&b, &spec)?;
        Some(spec)
    } else {
        None
    };
    let hook_spec = if kind == LibraryKind::Hook {
        let spec = build_hook_spec(&b);
        validate_hook(&spec)?;
        Some(spec)
    } else {
        None
    };

    let id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    let dir = store::item_dir(&id);
    let payload =
        write_payload(&dir, kind, &b.body).map_err(|e| ApiError::Internal(e.to_string()))?;
    if let Some(hf) = &b.handler_file {
        let bytes = base64_decode(&hf.content_base64)
            .map_err(|e| ApiError::BadRequest(format!("bad handler_file: {e}")))?;
        std::fs::write(dir.join(sanitize_filename(&hf.name)), bytes)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    }

    let mut item = LibraryItem {
        id,
        kind,
        name: b.name,
        slug: b.slug,
        description: b.description,
        providers: b.providers,
        materialized: vec![],
        hook_merge: vec![],
        rule_merge: vec![],
        rule_spec,
        hook_spec,
        created_at: now.clone(),
        updated_at: now,
    };
    let out = materialize::materialize_item(&item, &payload)?;
    item.materialized = out.materialized;
    item.hook_merge = out.hook_merge;
    item.rule_merge = out.rule_merge;
    store::save(&item)?;
    Ok(Json(serde_json::to_value(item)?))
}

async fn delete_item(AxPath(id): AxPath<ItemId>) -> Result<Json<Value>, ApiError> {
    let id = id.to_string();
    let item = store::get(&id)
        .ok_or_else(|| ApiError::NotFound(format!("library item {id} not found")))?;
    materialize::unmaterialize_item(&item.materialized, &item.hook_merge, &item.rule_merge);
    store::delete_record(&id)?;
    Ok(Json(json!({ "ok": true })))
}

/// Edit an item: kind + slug are immutable; name/description/providers update,
/// and the body is rewritten only when a non-empty one is supplied (so a
/// providers-only edit keeps the existing payload). Re-materializes from
/// scratch so dropped providers are cleaned up.
async fn update_item(
    State(_st): State<AppState>,
    AxPath(id): AxPath<ItemId>,
    Json(b): Json<CreateBody>,
) -> Result<Json<Value>, ApiError> {
    let id = id.to_string();
    let mut item = store::get(&id)
        .ok_or_else(|| ApiError::NotFound(format!("library item {id} not found")))?;
    if item.kind.is_provider_scoped() && b.providers.is_empty() {
        return Err(ApiError::BadRequest(format!(
            "{} items need at least one provider",
            b.kind
        )));
    }
    // Recompute the rule spec (format/scope/folder/cursor-type/globs) before
    // re-materializing, so an edit can re-point scope/folder/format cleanly.
    let rule_spec = if item.kind == LibraryKind::Rule {
        let spec = build_rule_spec(&b);
        validate_rule(&b, &spec)?;
        Some(spec)
    } else {
        None
    };
    let hook_spec = if item.kind == LibraryKind::Hook {
        let spec = build_hook_spec(&b);
        validate_hook(&spec)?;
        Some(spec)
    } else {
        None
    };
    // Write the new payload (and handler file) before touching what is
    // materialized: a write or decode failure used to return after the old
    // artifacts were already removed, with the record still listing them.
    let dir = store::item_dir(&id);
    let payload = if b.body.is_empty() {
        existing_payload(&dir, item.kind)
    } else {
        write_payload(&dir, item.kind, &b.body).map_err(|e| ApiError::Internal(e.to_string()))?
    };
    if let Some(hf) = &b.handler_file {
        std::fs::create_dir_all(&dir).ok();
        let bytes = base64_decode(&hf.content_base64)
            .map_err(|e| ApiError::BadRequest(format!("bad handler_file: {e}")))?;
        std::fs::write(dir.join(sanitize_filename(&hf.name)), bytes)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    }

    materialize::unmaterialize_item(&item.materialized, &item.hook_merge, &item.rule_merge);

    item.name = b.name;
    item.description = b.description;
    item.providers = b.providers;
    item.rule_spec = rule_spec;
    item.hook_spec = hook_spec;
    item.updated_at = chrono::Utc::now().to_rfc3339();

    match materialize::materialize_item(&item, &payload) {
        Ok(out) => {
            item.materialized = out.materialized;
            item.hook_merge = out.hook_merge;
            item.rule_merge = out.rule_merge;
        }
        Err(e) => {
            // The old artifacts are gone and materialize_item undid its own
            // partial work: record that, so nothing stale is listed.
            item.materialized.clear();
            item.hook_merge.clear();
            item.rule_merge.clear();
            store::save(&item)?;
            return Err(e.into());
        }
    }
    store::save(&item)?;
    Ok(Json(serde_json::to_value(item)?))
}

/// The on-disk payload path for an existing item (no write) — used when an edit
/// changes only metadata/providers and keeps the current body.
fn existing_payload(dir: &Path, kind: LibraryKind) -> PathBuf {
    match kind {
        LibraryKind::Skill => dir.join("skill"),
        LibraryKind::Prompt => dir.join("prompt.md"),
        LibraryKind::Hook => dir.to_path_buf(),
        LibraryKind::Template => dir.join("system_prompt.md"),
        LibraryKind::Subagent => dir.join("subagent.md"),
        LibraryKind::Rule => dir.join("rule.md"),
    }
}

/// The single most-useful on-disk file for an authored item, for the row's
/// "open file location / open raw file" actions: the first materialized
/// artifact, else the first merged config it touched, else the store payload
/// (the authored source, which always exists for a user item).
fn item_primary_path(item: &LibraryItem) -> Option<String> {
    let base = if let Some(m) = item.materialized.first() {
        m.path.clone()
    } else if let Some(h) = item.hook_merge.first() {
        h.file.clone()
    } else if let Some(r) = item.rule_merge.first() {
        r.file.clone()
    } else {
        existing_payload(&store::item_dir(&item.id), item.kind)
            .to_string_lossy()
            .into_owned()
    };
    // Skills (and Hermes-gateway hooks) record a DIRECTORY as their path; resolve
    // it to the raw file inside so "open raw file" opens the file, not the folder
    // ("open file location" then reveals that file highlighted in its folder).
    let p = Path::new(&base);
    if p.is_dir() {
        for f in ["SKILL.md", "HOOK.yaml"] {
            let cand = p.join(f);
            if cand.is_file() {
                return Some(cand.to_string_lossy().into_owned());
            }
        }
    }
    Some(base)
}

/// Write the authored body into the item dir, returning the payload path the
/// materializer reads (a dir for skills, the file for everything else).
fn write_payload(dir: &Path, kind: LibraryKind, body: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let payload = match kind {
        LibraryKind::Skill => {
            let sdir = dir.join("skill");
            std::fs::create_dir_all(&sdir)?;
            std::fs::write(sdir.join("SKILL.md"), body)?;
            sdir
        }
        LibraryKind::Prompt => {
            let p = dir.join("prompt.md");
            std::fs::write(&p, body)?;
            p
        }
        LibraryKind::Hook => {
            // New hooks carry a HookSpec on the item; the payload is the item
            // dir (the attached handler, if any, is written by the caller).
            // Legacy callers still send a hook.json body.
            if !body.is_empty() {
                std::fs::write(dir.join("hook.json"), body)?;
            }
            dir.to_path_buf()
        }
        LibraryKind::Template => {
            // The authored body is the agent preset's system prompt; the rest
            // of the spec derives from item metadata (see services::templates).
            let p = dir.join("system_prompt.md");
            std::fs::write(&p, body)?;
            p
        }
        LibraryKind::Subagent => {
            // A single agent markdown file (frontmatter + system prompt).
            let p = dir.join("subagent.md");
            std::fs::write(&p, body)?;
            p
        }
        LibraryKind::Rule => {
            // Plain rule text; merged per-provider into the global rule file.
            let p = dir.join("rule.md");
            std::fs::write(&p, body)?;
            p
        }
    };
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_id_is_a_uuid() {
        let id = "7f0b8a52-3c1e-4f7a-9d2b-0c4e5a6b7c8d";
        let parsed: ItemId = serde_json::from_value(json!(id)).unwrap();
        assert_eq!(parsed.to_string(), id);
        for bad in ["../x", "..", "../../victim", "a/b", "", "x", "7f0b8a52"] {
            assert!(
                serde_json::from_value::<ItemId>(json!(bad)).is_err(),
                "{bad:?} must be refused"
            );
        }
    }

    /// An id names the item's folder, which delete removes. One that isn't
    /// a UUID, such as `..%2F..%2Fvictim`, is refused before any path is
    /// built from it.
    // The env lock is held across the requests: the handlers read
    // FLEETIFY_HOME.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_id_that_is_not_a_uuid_reaches_no_folder() {
        use tower::ServiceExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join(".fleetify");
        let victim = home.join("victim");
        std::fs::create_dir_all(&victim).unwrap();
        // The store's folder exists once the user has any item.
        std::fs::create_dir_all(home.join("library").join("items")).unwrap();
        std::fs::write(
            victim.join("meta.json"),
            serde_json::to_vec(&json!({
                "id": "victim", "kind": "prompt", "name": "v", "slug": "v",
                "providers": [], "created_at": "t", "updated_at": "t",
            }))
            .unwrap(),
        )
        .unwrap();
        let state = crate::test_support::app_state().await;
        let _lock = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _restore = crate::test_support::RestoreEnv::saving(&["FLEETIFY_HOME"]);
        std::env::set_var("FLEETIFY_HOME", &home);
        assert!(
            store::get("../../victim").is_some(),
            "the fixture must be reachable through the raw id"
        );

        for method in ["GET", "DELETE"] {
            let res = router()
                .with_state(state.clone())
                .oneshot(
                    axum::http::Request::builder()
                        .method(method)
                        .uri("/library/items/..%2F..%2Fvictim")
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                axum::http::StatusCode::BAD_REQUEST,
                "{method}"
            );
        }
        assert!(victim.join("meta.json").is_file(), "the folder was removed");
    }

    #[test]
    fn sanitize_filename_strips_paths() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("a/b\\c.py"), "c.py");
        assert_eq!(sanitize_filename("handler.py"), "handler.py");
        assert_eq!(sanitize_filename("weird name!.sh"), "weirdname.sh");
        assert_eq!(sanitize_filename("/"), "handler");
    }

    #[test]
    fn validate_hook_enforces_per_mode_fields() {
        let cmd = HookSpec {
            mode: HookMode::Command,
            trigger: Some("pre_tool_use".into()),
            command: Some("x".into()),
            ..Default::default()
        };
        assert!(validate_hook(&cmd).is_ok());

        let no_trigger = HookSpec {
            mode: HookMode::Command,
            command: Some("x".into()),
            ..Default::default()
        };
        assert!(validate_hook(&no_trigger).is_err());

        let plugin_no_file = HookSpec {
            mode: HookMode::Plugin,
            ..Default::default()
        };
        assert!(validate_hook(&plugin_no_file).is_err());

        let gw = HookSpec {
            mode: HookMode::Gateway,
            events: vec!["agent:start".into()],
            handler_file: Some("h.py".into()),
            ..Default::default()
        };
        assert!(validate_hook(&gw).is_ok());

        let folder_no_path = HookSpec {
            mode: HookMode::Command,
            trigger: Some("stop".into()),
            command: Some("x".into()),
            scope: HookScope::Folder,
            ..Default::default()
        };
        assert!(validate_hook(&folder_no_path).is_err());
    }
}
