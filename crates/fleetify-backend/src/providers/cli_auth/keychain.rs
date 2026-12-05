//! The OS credential store, asked only whether an item exists: the
//! secret is never read, so this never prompts.

#[cfg(test)]
thread_local! {
    /// Test seam: the `(service, user)` pairs tests pretend are stored.
    pub(super) static TEST_OS_CREDENTIALS: std::cell::RefCell<Option<Vec<(String, String)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Is an item stored under (`service`, `user`) in the OS credential store,
/// in the layout go-keyring writes? The secret is never read, so this never
/// prompts.
pub(super) fn os_credential_exists(service: &str, user: &str) -> bool {
    #[cfg(test)]
    {
        if let Some(found) = TEST_OS_CREDENTIALS.with(|t| {
            t.borrow()
                .as_ref()
                .map(|v| v.iter().any(|(s, u)| s == service && u == user))
        }) {
            return found;
        }
    }
    os_credential_exists_impl(service, user)
}

/// Linux: a Secret Service search on go-keyring's attributes. keyring-rs's
/// `Entry` adds a `target` attribute go-keyring doesn't write, so its
/// lookup would miss the item. Locked items count; nothing is unlocked.
#[cfg(target_os = "linux")]
pub(super) fn os_credential_exists_impl(service: &str, user: &str) -> bool {
    use dbus_secret_service::{EncryptionType, SecretService};
    use std::collections::HashMap;
    let Ok(ss) = SecretService::connect(EncryptionType::Plain) else {
        return false;
    };
    let attrs = HashMap::from([("service", service), ("username", user)]);
    ss.search_items(attrs)
        .map(|r| !r.unlocked.is_empty() || !r.locked.is_empty())
        .unwrap_or(false)
}

/// macOS: go-keyring drives `/usr/bin/security`; asking it for the item's
/// attributes (no `-w`) never shows a keychain prompt.
#[cfg(target_os = "macos")]
pub(super) fn os_credential_exists_impl(service: &str, user: &str) -> bool {
    fleetify_core::process::command("/usr/bin/security")
        .args(["find-generic-password", "-s", service, "-a", user])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Windows: go-keyring stores a generic credential targeted `service:user`.
#[cfg(windows)]
pub(super) fn os_credential_exists_impl(service: &str, user: &str) -> bool {
    use keyring::credential::CredentialApi;
    let target = format!("{service}:{user}");
    let Ok(cred) = keyring::windows::WinCredential::new_with_target(Some(&target), service, user)
    else {
        return false;
    };
    matches!(
        cred.get_secret(),
        Ok(_) | Err(keyring::Error::BadEncoding(_))
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn os_credential_exists_impl(_service: &str, _user: &str) -> bool {
    false
}
