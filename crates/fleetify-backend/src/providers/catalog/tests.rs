use super::*;

#[test]
fn parse_context_window_handles_k_and_m() {
    assert_eq!(parse_context_window("1M"), Some(1_000_000));
    assert_eq!(parse_context_window("200K"), Some(200_000));
    assert_eq!(parse_context_window("128K"), Some(128_000));
    assert_eq!(parse_context_window("400K"), Some(400_000));
    assert_eq!(parse_context_window(" 1M "), Some(1_000_000));
    assert_eq!(parse_context_window("nonsense"), None);
}

#[test]
fn context_window_tokens_resolves_known_models() {
    // A cataloged model resolves to a positive window (claude-opus-4-8 is
    // "200K" today); claude-sonnet-4-6 exercises the "1M" parse path; a
    // fake id resolves to None.
    assert!(context_window_tokens("claude-opus-4-8").is_some_and(|w| w > 0));
    assert_eq!(context_window_tokens("claude-sonnet-4-6"), Some(1_000_000));
    assert!(context_window_tokens("does-not-exist-xyz-000").is_none());
}

#[test]
fn catalog_ids_are_unique() {
    let mut ids: Vec<&str> = CATALOG.iter().map(|p| p.id).collect();
    ids.sort_unstable();
    let count_before = ids.len();
    ids.dedup();
    assert_eq!(
        ids.len(),
        count_before,
        "duplicate provider id in CATALOG (after dedup: {ids:?})",
    );
}

#[test]
fn catalog_has_expected_split() {
    let api = CATALOG
        .iter()
        .filter(|p| matches!(p.kind, ProviderKind::Api))
        .count();
    let local = CATALOG
        .iter()
        .filter(|p| matches!(p.kind, ProviderKind::LocalHttp))
        .count();
    let cli = CATALOG
        .iter()
        .filter(|p| matches!(p.kind, ProviderKind::Cli))
        .count();
    // 11 cloud HTTP providers (OpenAI, Anthropic, DeepSeek, Grok, NVIDIA NIM,
    // Kimi, Gemini API, Perplexity, OpenRouter, Cloudflare Workers AI, Ollama
    // Cloud) + 1 local (ollama) + 18 CLI agents (Claude, Codex, Kimi, OpenCode,
    // GitHub Copilot, Cursor, Grok Build, Antigravity CLI, Antigravity SDK,
    // Hermes, Kilo, Cline, Qwen Code, Goose, Kiro, oh-my-pi, Pi, OpenClaw).
    // If you intentionally added/removed a provider, update these constants
    // with the catalog.
    assert_eq!(api, 11, "expected 11 Api providers, got {api}");
    assert_eq!(local, 1, "expected 1 LocalHttp provider, got {local}");
    assert_eq!(cli, 18, "expected 18 Cli agents, got {cli}");
}

#[test]
fn ollama_cloud_in_catalog_is_api_bearer() {
    let p = CATALOG
        .iter()
        .find(|p| p.id == "ollama-cloud")
        .expect("ollama-cloud present");
    assert_eq!(p.display_name, "Ollama Cloud");
    assert!(matches!(p.kind, ProviderKind::Api));
    assert!(matches!(
        p.auth,
        AuthSpec::Bearer {
            env_hint: Some("OLLAMA_API_KEY")
        }
    ));
    assert_eq!(p.default_base_url, "https://ollama.com");
    assert!(p.extras.dynamic_models, "cloud list is fetched live");
    assert!(p.extras.supports_streaming);
}

#[test]
fn ollama_and_cloud_are_distinct_ids() {
    let ids: Vec<_> = CATALOG.iter().map(|p| p.id).collect();
    assert!(ids.contains(&"ollama"));
    assert!(ids.contains(&"ollama-cloud"));
}

#[test]
fn ollama_cloud_models_are_current_and_bare() {
    let p = CATALOG
        .iter()
        .find(|p| p.id == "ollama-cloud")
        .expect("ollama-cloud present");
    let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
    // Bare ids only. The website tags pages show a ":cloud" / "-cloud"
    // suffix, but the direct cloud API ({base}/v1/chat/completions) takes
    // the un-suffixed form — a suffixed id would 404. Guard against a
    // copy-paste of the website tag.
    for m in p.default_models {
        assert!(
            !m.id.contains(":cloud") && !m.id.ends_with("-cloud"),
            "ollama-cloud model id must be bare (no :cloud/-cloud), got {}",
            m.id
        );
    }
    // Representative sample of the current grid (ollama.com/search?c=cloud).
    for id in [
        "glm-5.2",
        "deepseek-v4-pro",
        "gemini-3-flash-preview",
        "minimax-m3",
        "gpt-oss:120b",
        "qwen3-coder:480b",
    ] {
        assert!(ids.contains(&id), "expected current cloud model {id}");
    }
    // Stale entries from the old curated list must be gone.
    assert!(
        !ids.contains(&"deepseek-v3.1:671b"),
        "stale cloud model deepseek-v3.1:671b should be removed"
    );
}

#[test]
fn cursor_is_registered_cli_agent() {
    let c = CATALOG
        .iter()
        .find(|p| p.id == "cursor-cli")
        .expect("cursor in catalog");
    assert!(matches!(c.kind, ProviderKind::Cli));
    assert!(matches!(c.auth, AuthSpec::None));
    assert_eq!(c.bin, "cursor-agent");
    // Models are sourced live from the ACP session (like OpenCode).
    assert!(c.default_models.is_empty());
    // Sign-in detection (token expiry, not the cached `authInfo` profile)
    // is covered by the cursor tests in `cli_auth`.
    // Shell-installer agent: per-OS hints, empty universal hint.
    assert!(c.install_hint.is_empty() && c.install_hints.is_some());
}

#[test]
fn cli_agents_carry_bin_and_install_hint() {
    for p in CATALOG
        .iter()
        .filter(|p| matches!(p.kind, ProviderKind::Cli))
    {
        assert!(!p.bin.is_empty(), "{} has empty bin", p.id);
        // Either the universal `install_hint` (npm CLIs) or the per-OS
        // `install_hints` (shell-installer CLIs like agy) must be set —
        // the renderer needs at least one path to render the Install
        // button.
        assert!(
            !p.install_hint.is_empty() || p.install_hints.is_some(),
            "{} has no install_hint and no install_hints",
            p.id
        );
    }
}

#[test]
fn api_providers_have_non_empty_curated_models() {
    // LocalHttp (ollama) is explicitly dynamic; all cloud Api providers
    // must ship a curated list so the picker has something to show at
    // first connect.
    for p in CATALOG
        .iter()
        .filter(|p| matches!(p.kind, ProviderKind::Api))
    {
        assert!(
            !p.default_models.is_empty(),
            "{} has no default_models",
            p.id
        );
    }
}

#[test]
fn antigravity_cli_and_sdk_are_distinct_siblings() {
    // Two halves of the same engine; same display family ("Antigravity"),
    // separate ids/auth/dispatch. The CLI keeps the picker collapsed to
    // "Auto" (server-side model pin); the SDK exposes a real picker
    // (per-turn LocalAgentConfig(model=...)).
    let cli = CATALOG.iter().find(|p| p.id == "antigravity-cli").unwrap();
    let sdk = CATALOG.iter().find(|p| p.id == "antigravity-sdk").unwrap();
    assert!(matches!(cli.auth, AuthSpec::None));
    assert!(matches!(sdk.auth, AuthSpec::ApiKey { .. }));
    assert!(cli.default_models.is_empty());
    assert!(!sdk.default_models.is_empty());
    assert_eq!(cli.bin, "agy");
    assert_eq!(sdk.bin, "python3");
}

#[test]
fn perplexity_has_citation_extras() {
    let perplexity = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
    assert!(perplexity.extras.citations);
    assert!(perplexity.extras.search_results);
}

#[test]
fn ollama_has_dynamic_models_flag() {
    let ollama = CATALOG.iter().find(|p| p.id == "ollama").unwrap();
    assert!(ollama.extras.dynamic_models);
    assert!(ollama.default_models.is_empty());
}

#[test]
fn catalog_serializes_to_json_round_trip() {
    // The renderer reads this via `GET /providers/catalog` — make sure
    // the static catalog can actually be JSON-serialized without panic.
    let s = serde_json::to_string(CATALOG).expect("serialize");
    assert!(s.contains("\"openai\""));
    assert!(s.contains("\"perplexity\""));
    assert!(s.contains("\"claude-code\""));
}

#[test]
fn perplexity_has_two_groups() {
    let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
    let groups: std::collections::HashSet<&str> =
        p.default_models.iter().filter_map(|m| m.group).collect();
    assert_eq!(groups.len(), 2);
    assert!(groups.contains("Sonar API"));
    assert!(groups.contains("Agent API"));
    // Every Perplexity model must carry a group label — no flat fallback.
    assert!(p.default_models.iter().all(|m| m.group.is_some()));
}

#[test]
fn perplexity_agent_models_carry_endpoint() {
    let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
    for m in p.default_models.iter() {
        match m.group {
            Some("Agent API") => {
                let ep = m.endpoint.expect("Agent API model needs an endpoint");
                assert!(
                    ep.ends_with("/v1/agent"),
                    "Agent endpoint should point at /v1/agent, got {ep}",
                );
            }
            Some("Sonar API") => {
                assert!(
                    m.endpoint.is_none(),
                    "Sonar models fall back to default_base_url",
                );
            }
            _ => panic!("unexpected group: {:?}", m.group),
        }
    }
}

#[test]
fn perplexity_exposes_anthropic_and_google_via_agent_group() {
    let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
    let agent_ids: Vec<&str> = p
        .default_models
        .iter()
        .filter(|m| m.group == Some("Agent API"))
        .map(|m| m.id)
        .collect();
    // Spot-check that the marketplace is wired up.
    assert!(agent_ids
        .iter()
        .any(|id| id.starts_with("anthropic/claude-")));
    assert!(agent_ids.iter().any(|id| id.starts_with("google/gemini-")));
    assert!(agent_ids.iter().any(|id| id.starts_with("xai/grok-")));
    assert!(agent_ids.iter().any(|id| id.starts_with("openai/gpt-")));
}

#[test]
fn provider_spec_carries_optional_install_hints() {
    let p = CATALOG.iter().find(|p| p.id == "openai").unwrap();
    // OpenAI is HTTP-only; no install command applies. Keep None.
    assert!(p.install_hints.is_none());
}

#[test]
fn openai_lineup_is_2026_flagship_only() {
    let p = CATALOG.iter().find(|p| p.id == "openai").unwrap();
    let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
    // Retired / fabricated ids must never appear.
    for retired in [
        "gpt-3.5-turbo",
        "gpt-4-turbo",
        "gpt-4o",
        "gpt-4o-mini",
        "o3",
        "o3-mini",
        "o4-mini",
        "gpt-5.5-pro",   // not in live docs
        "gpt-5.3-codex", // not in live docs
        "gpt-5-nano",    // not confirmed
    ] {
        assert!(
            !ids.contains(&retired),
            "retired/fabricated model still in catalog: {retired}"
        );
    }
    // Verified 2026 lineup (developers.openai.com 2026-05-25).
    for current in [
        "gpt-5.5",
        "gpt-5.4",
        "gpt-5.4-mini",
        "gpt-5.4-nano",
        "gpt-5",
        "gpt-5-mini",
        "gpt-4.1",
    ] {
        assert!(ids.contains(&current), "missing 2026 model: {current}");
    }
}

/// OpenRouter's baked list is only the offline fallback, but a session
/// with no model heals to its first entry, so every entry must be one
/// OpenRouter still serves.
#[test]
fn openrouter_fallback_drops_models_openrouter_no_longer_serves() {
    let p = CATALOG.iter().find(|p| p.id == "openrouter").unwrap();
    let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
    // Gone from openrouter.ai/api/v1/models on 2026-12-01: a turn on
    // anthropic/claude-sonnet-4 got 404 "no provider serves this model".
    for retired in [
        "anthropic/claude-sonnet-4",
        "anthropic/claude-opus-4",
        "openai/o1",
        "deepseek/deepseek-r1",
    ] {
        assert!(
            !ids.contains(&retired),
            "OpenRouter no longer serves {retired}"
        );
    }
    assert_eq!(ids.first(), Some(&"anthropic/claude-sonnet-4.6"));
}

#[test]
fn deepseek_lineup_drops_chat_and_reasoner_for_v4() {
    let p = CATALOG.iter().find(|p| p.id == "deepseek").unwrap();
    let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
    // api-docs.deepseek.com/quick_start/pricing (2026-05-25): exactly 2 models.
    for retired in [
        "deepseek-chat",
        "deepseek-reasoner",
        "deepseek-coder",
        "deepseek-v3.1", // never appeared in live docs
        "deepseek-r1",   // deprecated — use deepseek-v4-flash thinking mode
    ] {
        assert!(!ids.contains(&retired), "retired DeepSeek model: {retired}");
    }
    assert!(ids.contains(&"deepseek-v4-pro"));
    assert!(ids.contains(&"deepseek-v4-flash"));
    assert_eq!(ids.len(), 2, "DeepSeek docs list exactly 2 models");
}

#[test]
fn grok_lineup_current() {
    let p = CATALOG.iter().find(|p| p.id == "grok").unwrap();
    let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
    // Stale / alias ids must not appear (grok-3* retired; grok-4.1-fast is an
    // alias of grok-4.3; grok-code-fast-1 retired → grok-build-0.1).
    for stale in ["grok-3", "grok-3-mini", "grok-4.1-fast", "grok-code-fast-1"] {
        assert!(
            !ids.contains(&stale),
            "stale/alias Grok id in catalog: {stale}"
        );
    }
    // Current baked fallback lineup (live /v1/models + remote catalog override this).
    for cur in [
        "grok-4.3",
        "grok-4.20-0309-reasoning",
        "grok-4.20-0309-non-reasoning",
        "grok-4.20-multi-agent-0309",
        "grok-build-0.1",
    ] {
        assert!(ids.contains(&cur), "missing Grok model: {cur}");
    }
    assert_eq!(ids.len(), 5);
}

#[test]
fn kimi_api_lineup_is_k2_6_and_k2_5() {
    let p = CATALOG.iter().find(|p| p.id == "kimi-api").unwrap();
    let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
    // platform.kimi.ai/docs/models (2026-05-25): Multi-modal table = k2.6, k2.5.
    // kimi-k2.6-thinking / kimi-k2.6-agent are NOT valid model IDs.
    for invalid in [
        "moonshot-v1-128k",
        "moonshot-v1-32k",
        "kimi-k2-0905",
        "kimi-k2.6-thinking", // thinking is a mode, not a model id
        "kimi-k2.6-agent",    // agent is a capability, not a model id
    ] {
        assert!(
            !ids.contains(&invalid),
            "invalid/stale Kimi model id: {invalid}"
        );
    }
    assert!(ids.contains(&"kimi-k2.6"));
    assert!(ids.contains(&"kimi-k2.5"));
}

#[test]
fn gemini_api_lineup_contains_verified_ids() {
    let p = CATALOG.iter().find(|p| p.id == "gemini-api").unwrap();
    let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
    // IDs that were speculative/fake and must not be present.
    for removed in ["gemini-3.1-pro", "gemini-3-flash", "gemini-omni"] {
        assert!(
            !ids.contains(&removed),
            "stale/fake Gemini model id: {removed}"
        );
    }
    // IDs verified against ai.google.dev/gemini-api/docs/models (2026-05-25).
    assert!(ids.contains(&"gemini-3.5-flash"));
    assert!(ids.contains(&"gemini-3.1-pro-preview"));
    assert!(ids.contains(&"gemini-3-flash-preview"));
    assert!(ids.contains(&"gemini-3.1-flash-lite"));
    assert!(ids.contains(&"gemini-2.5-pro"));
    assert!(ids.contains(&"gemini-2.5-flash"));
    assert!(ids.contains(&"gemini-2.5-flash-lite"));
}

#[test]
fn no_model_carries_legacy_note() {
    // The "Legacy" badge is gone — every entry kept in the 2026 catalog
    // is current.
    for p in CATALOG.iter() {
        for m in p.default_models.iter() {
            assert_ne!(
                m.note,
                Some("Legacy"),
                "model {} on provider {} still flagged Legacy",
                m.id,
                p.id
            );
        }
    }
}

#[test]
fn ollama_has_per_os_install_hints() {
    let p = CATALOG.iter().find(|p| p.id == "ollama").unwrap();
    let h = p
        .install_hints
        .as_ref()
        .expect("ollama needs install_hints");
    assert!(h.windows.contains("winget") || h.windows.contains("Ollama"));
    assert!(h.macos.contains("brew") || h.macos.contains("ollama"));
    assert!(h.linux.contains("curl") && h.linux.contains("install.sh"));
}

#[test]
fn npm_cli_agents_have_no_per_os_overrides() {
    // `npm install -g` is portable, so CLIs that ship as npm packages
    // leave `install_hints` None and rely on the single `install_hint`.
    // Antigravity is the exception — its installer is a per-OS shell
    // script (curl/irm), so it populates `install_hints` instead. See
    // `agy_has_per_os_install_hints` below for that side of the contract.
    const NPM_CLI_IDS: &[&str] = &[
        "claude-code",
        "codex-cli",
        "kimi-code",
        "kilo-cli",
        "cline-cli",
        "qwen-code",
        "pi-agent",
    ];
    for p in CATALOG
        .iter()
        .filter(|p| matches!(p.kind, ProviderKind::Cli))
        .filter(|p| NPM_CLI_IDS.contains(&p.id))
    {
        assert!(
            p.install_hints.is_none(),
            "{} (npm-installed) should leave install_hints None",
            p.id,
        );
    }
}

#[test]
fn antigravity_sdk_has_api_key_auth_and_pip_install_hints() {
    let p = CATALOG.iter().find(|p| p.id == "antigravity-sdk").unwrap();
    // SDK lives in Settings → Agents (kind: Cli) but auths via API
    // key — distinct from the agy CLI sibling which uses OAuth.
    assert!(matches!(p.kind, ProviderKind::Cli));
    assert!(
        matches!(
            p.auth,
            AuthSpec::ApiKey {
                env_hint: Some("GEMINI_API_KEY"),
                ..
            }
        ),
        "SDK must declare GEMINI_API_KEY as the env_hint for its ApiKey auth",
    );
    let h = p
        .install_hints
        .as_ref()
        .expect("antigravity-sdk needs per-OS install_hints");
    // Pip command on every platform — only the binary name (pip vs
    // pip3) differs between Windows and macOS/Linux.
    assert!(h.windows.contains("pip install google-antigravity"));
    assert!(h.macos.contains("pip3 install google-antigravity"));
    assert!(h.linux.contains("pip3 install google-antigravity"));
    // SDK ships a real curated picker list — unlike the agy CLI
    // which collapses to a single "Auto" entry because print mode
    // can't accept a model override.
    assert!(
        !p.default_models.is_empty(),
        "SDK picker should expose per-(model × effort) entries"
    );
    assert!(
        p.default_models.iter().any(|m| m.id.starts_with("gemini-")),
        "SDK lineup includes Gemini variants"
    );
    assert!(
        p.default_models.iter().any(|m| m.id.starts_with("claude-")),
        "SDK lineup includes Claude variants"
    );
}

#[test]
fn agy_has_per_os_install_hints() {
    let p = CATALOG.iter().find(|p| p.id == "antigravity-cli").unwrap();
    let h = p
        .install_hints
        .as_ref()
        .expect("agy needs per-OS install_hints");
    assert!(h.windows.contains("irm") && h.windows.contains("antigravity.google"));
    assert!(h.macos.contains("curl") && h.macos.contains("install.sh"));
    assert!(h.linux.contains("curl") && h.linux.contains("install.sh"));
    // `install_hint` stays empty so the install IPC doesn't fall
    // back to an npm command for agy.
    assert!(p.install_hint.is_empty());
}

#[test]
fn every_model_declares_supports_effort_flag() {
    // Schema check: the field must exist and be set on every catalog
    // entry. Per-provider value tables are asserted in Task 2.
    for provider in CATALOG {
        for model in provider.default_models {
            let _ = model.supports_effort;
        }
    }
}

#[test]
fn openai_reasoning_models_support_effort() {
    let p = CATALOG.iter().find(|p| p.id == "openai").unwrap();
    let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
    // All GPT-5.x and GPT-5 variants carry a reasoning lever per docs.
    for id in [
        "gpt-5.5",
        "gpt-5.4",
        "gpt-5.4-mini",
        "gpt-5.4-nano",
        "gpt-5",
        "gpt-5-mini",
    ] {
        assert!(by_id(id).supports_effort, "{id} should support effort");
    }
    // gpt-4.1 is explicitly non-reasoning per docs ("Smartest non-reasoning model").
    assert!(!by_id("gpt-4.1").supports_effort);
}

#[test]
fn deepseek_reasoning_models_support_effort() {
    let p = CATALOG.iter().find(|p| p.id == "deepseek").unwrap();
    let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
    // Both V4 models support thinking (non-thinking + thinking modes per docs).
    for id in ["deepseek-v4-pro", "deepseek-v4-flash"] {
        assert!(by_id(id).supports_effort, "{id} should support effort");
    }
}

#[test]
fn grok_reasoning_models_support_effort() {
    let p = CATALOG.iter().find(|p| p.id == "grok").unwrap();
    let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
    assert!(by_id("grok-4.3").supports_effort);
    assert!(by_id("grok-4.20-0309-reasoning").supports_effort);
    assert!(by_id("grok-4.20-multi-agent-0309").supports_effort);
    assert!(!by_id("grok-4.20-0309-non-reasoning").supports_effort);
    assert!(!by_id("grok-build-0.1").supports_effort);
}

#[test]
fn gemini_api_reasoning_models_support_effort() {
    let p = CATALOG.iter().find(|p| p.id == "gemini-api").unwrap();
    let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
    // All Gemini 3.x + 2.5 Pro/Flash support Thinking per docs.
    for id in [
        "gemini-3.5-flash",
        "gemini-3.1-pro-preview",
        "gemini-3-flash-preview",
        "gemini-3.1-flash-lite",
        "gemini-2.5-pro",
        "gemini-2.5-flash",
    ] {
        assert!(by_id(id).supports_effort, "{id} should support effort");
    }
    // Flash-Lite 2.5 is the budget tier — no reasoning lever exposed.
    assert!(!by_id("gemini-2.5-flash-lite").supports_effort);
}

#[test]
fn kimi_api_models_support_effort() {
    let p = CATALOG.iter().find(|p| p.id == "kimi-api").unwrap();
    let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
    // Both kimi-k2.6 and kimi-k2.5 support thinking + non-thinking modes.
    assert!(by_id("kimi-k2.6").supports_effort);
    assert!(by_id("kimi-k2.5").supports_effort);
}

#[test]
fn perplexity_sonar_reasoning_supports_effort() {
    let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
    let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
    assert!(by_id("sonar-reasoning-pro").supports_effort);
    assert!(by_id("sonar-deep-research").supports_effort);
    assert!(!by_id("sonar").supports_effort);
    assert!(!by_id("sonar-pro").supports_effort);
}

#[test]
fn perplexity_agent_marketplace_inherits_effort_support() {
    let p = CATALOG.iter().find(|p| p.id == "perplexity").unwrap();
    let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
    // Verified against docs.perplexity.ai/docs/agent-api/models (2026-05-25).
    // Reasoning-capable Agent API entries:
    for id in [
        "anthropic/claude-opus-4-7",
        "anthropic/claude-opus-4-6",
        "anthropic/claude-opus-4-5",
        "anthropic/claude-sonnet-4-6",
        "anthropic/claude-sonnet-4-5",
        "openai/gpt-5.5",
        "openai/gpt-5.4",
        "openai/gpt-5.4-mini",
        "openai/gpt-5",
        "google/gemini-3.5-flash",
        "google/gemini-3.1-pro-preview",
        "xai/grok-4.3",
        "xai/grok-4.20-reasoning",
    ] {
        assert!(
            by_id(id).supports_effort,
            "{id} (Agent API) should support effort"
        );
    }
    // Non-reasoning Agent API entries:
    for id in [
        "anthropic/claude-haiku-4-5",
        "google/gemini-3.1-flash-lite",
        "google/gemini-3-flash-preview",
    ] {
        assert!(
            !by_id(id).supports_effort,
            "{id} (Agent API) should NOT support effort"
        );
    }
}

#[test]
fn nvidia_nim_reasoning_subset_supports_effort() {
    let p = CATALOG.iter().find(|p| p.id == "nvidia-nim").unwrap();
    let by_id = |id: &str| p.default_models.iter().find(|m| m.id == id).unwrap();
    // Verified against build.nvidia.com (2026-05-25).
    // Reasoning-capable NIM entries:
    for id in [
        "moonshotai/kimi-k2.6",
        "openai/gpt-oss-120b",
        "nvidia/nemotron-3-super-120b-a12b",
    ] {
        assert!(by_id(id).supports_effort, "{id} should support effort");
    }
    // Non-reasoning entries (Llama 4 Maverick / GLM / MiniMax / Mistral / OSS-20B) stay false.
    for id in [
        "meta/llama-4-maverick-17b-128e-instruct",
        "z-ai/glm-5.1",
        "minimaxai/minimax-m2.7",
        "mistralai/mistral-nemotron",
        "openai/gpt-oss-20b",
    ] {
        assert!(!by_id(id).supports_effort, "{id} should NOT support effort");
    }
    // Stale ids must not be present.
    let ids: Vec<&str> = p.default_models.iter().map(|m| m.id).collect();
    for gone in [
        "meta/llama-4-405b-instruct", // 404 on build.nvidia.com
        "meta/llama-4-70b-instruct",  // 404 on build.nvidia.com
        "qwen/qwen3.5-coder-480b",    // 404 on build.nvidia.com
    ] {
        assert!(
            !ids.contains(&gone),
            "stale NIM model still in catalog: {gone}"
        );
    }
}

/// Exhaustive verified-id allowlist across every Api-kind slice.
/// When you add or rename a model id, add it here AND update the research doc.
/// Fails fast in CI so stale/fabricated ids are caught before release.
#[test]
fn no_stale_model_ids() {
    #[rustfmt::skip]
        const KNOWN_GOOD: &[&str] = &[
            // ── OpenAI (developers.openai.com 2026-05-25) ──────────────────
            "gpt-5.5",
            "gpt-5.4",
            "gpt-5.4-mini",
            "gpt-5.4-nano",
            "gpt-5",
            "gpt-5-mini",
            "gpt-4.1",
            // ── Anthropic Claude API (platform.claude.com OpenAI-compat 2026-05-30) ──
            "claude-opus-5-5", // Claude API model list + fleetifydev/models fb580a2, 2026-11-21
            "claude-opus-4-8",
            "claude-sonnet-4-6",
            "claude-haiku-4-5",
            // ── DeepSeek (api-docs.deepseek.com 2026-05-25) ────────────────
            "deepseek-v4-pro",
            "deepseek-v4-flash",
            // ── xAI Grok (docs.x.ai + live /v1/models, 2026-06-19) ─────────
            "grok-4.3",
            "grok-4.20-0309-reasoning",
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-multi-agent-0309",
            "grok-build-0.1",
            // ── NVIDIA NIM (build.nvidia.com 2026-05-25) ───────────────────
            "deepseek-ai/deepseek-v4-pro",
            "deepseek-ai/deepseek-v4-flash",
            "moonshotai/kimi-k2.6",
            "openai/gpt-oss-120b",
            "openai/gpt-oss-20b",
            "nvidia/nemotron-3-super-120b-a12b",
            "meta/llama-4-maverick-17b-128e-instruct",
            "z-ai/glm-5.1",
            "minimaxai/minimax-m2.7",
            "mistralai/mistral-nemotron",
            // ── Kimi (platform.kimi.ai 2026-05-25) ────────────────────────
            "kimi-k2.6",
            "kimi-k2.5",
            // ── Gemini API (ai.google.dev 2026-05-25) ─────────────────────
            "gemini-3.5-flash",
            "gemini-3.1-pro-preview",
            "gemini-3-flash-preview",
            "gemini-3.1-flash-lite",
            "gemini-2.5-pro",
            "gemini-2.5-flash",
            "gemini-2.5-flash-lite",
            // ── Perplexity Sonar (docs.perplexity.ai 2026-05-25) ──────────
            "sonar",
            "sonar-pro",
            "sonar-reasoning-pro",
            "sonar-deep-research",
            // ── Perplexity Agent (docs.perplexity.ai/docs/agent-api 2026-05-25)
            "anthropic/claude-opus-4-7",
            "anthropic/claude-opus-4-6",
            "anthropic/claude-opus-4-5",
            "anthropic/claude-sonnet-4-6",
            "anthropic/claude-sonnet-4-5",
            "anthropic/claude-haiku-4-5",
            "openai/gpt-5.5",
            "openai/gpt-5.4",
            "openai/gpt-5.4-mini",
            "openai/gpt-5",
            "google/gemini-3.5-flash",
            "google/gemini-3.1-pro-preview",
            "google/gemini-3.1-flash-lite",
            "google/gemini-3-flash-preview",
            "xai/grok-4.3",
            "xai/grok-4.20-reasoning",
            // ── Cloudflare Workers AI (verified live against /ai/v1, 2026-06-01) ──
            "@cf/meta/llama-3.3-70b-instruct-fp8-fast",
            "@cf/meta/llama-4-scout-17b-16e-instruct",
            "@cf/openai/gpt-oss-120b",
            "@cf/openai/gpt-oss-20b",
            "@cf/qwen/qwen3-30b-a3b-fp8",
            "@cf/mistralai/mistral-small-3.1-24b-instruct",
            "@cf/nvidia/nemotron-3-120b-a12b",
            "@cf/moonshotai/kimi-k2.6",
            "@cf/zai-org/glm-4.7-flash",
            "@cf/google/gemma-4-26b-a4b-it",
            "@cf/ibm-granite/granite-4.0-h-micro",
            "@cf/deepseek-ai/deepseek-r1-distill-qwen-32b",
            "@cf/qwen/qwq-32b",
            "@cf/qwen/qwen2.5-coder-32b-instruct",
            "@cf/meta/llama-3.2-3b-instruct",
            "@cf/meta/llama-3.2-1b-instruct",
            "@cf/meta/llama-3.1-8b-instruct-fp8",
            "@cf/aisingapore/gemma-sea-lion-v4-27b-it",
        ];
    let catalog_ids: Vec<&str> = CATALOG
        .iter()
        .filter(|s| matches!(s.kind, ProviderKind::Api))
        // OpenRouter and Ollama Cloud are live aggregators: their real catalogs
        // are discovered at runtime (routers::providers::list_provider_models /
        // discover_ollama_cloud_models) and the static default_models are only a
        // loose pre-discovery fallback — so they're intentionally exempt from this
        // doc-pinned known-good check.
        .filter(|s| s.id != "openrouter" && s.id != "ollama-cloud")
        .flat_map(|s| s.default_models.iter().map(|m| m.id))
        .collect();
    for id in catalog_ids {
        assert!(
            KNOWN_GOOD.contains(&id),
            "catalog ships {id} but it's not in the verified known-good list — \
                 refresh research docs + this test together"
        );
    }
}

#[test]
fn agy_display_name_says_cli() {
    let p = CATALOG
        .iter()
        .find(|p| p.id == "antigravity-cli")
        .expect("agy in catalog");
    assert_eq!(
        p.display_name, "Antigravity CLI",
        "tile must say 'Antigravity CLI' so users can distinguish from the SDK sibling"
    );
}

#[test]
fn auth_indicator_config_file_serde() {
    let v = AuthIndicator::ConfigFile {
        env: "CODEX_HOME",
        env_subdir: "",
        home_dir: ".codex",
        file: "auth.json",
        field: Some("tokens"),
    };
    let j = serde_json::to_value(v).unwrap();
    assert_eq!(j["kind"], "config_file");
    assert_eq!(j["env"], "CODEX_HOME");
    assert_eq!(j["home_dir"], ".codex");
    assert_eq!(j["file"], "auth.json");
    assert_eq!(j["field"], "tokens");
}

/// Usage artifacts are not logins: a signed-out `claude -p` run creates
/// `projects/` and `sessions/`, and the old indicators read that as
/// "signed in".
#[test]
fn claude_indicators_are_credentials_not_usage_artifacts() {
    let c = CATALOG.iter().find(|p| p.id == "claude-code").unwrap();
    for ind in c.auth_indicators {
        if let AuthIndicator::HomeDir { path } = ind {
            panic!("claude-code must not treat {path} as a login");
        }
    }
    assert_eq!(c.login_hint, "claude auth login");
}

/// The Antigravity CLI's access token expires hourly and is refreshed, so
/// the indicators must not depend on an expiry date.
#[test]
fn agy_auth_reads_the_os_credential_store() {
    let a = CATALOG.iter().find(|p| p.id == "antigravity-cli").unwrap();
    assert!(a.auth_indicators.iter().any(|i| matches!(
        i,
        AuthIndicator::OsCredential {
            service: "gemini",
            user: "antigravity"
        }
    )));
}
