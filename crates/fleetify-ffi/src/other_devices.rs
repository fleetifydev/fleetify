//! The sessions on the account's other devices, which the sidebar lists.

use std::sync::{Arc, PoisonError};

use fleetify_viewmodel::observe::Subscription;
use fleetify_viewmodel::sessions::{SessionList, SessionListVm};
use fleetify_viewmodel::settings::devices::{found, OtherDevice};
use tokio::sync::{watch, Mutex, Notify};

use crate::core::Core;

#[derive(uniffi::Object)]
pub struct OtherDevicesUpdates {
    follows: Mutex<Follows>,
    told: std::sync::Mutex<Option<Vec<OtherDevice>>>,
    closed: Notify,
}

struct Follows {
    devices: watch::Receiver<Arc<Vec<OtherDevice>>>,
    /// The list has the search.
    sessions: SessionListVm,
    list: Subscription<SessionList>,
}

#[uniffi::export]
impl Core {
    pub fn other_devices(&self) -> Arc<OtherDevicesUpdates> {
        let sessions = self.view_models.sessions.clone();
        Arc::new(OtherDevicesUpdates {
            follows: Mutex::new(Follows {
                devices: {
                    let mut devices = self.other_devices.watch();
                    // The first answer comes at once.
                    devices.mark_changed();
                    devices
                },
                list: sessions.list().subscribe(),
                sessions,
            }),
            told: std::sync::Mutex::default(),
            closed: Notify::new(),
        })
    }

    /// Whether the place where they are listed shows. They are read only then.
    pub fn see_other_devices(&self, is_seen: bool) {
        self.other_devices.set_seen(is_seen);
    }

    /// Whether they are folded away.
    pub fn folds_other_devices(&self) -> bool {
        self.remembered.get().folds_other_devices
    }

    pub fn fold_other_devices(&self, folds: bool) {
        self.remembered
            .update(|state| state.folds_other_devices = folds);
    }
}

#[uniffi::export]
impl OtherDevicesUpdates {
    /// Those with sessions that the sidebar's search finds, once they are
    /// others. Nothing once this is closed. One caller at a time.
    pub async fn next(&self) -> Option<Vec<OtherDevice>> {
        let mut follows = self.follows.lock().await;
        let follows = &mut *follows;
        loop {
            let goes_on = tokio::select! {
                changed = follows.devices.changed() => changed.is_ok(),
                list = follows.list.next() => list.is_some(),
                () = self.closed.notified() => false,
            };
            if !goes_on {
                return None;
            }
            let search = &follows.sessions.list().snapshot().options.search;
            let now = found(&follows.devices.borrow_and_update(), search);
            let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
            if told.as_ref() != Some(&now) {
                *told = Some(now.clone());
                return Some(now);
            }
        }
    }

    pub fn close(&self) {
        self.closed.notify_one();
    }
}
