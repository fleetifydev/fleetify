//! Model pricing table (USD per 1M tokens), from `app/utils/pricing.py`.
//! Lookups match exactly after removing known decorations (see `lookup`);
//! 0.0 when no row matches.

#[derive(Debug, Clone, Copy)]
struct Prices {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
}

/// Claude rows: Anthropic's first-party API prices (per 1M tokens) as of
/// 2026-11; a 5-minute cache write is 1.25× input. Re-check them when a
/// model is added.
const PRICING: &[(&str, Prices)] = &[
    (
        "claude-opus-5-5",
        Prices {
            input: 4.0,
            output: 20.0,
            cache_read: 0.2,
            cache_write: 5.0,
        },
    ),
    (
        "claude-sonnet-5-5",
        Prices {
            input: 2.0,
            output: 10.0,
            cache_read: 0.1,
            cache_write: 2.5,
        },
    ),
    (
        // Up to 100K-token prompts (longer ones are billed higher).
        "claude-haiku-5-5",
        Prices {
            input: 0.1,
            output: 0.5,
            cache_read: 0.01,
            cache_write: 0.125,
        },
    ),
    (
        "claude-opus-4-7",
        Prices {
            input: 5.0,
            output: 25.0,
            cache_read: 0.5,
            cache_write: 6.25,
        },
    ),
    (
        "claude-opus-4-6",
        Prices {
            input: 5.0,
            output: 25.0,
            cache_read: 0.5,
            cache_write: 6.25,
        },
    ),
    (
        "claude-sonnet-4-6",
        Prices {
            input: 3.0,
            output: 15.0,
            cache_read: 0.3,
            cache_write: 3.75,
        },
    ),
    (
        "claude-haiku-4-5",
        Prices {
            input: 1.0,
            output: 5.0,
            cache_read: 0.1,
            cache_write: 1.25,
        },
    ),
    (
        "gemini-2.5-pro",
        Prices {
            input: 1.25,
            output: 10.0,
            cache_read: 0.0,
            cache_write: 0.0,
        },
    ),
    (
        "gemini-2.5-flash",
        Prices {
            input: 0.15,
            output: 0.6,
            cache_read: 0.0,
            cache_write: 0.0,
        },
    ),
    (
        "gemini-3.1-pro-preview",
        Prices {
            input: 1.25,
            output: 10.0,
            cache_read: 0.0,
            cache_write: 0.0,
        },
    ),
    (
        "gemini-3-flash-preview",
        Prices {
            input: 0.15,
            output: 0.6,
            cache_read: 0.0,
            cache_write: 0.0,
        },
    ),
    (
        "gemini-3.1-flash-lite-preview",
        Prices {
            input: 0.05,
            output: 0.20,
            cache_read: 0.0,
            cache_write: 0.0,
        },
    ),
    (
        "gpt-4o",
        Prices {
            input: 2.5,
            output: 10.0,
            cache_read: 1.25,
            cache_write: 0.0,
        },
    ),
    (
        "o3",
        Prices {
            input: 10.0,
            output: 40.0,
            cache_read: 2.5,
            cache_write: 0.0,
        },
    ),
    (
        "o4-mini",
        Prices {
            input: 1.1,
            output: 4.4,
            cache_read: 0.275,
            cache_write: 0.0,
        },
    ),
    (
        "codex-mini",
        Prices {
            input: 1.5,
            output: 6.0,
            cache_read: 0.375,
            cache_write: 0.0,
        },
    ),
    (
        "gpt-5.2",
        Prices {
            input: 0.5,
            output: 2.0,
            cache_read: 0.05,
            cache_write: 0.0,
        },
    ),
    (
        "gpt-5.4",
        Prices {
            input: 3.0,
            output: 15.0,
            cache_read: 0.30,
            cache_write: 0.0,
        },
    ),
    (
        "gpt-5.5",
        Prices {
            input: 15.0,
            output: 75.0,
            cache_read: 1.50,
            cache_write: 0.0,
        },
    ),
    (
        "grok-4.3",
        Prices {
            input: 1.25,
            output: 2.5,
            cache_read: 0.2,
            cache_write: 0.0,
        },
    ),
    (
        "grok-4.20-0309-reasoning",
        Prices {
            input: 1.25,
            output: 2.5,
            cache_read: 0.2,
            cache_write: 0.0,
        },
    ),
    (
        "grok-4.20-0309-non-reasoning",
        Prices {
            input: 1.25,
            output: 2.5,
            cache_read: 0.2,
            cache_write: 0.0,
        },
    ),
    (
        "grok-4.20-multi-agent-0309",
        Prices {
            input: 1.25,
            output: 2.5,
            cache_read: 0.2,
            cache_write: 0.0,
        },
    ),
    (
        "grok-build-0.1",
        Prices {
            input: 1.0,
            output: 2.0,
            cache_read: 0.0,
            cache_write: 0.0,
        },
    ),
];

fn exact(model: &str) -> Option<Prices> {
    PRICING.iter().find(|(k, _)| *k == model).map(|(_, p)| *p)
}

/// The price row for `model`, matched exactly after removing decorations
/// that don't change the model: a `/meta-<kind>` label, a `provider/`
/// routing prefix, a trailing `-YYYYMMDD` snapshot date, and the alias
/// suffixes `-latest` / `-thinking`. A substring match used to bill
/// `gpt-5.4-mini` as `gpt-5.4`, `gpt-5` as `gpt-5.2`, and an empty model as
/// the first row; an unknown model now costs 0, as documented.
fn lookup(model: &str) -> Option<Prices> {
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    let base = model.split("/meta-").next().unwrap_or(model);
    let base = base.rsplit('/').next().unwrap_or(base);
    if let Some(p) = exact(base) {
        return Some(p);
    }
    let undated = match base.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => base,
    };
    if let Some(p) = exact(undated) {
        return Some(p);
    }
    ["-latest", "-thinking"]
        .iter()
        .find_map(|suffix| undated.strip_suffix(suffix).and_then(exact))
}

pub fn calculate_cost(
    model: &str,
    input_tokens: i64,
    output_tokens: i64,
    cache_read: i64,
    cache_write: i64,
) -> f64 {
    let Some(p) = lookup(model) else { return 0.0 };
    let cost = (input_tokens as f64 * p.input
        + output_tokens as f64 * p.output
        + cache_read as f64 * p.cache_read
        + cache_write as f64 * p.cache_write)
        / 1_000_000.0;
    (cost * 1_000_000.0).round() / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_pricing_matches_python_formula() {
        let c = calculate_cost("claude-opus-4-7", 1_000_000, 1_000_000, 0, 0);
        assert!((c - (5.0 + 25.0)).abs() < 1e-6, "got {c}");
    }

    /// Regression: compaction runs on Opus 5.5, which had no row (cost 0).
    #[test]
    fn the_current_claude_models_are_priced() {
        let opus = calculate_cost("claude-opus-5-5", 1_000_000, 1_000_000, 0, 0);
        assert!((opus - 24.0).abs() < 1e-6, "got {opus}");
        let meta = calculate_cost("claude-opus-5-5/meta-compactor", 1_000_000, 0, 0, 0);
        assert!((meta - 4.0).abs() < 1e-6, "got {meta}");
        let sonnet = calculate_cost("claude-sonnet-5-5", 0, 1_000_000, 0, 0);
        assert!((sonnet - 10.0).abs() < 1e-6, "got {sonnet}");
    }

    /// Regression: a substring match billed a model at another model's
    /// rate, and an empty model at the first row's.
    #[test]
    fn a_model_is_never_billed_at_another_models_rate() {
        assert_eq!(calculate_cost("", 1_000_000, 1_000_000, 0, 0), 0.0);
        assert_eq!(calculate_cost("gpt-5", 1_000_000, 0, 0, 0), 0.0);
        assert_eq!(calculate_cost("gpt-5.4-mini", 1_000_000, 0, 0, 0), 0.0);
        let routed = calculate_cost("openrouter/claude-sonnet-4-6", 1_000_000, 0, 0, 0);
        assert!((routed - 3.0).abs() < 1e-6, "got {routed}");
        let dated = calculate_cost("claude-haiku-4-5-20251001", 1_000_000, 0, 0, 0);
        assert!((dated - 1.0).abs() < 1e-6, "got {dated}");
    }

    #[test]
    fn unknown_model_returns_zero() {
        assert_eq!(calculate_cost("totally-unknown-model", 100, 100, 0, 0), 0.0);
    }

    #[test]
    fn partial_match_for_meta_variant() {
        // meta-cost suffix used by track_meta_call falls back to the
        // base model via the partial-match rule.
        let c = calculate_cost("claude-haiku-4-5/meta-enricher", 1_000_000, 0, 0, 0);
        assert!(
            (c - 1.0).abs() < 1e-6,
            "expected 1.0 for haiku base, got {c}"
        );
    }

    #[test]
    fn gpt_4o_with_cache_read() {
        let c = calculate_cost("gpt-4o", 0, 0, 1_000_000, 0);
        assert!((c - 1.25).abs() < 1e-6, "got {c}");
    }

    #[test]
    fn grok_pricing_is_set() {
        // grok-4.3: 1M in + 1M out = $1.25 + $2.50.
        let c = calculate_cost("grok-4.3", 1_000_000, 1_000_000, 0, 0);
        assert!((c - (1.25 + 2.5)).abs() < 1e-6, "got {c}");
        // cached input billed at $0.20 / 1M.
        let cr = calculate_cost("grok-4.3", 0, 0, 1_000_000, 0);
        assert!((cr - 0.2).abs() < 1e-6, "got {cr}");
        // grok-build-0.1 coding rates: $1.00 in / $2.00 out.
        let b = calculate_cost("grok-build-0.1", 1_000_000, 1_000_000, 0, 0);
        assert!((b - (1.0 + 2.0)).abs() < 1e-6, "got {b}");
        // an alias variant prices as its base model.
        let alias = calculate_cost("grok-4.3-latest", 1_000_000, 0, 0, 0);
        assert!((alias - 1.25).abs() < 1e-6, "got {alias}");
    }
}
