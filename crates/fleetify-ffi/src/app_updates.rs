//! The app's own updates: the bar that offers one, and their card in the settings.

use fleetify_host::updates::{Standing, Updates};
use tokio::sync::watch;

/// How the updates stand, in the words for them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppUpdatesLook {
    /// What the row to check for updates says.
    pub says: String,
    pub can_check: bool,
    /// An update can be put in now.
    pub is_ready: bool,
    /// What the bar says, unless the user put that version off.
    pub offer: Option<String>,
    /// Why the last update couldn't be put in.
    pub error: Option<String>,
    /// The update is in: the app is to quit, and the new version starts.
    pub is_leaving: bool,
}

impl From<&Standing> for AppUpdatesLook {
    fn from(now: &Standing) -> Self {
        let is_ready = now.ready().is_some();
        Self {
            says: now.line(),
            can_check: now.can_check(),
            is_ready,
            offer: now.offer(),
            error: now.error.clone().filter(|_| is_ready),
            is_leaving: now.is_leaving,
        }
    }
}

/// The app's updates, for as long as it runs.
#[derive(uniffi::Object)]
pub struct AppUpdates {
    updates: Updates,
    /// Held by whoever waits for the next change.
    next: tokio::sync::Mutex<watch::Receiver<Standing>>,
}

impl AppUpdates {
    pub(crate) fn new(updates: Updates) -> Self {
        Self {
            next: tokio::sync::Mutex::new(updates.standing()),
            updates,
        }
    }
}

#[uniffi::export]
impl AppUpdates {
    pub fn look(&self) -> AppUpdatesLook {
        (&*self.updates.standing().borrow()).into()
    }

    /// How they stand once that has changed. `None` once the core is gone. One
    /// caller at a time.
    pub async fn next(&self) -> Option<AppUpdatesLook> {
        let mut standing = self.next.lock().await;
        standing.changed().await.ok()?;
        let look = (&*standing.borrow_and_update()).into();
        Some(look)
    }

    /// Checks now, whether automatic updates are on or not.
    pub fn check(&self) {
        self.updates.check();
    }

    /// Puts the update in that is ready.
    pub fn restart(&self) {
        self.updates.restart();
    }

    /// Hides the bar until another version is ready.
    pub fn put_off(&self) {
        self.updates.put_off();
    }
}
