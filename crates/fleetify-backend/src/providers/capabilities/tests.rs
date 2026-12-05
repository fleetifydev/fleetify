use super::permission_modes::HTTP_MODES;
use super::*;

#[test]
fn permission_capability_serializes_with_kind_tag() {
    let cap = PermissionCapability::Modes {
        modes: &[PermMode {
            id: "default",
            label: "Ask permissions",
            rank: PermissionRank::Ask,
        }],
        sandbox: None,
    };
    let v = serde_json::to_value(cap).unwrap();
    assert_eq!(v["kind"], "modes");
    assert_eq!(v["modes"][0]["id"], "default");
    // The rank stays in the backend; the picker's payload is unchanged.
    assert_eq!(
        v["modes"][0],
        serde_json::json!({"id": "default", "label": "Ask permissions"})
    );
}

/// Each provider's own bypass and auto-approve modes rank with Claude's
/// `bypassPermissions`, so the clamps can't be stepped around through
/// another provider's vocabulary.
#[test]
fn auto_approve_modes_rank_highest_on_every_provider() {
    for (provider, mode) in [
        ("claude-code", "bypassPermissions"),
        ("grok-build", "bypassPermissions"),
        ("grok-build", "agent"),
        ("cursor-cli", "agent"),
        ("github-copilot", "autopilot"),
        ("kimi-code", "yolo"),
        ("antigravity-cli", "always-proceed"),
        ("antigravity-sdk", "always-proceed"),
        ("opencode", "build"),
        ("hermes-agent", "bypassPermissions"),
        ("codex-cli", "never"),
        ("codex-cli", "bypassPermissions"),
        ("openai", "bypassPermissions"),
    ] {
        assert_eq!(
            permission_rank(provider, mode),
            PermissionRank::Auto,
            "{provider} {mode}"
        );
    }
}

/// Claude's `dontAsk` denies any tool its permission rules don't allow,
/// rather than ask: it ranks with asking on both sides.
#[test]
fn claude_dont_ask_ranks_ask_on_both_sides() {
    for side in [RankSide::Caller, RankSide::Target] {
        assert_eq!(
            rank_for(side, "claude-code", "dontAsk", None),
            PermissionRank::Ask
        );
    }
}

#[test]
fn unknown_modes_rank_highest() {
    for provider in [
        "claude-code",
        "codex-cli",
        "cursor-cli",
        "kimi-code",
        "openai",
    ] {
        for mode in [
            "",
            "nope",
            "dontAsk",
            "Default",
            "dangerouslySkipPermissions",
        ] {
            // Claude knows `dontAsk` as its own mode.
            if provider == "claude-code" && mode == "dontAsk" {
                continue;
            }
            assert_eq!(
                permission_rank(provider, mode),
                PermissionRank::Auto,
                "{provider} {mode:?}"
            );
        }
    }
}

#[test]
fn modes_rank_by_what_their_bridge_does() {
    use PermissionRank::*;
    for (provider, mode, rank) in [
        ("claude-code", "plan", ReadOnly),
        ("claude-code", "default", Ask),
        ("claude-code", "acceptEdits", AcceptEdits),
        ("cursor-cli", "plan", ReadOnly),
        ("cursor-cli", "ask", Ask),
        ("cursor-cli", "default", Ask),
        // Copilot and Kimi run `plan` as ask; so do Hermes and the
        // agentic runner, which have no plan mode.
        ("github-copilot", "plan", Ask),
        ("github-copilot", "ask", Ask),
        ("github-copilot", "acceptEdits", AcceptEdits),
        ("kimi-code", "plan", Ask),
        ("hermes-agent", "plan", Ask),
        ("openai", "plan", Ask),
        ("openai", "default", Ask),
        ("opencode", "plan", Ask),
        // OpenCode runs the canonical ids in its `build` agent.
        ("opencode", "default", Auto),
        ("antigravity-cli", "request-review", Ask),
        ("antigravity-cli", "proceed-in-sandbox", AcceptEdits),
        ("antigravity-cli", "default", Ask),
        // Codex, by approval policy in the mode's own sandbox; as a
        // target, `never` (plan's policy) ranks auto.
        ("codex-cli", "plan", Auto),
        ("codex-cli", "untrusted", Ask),
        ("codex-cli", "default", Ask),
        ("codex-cli", "on-request", AcceptEdits),
        ("codex-cli", "acceptEdits", AcceptEdits),
        // No tools at all.
        ("perplexity", "bypassPermissions", ReadOnly),
    ] {
        assert_eq!(permission_rank(provider, mode), rank, "{provider} {mode}");
    }
}

/// As a target, Codex in approval `never` runs MCP tools without asking,
/// outside its own sandbox, so it ranks auto whatever its sandbox. As a
/// caller it keeps what the user granted.
#[test]
fn codex_never_ranks_auto_as_a_target_whatever_its_sandbox() {
    use PermissionRank::*;
    use RankSide::*;
    for (mode, sandbox) in [
        ("plan", None),
        ("never", Some("read-only")),
        ("plan", Some("read-only")),
        ("never", None),
    ] {
        assert_eq!(
            rank_for(Target, "codex-cli", mode, sandbox),
            Auto,
            "{mode} {sandbox:?}"
        );
    }
    assert_eq!(rank_for(Caller, "codex-cli", "plan", None), ReadOnly);
    assert_eq!(
        rank_for(Caller, "codex-cli", "never", Some("read-only")),
        ReadOnly
    );
    // The other policies keep their rank on both sides.
    assert_eq!(rank_for(Target, "codex-cli", "untrusted", None), Ask);
    assert_eq!(
        rank_for(Target, "codex-cli", "on-request", None),
        AcceptEdits
    );
}

/// Neither Antigravity bridge acts on `proceed-in-sandbox`, so the agent
/// asking gets no more than asking from it; as a target it keeps the
/// native tier's rank.
#[test]
fn proceed_in_sandbox_ranks_ask_for_a_caller() {
    for provider in ["antigravity-cli", "antigravity-sdk"] {
        assert_eq!(
            rank_for(RankSide::Caller, provider, "proceed-in-sandbox", None),
            PermissionRank::Ask,
            "{provider}"
        );
        assert_eq!(
            rank_for(RankSide::Target, provider, "proceed-in-sandbox", None),
            PermissionRank::AcceptEdits,
            "{provider}"
        );
    }
}

/// Codex's sandbox override is half of its permission: `never` asks
/// nothing, and only the read-only sandbox keeps that harmless.
#[test]
fn codex_ranks_the_sandbox_it_actually_gets() {
    use PermissionRank::*;
    assert_eq!(codex_session_rank("plan", Some("danger-full-access")), Auto);
    assert_eq!(codex_session_rank("plan", Some("workspace-write")), Auto);
    assert_eq!(
        codex_session_rank("on-request", Some("danger-full-access")),
        Auto
    );
    assert_eq!(codex_session_rank("on-request", Some("read-only")), Ask);
    // As a target `never` ranks auto in any sandbox; as a caller the
    // read-only sandbox keeps it read-only.
    assert_eq!(codex_session_rank("never", Some("read-only")), Auto);
    assert_eq!(
        rank_for(RankSide::Caller, "codex-cli", "never", Some("read-only")),
        ReadOnly
    );
    assert_eq!(
        codex_session_rank("untrusted", Some("danger-full-access")),
        Ask
    );
    // An override Codex doesn't know is ignored, as the bridge ignores it.
    assert_eq!(
        rank_for(RankSide::Caller, "codex-cli", "plan", Some("bogus")),
        ReadOnly
    );
    assert_eq!(codex_session_rank("nope", None), Auto);
}

/// `auto` runs each turn on one of the tools routing picks, so as a
/// target a mode ranks as high as it does on any of them, and as a
/// caller as low.
#[test]
fn the_routing_sentinel_ranks_by_the_tools_it_routes_to() {
    use PermissionRank::*;
    use RankSide::*;
    assert_eq!(permission_rank("auto", "default"), Ask);
    // Codex's plan runs MCP tools without asking.
    assert_eq!(permission_rank("auto", "plan"), Auto);
    assert_eq!(permission_rank("auto", "bypassPermissions"), Auto);
    assert_eq!(rank_for(Caller, "auto", "default", None), Ask);
    assert_eq!(rank_for(Caller, "auto", "plan", None), ReadOnly);
    assert_eq!(rank_for(Caller, "auto", "bypassPermissions", None), Auto);
    assert_eq!(rank_for(Caller, "auto", "nope", None), ReadOnly);
    assert_eq!(rank_for(Target, "auto", "nope", None), Auto);
}

/// A mode a provider doesn't list ranks high for the agent being started
/// or handed work, and low for the agent asking.
#[test]
fn an_unknown_mode_ranks_high_as_a_target_and_low_as_a_caller() {
    use PermissionRank::*;
    use RankSide::*;
    for provider in [
        "claude-code",
        "codex-cli",
        "cursor-cli",
        "kimi-code",
        "openai",
    ] {
        assert_eq!(rank_for(Target, provider, "nope", None), Auto, "{provider}");
        assert_eq!(
            rank_for(Caller, provider, "nope", None),
            ReadOnly,
            "{provider}"
        );
    }
}

/// The bypass ids each bridge still honours are listed, so a caller in
/// one keeps its rank.
#[test]
fn the_bypass_aliases_each_bridge_honours_rank_auto_for_callers() {
    for (provider, mode) in [
        ("claude-code", "dangerouslySkipPermissions"),
        ("grok-build", "agent"),
        ("grok-build", "dontAsk"),
        ("cursor-cli", "bypassPermissions"),
        ("cursor-cli", "dangerouslySkipPermissions"),
        ("github-copilot", "bypassPermissions"),
        ("github-copilot", "dontAsk"),
        ("kimi-code", "bypassPermissions"),
        ("kimi-code", "dontAsk"),
        ("opencode", "bypassPermissions"),
        ("opencode", "default"),
        ("hermes-agent", "dontAsk"),
        ("antigravity-cli", "bypassPermissions"),
        ("antigravity-cli", "dontAsk"),
        ("antigravity-sdk", "bypassPermissions"),
        ("codex-cli", "dontAsk"),
    ] {
        assert_eq!(
            rank_for(RankSide::Caller, provider, mode, None),
            PermissionRank::Auto,
            "{provider} {mode}"
        );
    }
}

/// Cursor, Kimi and Grok keep `acceptEdits` behind the approval dialog
/// for every tool, so it ranks as asking there.
#[test]
fn accept_edits_ranks_ask_where_the_bridge_asks_for_everything() {
    for provider in ["cursor-cli", "kimi-code", "grok-build"] {
        for side in [RankSide::Caller, RankSide::Target] {
            assert_eq!(
                rank_for(side, provider, "acceptEdits", None),
                PermissionRank::Ask,
                "{provider}"
            );
        }
    }
    assert_eq!(
        permission_rank("github-copilot", "acceptEdits"),
        PermissionRank::AcceptEdits
    );
}

/// The tools listed for `auto` are every tool the routing layer names, and
/// each is a provider.
#[test]
fn the_auto_route_tools_cover_the_routing_agents() {
    use crate::services::routing::traits::AgentKind::*;
    for agent in [Claude, OpenAI, Gemini, Codex, Kimi, GitHubCopilot] {
        let tool = crate::services::routing::persist::agent_kind_to_str(agent);
        assert!(AUTO_ROUTE_TOOLS.contains(&tool), "{tool}");
    }
    for tool in AUTO_ROUTE_TOOLS {
        assert!(crate::providers::find_provider(tool).is_some(), "{tool}");
    }
}

#[test]
fn ranks_order_least_to_most() {
    use PermissionRank::*;
    assert!(ReadOnly < Ask && Ask < AcceptEdits && AcceptEdits < Auto);
}

#[test]
fn effort_capability_serializes_with_kind_tag() {
    let none = serde_json::to_value(EffortCapability::None).unwrap();
    assert_eq!(none["kind"], "none");
    let levels = serde_json::to_value(EffortCapability::Levels {
        levels: vec!["low".into(), "high".into()],
        default: "high".into(),
    })
    .unwrap();
    assert_eq!(levels["kind"], "levels");
    assert_eq!(levels["default"], "high");
}

#[test]
fn effort_from_json_roundtrips_each_kind() {
    use super::EffortCapability::*;
    let levels = serde_json::json!({"kind":"levels","levels":["low","high"],"default":"high"});
    assert_eq!(
        super::EffortCapability::from_json(&levels),
        Some(Levels {
            levels: vec!["low".into(), "high".into()],
            default: "high".into()
        })
    );
    assert_eq!(
        super::EffortCapability::from_json(&serde_json::json!({"kind":"none"})),
        Some(None)
    );
    assert_eq!(
        super::EffortCapability::from_json(&serde_json::json!({"kind":"toggle","default":true})),
        Some(Toggle { default: true })
    );
    assert_eq!(
        super::EffortCapability::from_json(
            &serde_json::json!({"kind":"budget","min":0,"max":10,"default":-1,"can_disable":true})
        ),
        Some(Budget {
            min: 0,
            max: 10,
            default: -1,
            can_disable: true
        })
    );
    assert_eq!(
        super::EffortCapability::from_json(&serde_json::json!({"bad":1})),
        Option::None
    );
}

#[test]
fn timing_serializes_snake_case() {
    let t = ConfigTiming {
        permission: Apply::Spawn,
        effort: Apply::Live,
    };
    let v = serde_json::to_value(t).unwrap();
    assert_eq!(v["permission"], "spawn");
    assert_eq!(v["effort"], "live");
}

#[test]
fn config_timing_marks_acp_bridges_live() {
    assert_eq!(
        config_timing("opencode"),
        ConfigTiming {
            permission: Apply::Live,
            effort: Apply::Live
        }
    );
    assert_eq!(
        config_timing("cursor-cli"),
        ConfigTiming {
            permission: Apply::Live,
            effort: Apply::Live
        }
    );
    assert_eq!(
        config_timing("grok-build"),
        ConfigTiming {
            permission: Apply::Live,
            effort: Apply::Live
        }
    );
    assert_eq!(
        config_timing("hermes-agent"),
        ConfigTiming {
            permission: Apply::Live,
            effort: Apply::Live
        }
    );
    // Copilot: tools at spawn, effort live.
    assert_eq!(
        config_timing("github-copilot"),
        ConfigTiming {
            permission: Apply::Spawn,
            effort: Apply::Live
        }
    );
    // Spawn-fixed.
    assert_eq!(
        config_timing("claude-code"),
        ConfigTiming {
            permission: Apply::Spawn,
            effort: Apply::Spawn
        }
    );
    assert_eq!(
        config_timing("codex-cli"),
        ConfigTiming {
            permission: Apply::Spawn,
            effort: Apply::Spawn
        }
    );
    assert_eq!(
        config_timing("openai"),
        ConfigTiming {
            permission: Apply::Spawn,
            effort: Apply::Spawn
        }
    );
}

#[test]
fn permission_capability_per_provider() {
    // Claude: 4 modes (default/acceptEdits/plan/bypassPermissions), no sandbox.
    match permission_capability("claude-code") {
        PermissionCapability::Modes { modes, sandbox } => {
            assert!(modes.iter().any(|m| m.id == "plan"));
            assert_eq!(modes.len(), 4);
            assert!(sandbox.is_none());
        }
        _ => panic!("claude must be Modes"),
    }
    // Codex: two-axis cross-product.
    match permission_capability("codex-cli") {
        PermissionCapability::ApprovalSandbox {
            approvals,
            sandboxes,
        } => {
            assert_eq!(approvals, &["untrusted", "on-request", "never"]);
            assert_eq!(
                sandboxes,
                &["read-only", "workspace-write", "danger-full-access"]
            );
        }
        _ => panic!("codex must be ApprovalSandbox"),
    }
    // Antigravity CLI: ACP modes, no sandbox toggle; the SDK keeps both.
    match permission_capability("antigravity-cli") {
        PermissionCapability::Modes { modes, sandbox } => {
            assert_eq!(modes.len(), 4);
            assert!(sandbox.is_none());
        }
        _ => panic!("agy must be Modes"),
    }
    match permission_capability("antigravity-sdk") {
        PermissionCapability::Modes { modes, sandbox } => {
            assert_eq!(modes.len(), 3);
            assert!(sandbox.is_some());
        }
        _ => panic!("the Antigravity SDK must be Modes + sandbox"),
    }
    // Perplexity: None.
    assert_eq!(
        permission_capability("perplexity"),
        PermissionCapability::None
    );
    // An HTTP provider: agentic tiers, 3 modes.
    match permission_capability("openai") {
        PermissionCapability::Modes { modes, sandbox } => {
            assert_eq!(modes.len(), 3);
            assert!(!modes.iter().any(|m| m.id == "plan"));
            assert!(sandbox.is_none());
        }
        _ => panic!("openai must be Modes"),
    }
    // Grok Build: the Claude-style four (default/acceptEdits/plan/
    // bypassPermissions), no sandbox.
    match permission_capability("grok-build") {
        PermissionCapability::Modes { modes, sandbox } => {
            assert_eq!(modes.len(), 4);
            assert!(modes.iter().any(|m| m.id == "plan"));
            assert!(modes.iter().any(|m| m.id == "bypassPermissions"));
            assert!(sandbox.is_none());
        }
        _ => panic!("grok-build must be Modes"),
    }
    // HTTP-tier providers (incl. the *-api siblings of CLI agents) fall to the agentic tiers.
    assert_eq!(
        permission_capability("kimi-api"),
        PermissionCapability::Modes {
            modes: HTTP_MODES,
            sandbox: None
        }
    );
    assert_eq!(
        permission_capability("gemini-api"),
        PermissionCapability::Modes {
            modes: HTTP_MODES,
            sandbox: None
        }
    );
}

#[test]
fn tool_matrix_for_allow_deny_agents() {
    let oc = tool_matrix("opencode").expect("opencode has a matrix");
    assert!(oc.tools.contains(&"bash"));
    assert_eq!(oc.decisions, &["allow", "ask", "deny"]);
    assert!(oc.supports_glob);

    let cop = tool_matrix("github-copilot").expect("copilot has a matrix");
    assert!(cop.tools.contains(&"shell"));
    assert_eq!(cop.decisions, &["allow", "deny"]);

    // Non-matrix agents → None.
    assert!(tool_matrix("claude-code").is_none());
    assert!(tool_matrix("codex-cli").is_none());
    assert!(tool_matrix("openai").is_none());
}

#[test]
fn tile_capabilities_bundles_provider_and_model_caps() {
    let openai = crate::providers::CATALOG
        .iter()
        .find(|s| s.id == "openai")
        .expect("openai in catalog");
    let caps = tile_capabilities(openai);
    assert!(matches!(
        caps.permission,
        PermissionCapability::Modes { .. }
    ));
    assert!(matches!(caps.timing.permission, Apply::Spawn));
    assert!(
        !caps.model_efforts.is_empty(),
        "openai ships curated models"
    );
    let claude = crate::providers::CATALOG
        .iter()
        .find(|s| s.id == "claude-code")
        .expect("claude in catalog");
    let ccaps = tile_capabilities(claude);
    assert!(
        matches!(ccaps.permission, PermissionCapability::Modes { modes, .. } if modes.len() == 4)
    );
    assert!(ccaps.model_efforts.is_empty());
}

#[test]
fn effort_capability_is_model_specific() {
    use EffortCapability::*;
    // Every assertion pins a (provider id, model id) pair that EXISTS in
    // the embedded registry snapshot (assets/models-snapshot.json), so the
    // value is the snapshot's effort descriptor — not a hardcoded default.

    // levels — Claude: full set (xhigh + max), default high.
    assert_eq!(
        effort_capability("claude-code", "claude-opus-5"),
        Levels {
            levels: vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into(),
                "max".into(),
                "ultra_code".into()
            ],
            default: "high".into(),
        }
    );
    // levels — Claude Sonnet: xhigh + max, but no ultra_code.
    assert_eq!(
        effort_capability("claude-code", "claude-sonnet-5"),
        Levels {
            levels: vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into(),
                "max".into()
            ],
            default: "high".into(),
        }
    );
    // levels — OpenAI GPT-5.5: `none` up to `xhigh`, no `minimal`; default medium.
    assert_eq!(
        effort_capability("openai", "gpt-5.5"),
        Levels {
            levels: vec![
                "none".into(),
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into()
            ],
            default: "medium".into(),
        }
    );
    // levels — Codex: no `minimal`, adds `xhigh`.
    assert!(matches!(effort_capability("codex-cli", "gpt-5.5"),
            Levels { levels, .. } if !levels.iter().any(|s| s == "minimal") && levels.iter().any(|s| s == "xhigh")));

    // budget — Gemini 2.5: flash can disable, pro cannot.
    assert!(matches!(
        effort_capability("gemini-api", "gemini-2.5-flash"),
        Budget {
            can_disable: true,
            ..
        }
    ));
    assert!(matches!(
        effort_capability("gemini-api", "gemini-2.5-pro"),
        Budget {
            can_disable: false,
            ..
        }
    ));

    // thinking_level — Gemini 3.x: [low, high], default high.
    assert_eq!(
        effort_capability("gemini-api", "gemini-3.6-flash"),
        ThinkingLevel {
            levels: vec!["low".into(), "high".into()],
            default: "high".into(),
        }
    );

    // levels — Grok: 4.3 is graded; the non-reasoning sibling is none.
    assert!(matches!(
        effort_capability("grok", "grok-4.3"),
        Levels { .. }
    ));
    assert_eq!(
        effort_capability("grok", "grok-4.20-0309-non-reasoning"),
        None
    );

    // none — non-reasoning models resolve to None even when present.
    assert_eq!(
        effort_capability("claude-code", "claude-haiku-4-5-20251001"),
        None
    );
    assert_eq!(effort_capability("openai", "gpt-4.1"), None);
    // Anthropic HTTP compat advertises no effort → None (CLI-only).
    assert_eq!(effort_capability("anthropic", "claude-opus-5-5"), None);
    // Unknown provider/model (absent from snapshot) → None.
    assert_eq!(effort_capability("ollama", "llama3"), None);
}
