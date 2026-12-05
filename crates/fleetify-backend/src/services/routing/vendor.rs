//! Vendor and model names across providers and routers: which maker a
//! model belongs to, the names OpenRouter and Not Diamond use, and the
//! form two ids are compared in.

/// Whether `tool` is an HTTP provider, whose calls a gateway may take; a CLI
/// agent calls its own service.
pub fn is_http_provider(tool: &str) -> bool {
    crate::providers::CATALOG
        .iter()
        .any(|p| p.id == tool && p.kind != crate::providers::ProviderKind::Cli)
}

/// A vendor name as another router writes it, in OpenRouter's names
/// (`xai` → `x-ai`, `mistral` → `mistralai`).
pub fn canonical_vendor(vendor: &str) -> String {
    match vendor.to_ascii_lowercase().as_str() {
        "xai" | "grok" => "x-ai".to_string(),
        "mistral" => "mistralai".to_string(),
        "moonshot" => "moonshotai".to_string(),
        "meta" => "meta-llama".to_string(),
        "zai" | "zhipu" => "z-ai".to_string(),
        "alibaba" => "qwen".to_string(),
        "google-ai-studio" | "vertex" | "gemini" => "google".to_string(),
        other => other.to_string(),
    }
}

/// The maker of `model`, as OpenRouter names it.
pub fn vendor_of(provider: &str, model: &str) -> String {
    if let Some((vendor, _)) = model.split_once('/') {
        return canonical_vendor(vendor);
    }
    let m = model.to_ascii_lowercase();
    let by_name = [
        ("claude", "anthropic"),
        ("gpt", "openai"),
        ("codex", "openai"),
        ("o1", "openai"),
        ("o3", "openai"),
        ("o4", "openai"),
        ("gemini", "google"),
        ("gemma", "google"),
        ("grok", "x-ai"),
        ("kimi", "moonshotai"),
        ("moonshot", "moonshotai"),
        ("deepseek", "deepseek"),
        ("mistral", "mistralai"),
        ("devstral", "mistralai"),
        ("codestral", "mistralai"),
        ("magistral", "mistralai"),
        ("qwen", "qwen"),
        ("glm", "z-ai"),
        ("llama", "meta-llama"),
    ];
    if let Some((_, vendor)) = by_name.iter().find(|(prefix, _)| m.starts_with(prefix)) {
        return (*vendor).to_string();
    }
    match provider {
        "anthropic" | "claude-code" => "anthropic",
        "openai" | "codex-cli" => "openai",
        "gemini-api" | "antigravity-cli" | "antigravity-sdk" => "google",
        "grok" => "x-ai",
        "kimi-api" | "kimi-code" => "moonshotai",
        "deepseek" => "deepseek",
        "mistral" => "mistralai",
        other => other,
    }
    .to_string()
}

/// `claude-sonnet-4-6` → `claude-sonnet-4.6`: the last two numbers of a
/// version joined by a dot, as Not Diamond's catalog writes them.
pub fn dotted_version(model: &str) -> String {
    let parts: Vec<&str> = model.split('-').collect();
    let n = parts.len();
    if n >= 3
        && parts[n - 1].chars().all(|c| c.is_ascii_digit())
        && parts[n - 2].chars().all(|c| c.is_ascii_digit())
        && parts[n - 1].len() <= 2
    {
        return format!("{}.{}", parts[..n - 1].join("-"), parts[n - 1]);
    }
    model.to_string()
}

/// A model id compared across providers: lowercase, no vendor, dots as
/// dashes (`anthropic/claude-sonnet-4.6` and `claude-sonnet-4-6` meet).
pub fn norm(model: &str) -> String {
    model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase()
        .replace('.', "-")
}

#[cfg(test)]
mod tests;
