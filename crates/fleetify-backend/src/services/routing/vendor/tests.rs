//! The vendor and model-name helpers, pinned when they moved out of Auto
//! routing (they hold no routing logic).

use super::*;

#[test]
fn canonical_vendor_uses_openrouter_names() {
    for (given, want) in [
        ("xai", "x-ai"),
        ("Grok", "x-ai"),
        ("mistral", "mistralai"),
        ("moonshot", "moonshotai"),
        ("meta", "meta-llama"),
        ("zai", "z-ai"),
        ("zhipu", "z-ai"),
        ("alibaba", "qwen"),
        ("google-ai-studio", "google"),
        ("vertex", "google"),
        ("gemini", "google"),
        ("Anthropic", "anthropic"),
        ("deepseek", "deepseek"),
    ] {
        assert_eq!(canonical_vendor(given), want, "{given}");
    }
}

#[test]
fn vendor_of_reads_the_prefix_then_the_name_then_the_provider() {
    for (provider, model, want) in [
        ("openrouter", "xai/grok-4", "x-ai"),
        ("openrouter", "anthropic/claude-sonnet-4.6", "anthropic"),
        ("requesty", "Mistral/devstral", "mistralai"),
        ("openrouter", "claude-opus-4-1", "anthropic"),
        ("x", "GPT-5", "openai"),
        ("x", "codex-mini", "openai"),
        ("x", "o3-pro", "openai"),
        ("x", "gemma-3", "google"),
        ("x", "kimi-k2", "moonshotai"),
        ("x", "codestral-latest", "mistralai"),
        ("x", "glm-4.6", "z-ai"),
        ("x", "llama-4", "meta-llama"),
        ("x", "qwen3-coder", "qwen"),
        ("claude-code", "sonnet", "anthropic"),
        ("codex-cli", "default", "openai"),
        ("antigravity-cli", "auto", "google"),
        ("antigravity-sdk", "auto", "google"),
        ("gemini-api", "auto", "google"),
        ("grok", "auto", "x-ai"),
        ("kimi-code", "auto", "moonshotai"),
        ("kimi-api", "auto", "moonshotai"),
        ("deepseek", "chat", "deepseek"),
        ("mistral", "large", "mistralai"),
        ("cursor-cli", "auto", "cursor-cli"),
    ] {
        assert_eq!(vendor_of(provider, model), want, "{provider} {model}");
    }
}

#[test]
fn dotted_version_joins_the_last_two_numbers() {
    assert_eq!(dotted_version("claude-sonnet-4-6"), "claude-sonnet-4.6");
    assert_eq!(dotted_version("claude-opus-4-10"), "claude-opus-4.10");
    assert_eq!(dotted_version("claude-3-5-sonnet"), "claude-3-5-sonnet");
    assert_eq!(dotted_version("claude-sonnet-4-123"), "claude-sonnet-4-123");
    assert_eq!(dotted_version("gpt-5"), "gpt-5");
    assert_eq!(dotted_version("4-6"), "4-6");
}

#[test]
fn norm_drops_the_vendor_and_lowercases_with_dashes() {
    assert_eq!(norm("anthropic/claude-sonnet-4.6"), "claude-sonnet-4-6");
    assert_eq!(norm("claude-sonnet-4-6"), "claude-sonnet-4-6");
    assert_eq!(norm("X-AI/Grok-4.1-Fast"), "grok-4-1-fast");
    assert_eq!(norm("a/b/c.d"), "c-d");
}

#[test]
fn is_http_provider_is_false_for_a_cli_agent_and_an_unknown_id() {
    assert!(!is_http_provider("claude-code"));
    assert!(!is_http_provider("codex-cli"));
    assert!(!is_http_provider("no-such-provider"));
    assert!(crate::providers::CATALOG
        .iter()
        .filter(|p| p.kind != crate::providers::ProviderKind::Cli)
        .all(|p| is_http_provider(p.id)));
}
