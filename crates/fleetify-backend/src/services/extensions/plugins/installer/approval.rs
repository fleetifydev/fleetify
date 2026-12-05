//! What the user approved before an install or update, checked against
//! what the clone actually ships.

use super::*;

/// What the user approved for an install or update. Every field is
/// optional, so a request without them behaves as before, minus the
/// inventory check against the cloned manifest's own counts.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Approval {
    /// The version the user was shown; the clone must hold it.
    #[serde(default)]
    pub expected_version: Option<String>,
    /// The component counts the user was shown (the catalog's). Without
    /// them, the cloned manifest's own counts are used.
    #[serde(default)]
    pub expected_declares: Option<Declares>,
    /// The fingerprint of a real inventory the user confirmed although it
    /// exceeds the declared counts (`InventoryReview::fingerprint`).
    #[serde(default)]
    pub confirm_inventory: Option<String>,
    /// The user asked for this themselves. Without it an update counts as
    /// one nobody is watching (the launch sweep, or a request that doesn't
    /// say), and one that adds or changes a piece that runs code waits.
    #[serde(default)]
    pub attended: bool,
}

/// A real inventory beyond the declared counts, for the user to confirm.
#[derive(Debug, Clone, Serialize)]
pub struct InventoryReview {
    pub inventory: inventory::Inventory,
    pub excess: Vec<inventory::Excess>,
    pub fingerprint: String,
}

pub(super) fn describe_excess(excess: &[inventory::Excess]) -> String {
    excess
        .iter()
        .map(|e| {
            format!(
                "{} {} where {} declared",
                e.found,
                e.kind.replace('_', " "),
                e.declared
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Check what the plugin at `root` would install against what the user
/// was shown, and return its inventory.
pub(super) fn check_approval(
    m: &PluginManifest,
    root: &std::path::Path,
    approval: &Approval,
) -> Result<inventory::Inventory, InstallError> {
    if let Some(expected) = approval.expected_version.as_deref() {
        if expected != m.version {
            return Err(InstallError::VersionMismatch {
                expected: expected.to_string(),
                found: m.version.clone(),
            });
        }
    }
    let inv = inventory::read(root)?;
    let declared = approval.expected_declares.as_ref().unwrap_or(&m.declares);
    let excess = inventory::excess(&inv, declared);
    let fingerprint = inv.fingerprint();
    if !excess.is_empty() && approval.confirm_inventory.as_deref() != Some(fingerprint.as_str()) {
        return Err(InstallError::NeedsConfirmation(Box::new(InventoryReview {
            inventory: inv,
            excess,
            fingerprint,
        })));
    }
    Ok(inv)
}
