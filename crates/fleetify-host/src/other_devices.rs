//! The sessions that are open on the account's other installs
//! (`layout/other-devices-section.tsx`), read again and again while the user can
//! see them.

use std::sync::Arc;
use std::time::Duration;

use fleetify_desktop::account_devices;
use fleetify_viewmodel::settings::devices::{others, OtherDevice};
use tokio::runtime::Handle;
use tokio::sync::watch;

const REFRESH: Duration = Duration::from_secs(30);

pub struct OtherDevices {
    now: watch::Receiver<Arc<Vec<OtherDevice>>>,
    is_seen: watch::Sender<bool>,
}

impl OtherDevices {
    pub fn new(runtime: &Handle) -> Self {
        let (tell, now) = watch::channel(Arc::default());
        let (is_seen, seen) = watch::channel(false);
        // It ends with this.
        runtime.spawn(follow(seen, tell));
        Self { now, is_seen }
    }

    /// Whether the place where they are listed shows.
    pub fn set_seen(&self, is_seen: bool) {
        self.is_seen
            .send_if_modified(|had| std::mem::replace(had, is_seen) != is_seen);
    }

    pub fn watch(&self) -> watch::Receiver<Arc<Vec<OtherDevice>>> {
        self.now.clone()
    }
}

async fn follow(mut seen: watch::Receiver<bool>, tell: watch::Sender<Arc<Vec<OtherDevice>>>) {
    loop {
        if seen.wait_for(|is_seen| *is_seen).await.is_err() {
            return;
        }
        if let Some(devices) = others(&account_devices::list().await) {
            tell.send_if_modified(|had| {
                let is_new = **had != devices;
                if is_new {
                    *had = Arc::new(devices);
                }
                is_new
            });
        }
        // Once it shows again, it is asked at once.
        let hidden = seen.wait_for(|is_seen| !is_seen);
        if let Ok(Err(_)) = tokio::time::timeout(REFRESH, hidden).await {
            return;
        }
    }
}
