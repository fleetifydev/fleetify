//! Holds what was ported from the web UI of Fleetify 0.4.0 and earlier to that
//! UI's own answers, which are recorded in `tests/fixtures/` (docs/TESTING.md).

mod fleet;
mod sessions;

use serde::de::DeserializeOwned;
use serde_json::Value;

/// The recorded cases of `name`.
fn fixture<T: DeserializeOwned>(name: &str) -> Vec<T> {
    let file = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"))
}

/// Whether two numbers are the same, but for how they were rounded.
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// Whether two values are the same, their numbers but for rounding.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => near(a, b),
            _ => a == b,
        },
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| same(a, b)))
        }
        _ => a == b,
    }
}

/// Panics with what differs, when `got` isn't what the UI answered.
#[track_caller]
fn assert_same(got: &Value, ui: &Value, case: &str) {
    assert!(same(got, ui), "{case}\n  here: {got}\n  UI:   {ui}");
}
