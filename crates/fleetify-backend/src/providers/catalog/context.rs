//! Context windows from the catalog's display labels.

use super::entries::CATALOG;

/// Parse a human context-window label ("1M", "200K", "128K", "256K") into a
/// token count. Returns None for an unparseable label.
pub fn parse_context_window(label: &str) -> Option<u32> {
    let s = label.trim();
    let (num, mult): (&str, u64) = if let Some(n) = s.strip_suffix(['M', 'm']) {
        (n, 1_000_000)
    } else if let Some(n) = s.strip_suffix(['K', 'k']) {
        (n, 1_000)
    } else {
        (s, 1)
    };
    let v: f64 = num.trim().parse().ok()?;
    if v < 0.0 {
        return None;
    }
    u32::try_from((v * mult as f64) as u64).ok()
}

/// Numeric context window (tokens) for a model id, resolved from the catalog's
/// display labels. The CLI providers carry empty `default_models`, but their
/// model ids match entries in the API providers' arrays, so a flat scan across
/// every provider's models resolves them. None when the id isn't cataloged.
pub fn context_window_tokens(model_id: &str) -> Option<u32> {
    CATALOG
        .iter()
        .flat_map(|p| p.default_models.iter())
        .find(|m| m.id == model_id)
        .and_then(|m| m.context_window)
        .and_then(parse_context_window)
}
