//! Model prices (USD per 1M tokens). The models catalog (fleetifydev/models)
//! is the source: each model there carries its `cost`. Prices come from the
//! snapshot embedded at build time, replaced by the live catalog as each
//! provider's lineup is fetched (`record_catalog`). The table below is only
//! the fallback for a model the catalog doesn't list. Lookups match exactly
//! after removing known decorations (see `lookup`); 0.0 when nothing does.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use serde_json::Value;

#[derive(Debug, Clone, Copy)]
struct Prices {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
}

/// Fallback for models the catalog doesn't list. Claude rows: Anthropic's
/// first-party API prices as of 2026-11 (a 5-minute cache write is 1.25×
/// input).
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

/// A catalog price, with where it came from: when one model id appears
/// under several providers, a first-party API provider's price wins over an
/// agent's or aggregator's, and only the same provider replaces its own.
struct CatalogPrice {
    first_party: bool,
    provider: String,
    prices: Prices,
}

/// Model id or alias → its catalog price.
fn catalog() -> &'static RwLock<HashMap<String, CatalogPrice>> {
    static CATALOG: OnceLock<RwLock<HashMap<String, CatalogPrice>>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut map = HashMap::new();
        if let Some(providers) = crate::providers::catalog_snapshot::snapshot_providers() {
            for (id, provider) in providers {
                let first_party = provider.get("kind").and_then(Value::as_str) == Some("api");
                if let Some(models) = provider.get("models").and_then(Value::as_array) {
                    insert_catalog_models(&mut map, id, first_party, models);
                }
            }
        }
        RwLock::new(map)
    })
}

fn prices_from_cost(cost: &Value) -> Option<Prices> {
    let field = |k: &str| cost.get(k).and_then(Value::as_f64);
    Some(Prices {
        input: field("input")?,
        output: field("output")?,
        cache_read: field("cache_read").unwrap_or(0.0),
        cache_write: field("cache_write").unwrap_or(0.0),
    })
}

fn insert_catalog_models(
    map: &mut HashMap<String, CatalogPrice>,
    provider: &str,
    first_party: bool,
    models: &[Value],
) {
    for model in models {
        let Some(id) = model.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(prices) = model.get("cost").and_then(prices_from_cost) else {
            continue;
        };

        let aliases = model
            .get("aliases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        for key in std::iter::once(id).chain(aliases) {
            match map.get(key) {
                Some(held) if held.provider != provider && (held.first_party || !first_party) => {}
                _ => {
                    map.insert(
                        key.to_string(),
                        CatalogPrice {
                            first_party,
                            provider: provider.to_string(),
                            prices,
                        },
                    );
                }
            }
        }
    }
}

/// Take the prices from a live catalog payload for `provider_id` (the
/// serving API's `{models}` or the CDN file's `{provider: {models}}`), so
/// costs follow the catalog without waiting for an app release.
pub fn record_catalog(provider_id: &str, body: &Value) {
    let Some(models) = body
        .get("models")
        .or_else(|| body.get("provider").and_then(|p| p.get("models")))
        .and_then(Value::as_array)
    else {
        return;
    };
    let first_party = crate::providers::catalog_snapshot::snapshot_providers()
        .and_then(|p| p.get(provider_id))
        .and_then(|p| p.get("kind"))
        .and_then(Value::as_str)
        == Some("api");
    if let Ok(mut map) = catalog().write() {
        insert_catalog_models(&mut map, provider_id, first_party, models);
    }
}

fn catalog_price(model: &str) -> Option<Prices> {
    catalog().read().ok()?.get(model).map(|c| c.prices)
}

/// The price for one candidate name: the catalog's, else the fallback table's.
fn price_of(name: &str) -> Option<Prices> {
    catalog_price(name).or_else(|| exact(name))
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
    let unlabelled = model.split("/meta-").next().unwrap_or(model);
    if let Some(p) = price_of(unlabelled) {
        return Some(p);
    }
    let base = unlabelled.rsplit('/').next().unwrap_or(unlabelled);
    if let Some(p) = price_of(base) {
        return Some(p);
    }
    let undated = match base.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => base,
    };
    if let Some(p) = price_of(undated) {
        return Some(p);
    }
    ["-latest", "-thinking"]
        .iter()
        .find_map(|suffix| undated.strip_suffix(suffix).and_then(price_of))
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
        // Each at its own catalog price, not at gpt-5.2's or gpt-5.4's.
        let gpt5 = calculate_cost("gpt-5", 1_000_000, 0, 0, 0);
        assert!((gpt5 - 1.25).abs() < 1e-6, "got {gpt5}");
        let mini = calculate_cost("gpt-5.4-mini", 1_000_000, 0, 0, 0);
        assert!((mini - 0.75).abs() < 1e-6, "got {mini}");
        assert_eq!(
            calculate_cost("no-such-model-anywhere", 1_000_000, 0, 0, 0),
            0.0
        );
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

    /// Prices come from the models catalog: a model the fallback table
    /// never listed is priced from the embedded snapshot.
    #[test]
    fn a_model_only_the_catalog_lists_is_priced_from_it() {
        let c = calculate_cost("gpt-5.4-mini", 1_000_000, 1_000_000, 0, 0);
        assert!((c - (0.75 + 4.5)).abs() < 1e-6, "got {c}");
    }

    #[test]
    fn a_first_party_price_wins_over_an_agents_for_the_same_id() {
        let mut map = HashMap::new();
        let agent = serde_json::json!([{"id": "m", "cost": {"input": 1.0, "output": 2.0}}]);
        let api = serde_json::json!([{"id": "m", "cost": {"input": 3.0, "output": 4.0}}]);
        insert_catalog_models(&mut map, "some-cli", false, agent.as_array().unwrap());
        insert_catalog_models(&mut map, "some-api", true, api.as_array().unwrap());
        assert!((map["m"].prices.input - 3.0).abs() < 1e-9);
        // An agent listed later doesn't replace it either.
        insert_catalog_models(&mut map, "other-cli", false, agent.as_array().unwrap());
        assert!((map["m"].prices.input - 3.0).abs() < 1e-9);
    }

    #[test]
    fn the_live_catalog_replaces_the_snapshots_price() {
        let body = serde_json::json!({"models": [
            {"id": "pricing-test-model", "aliases": ["pricing-test-alias"],
             "cost": {"input": 7.0, "output": 9.0}}
        ]});
        record_catalog("pricing-test-provider", &body);
        let c = calculate_cost("pricing-test-alias", 1_000_000, 0, 0, 0);
        assert!((c - 7.0).abs() < 1e-6, "got {c}");
        let body = serde_json::json!({"models": [
            {"id": "pricing-test-model", "cost": {"input": 8.0, "output": 9.0}}
        ]});
        record_catalog("pricing-test-provider", &body);
        let c = calculate_cost("pricing-test-model", 1_000_000, 0, 0, 0);
        assert!((c - 8.0).abs() < 1e-6, "got {c}");
    }
}
