//! OS keychain entries named `<prefix><id>`, one per service and account.
//!
//! The router and provider secrets share this shape and differ only in the
//! prefix (`routers_link`, `providers_link`), so a key saved for one never
//! lands on the other's entry with the same id.

use keyring::Entry;

/// Secrets kept under services named `<prefix><id>`.
pub struct SecretStore {
    prefix: &'static str,
}

impl SecretStore {
    pub const fn new(prefix: &'static str) -> Self {
        Self { prefix }
    }

    /// The keychain entry for `id` under `account`.
    pub fn entry(&self, id: &str, account: &str) -> Result<Entry, String> {
        Entry::new(&format!("{}{id}", self.prefix), account).map_err(|e| e.to_string())
    }

    /// Saves `secret` for `id` under `account`.
    pub fn store(&self, id: &str, account: &str, secret: &str) -> Result<(), String> {
        set(&self.entry(id, account)?, secret)
    }

    /// The secret saved for `id` under `account`; `Ok(None)` when there is
    /// none, told apart from a keychain error.
    pub fn read(&self, id: &str, account: &str) -> Result<Option<String>, String> {
        match self.entry(id, account)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Removes the secret saved for `id` under `account`. Nothing saved
    /// counts as removed.
    pub fn delete(&self, id: &str, account: &str) -> Result<(), String> {
        remove(&self.entry(id, account)?)
    }
}

/// Saves `secret` in `entry`.
pub fn set(entry: &Entry, secret: &str) -> Result<(), String> {
    entry.set_password(secret).map_err(|e| e.to_string())
}

/// Removes what `entry` holds. Nothing saved counts as removed.
pub fn remove(entry: &Entry) -> Result<(), String> {
    match entry.delete_credential() {
        Ok(_) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
