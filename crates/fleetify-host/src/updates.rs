//! The app's updates, as its banner and the Updates card in the settings show
//! them (`layout/update-ready-banner.tsx`, `settings/general/updates-card.tsx`,
//! `stores/update-store.ts`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use fleetify_desktop::updater::package::Next;
use fleetify_desktop::updater::release::{self, Channel};
use fleetify_desktop::updater::{Source, UpdateStatus, Updater};
use tokio::runtime::Handle;
use tokio::sync::watch;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const RESTART: &str = "Restart to update";
pub const CHECK: &str = "Check now";
pub const LATER: &str = "Later";

/// Where the app's updates come from.
#[derive(Clone, Default)]
pub enum UpdatesFrom {
    /// Nowhere: a build of one's own, or an app that something else updates.
    #[default]
    Nowhere,
    /// The releases of a channel, for an app that was installed from one.
    Releases(Channel),
    Other(Arc<dyn Source>),
}

/// How the updates stand.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    pub status: UpdateStatus,
    /// Why the last update couldn't be put in.
    pub error: Option<String>,
    /// The version that the user put off with Later.
    put_off: Option<String>,
    /// The update is in: the app is to quit, and the new version starts.
    pub is_leaving: bool,
}

impl Standing {
    /// What the row to check for updates says.
    pub fn line(&self) -> String {
        match &self.status {
            UpdateStatus::Disabled => "Updates are off in development builds.".to_owned(),
            UpdateStatus::Idle => format!("Current: v{VERSION}"),
            UpdateStatus::Checking => "Checking…".to_owned(),
            UpdateStatus::UpToDate => format!("v{VERSION} is the latest version."),
            UpdateStatus::Downloading {
                version,
                downloaded,
                total,
            } => match total.filter(|total| *total > 0) {
                None => format!("Downloading v{version}…"),
                Some(total) => {
                    let share = (downloaded.saturating_mul(100) / total).min(100);
                    format!("Downloading v{version}… {share}%")
                }
            },
            UpdateStatus::Ready { version } => format!("v{version} is ready."),
            UpdateStatus::Installing { version } => format!("Installing v{version}…"),
            UpdateStatus::Failed { message } => message.clone(),
        }
    }

    pub fn can_check(&self) -> bool {
        matches!(
            self.status,
            UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::Failed { .. }
        )
    }

    /// The version that can be put in now.
    pub fn ready(&self) -> Option<&str> {
        match &self.status {
            UpdateStatus::Ready { version } => Some(version),
            _ => None,
        }
    }

    /// What the banner says, unless the user put that version off.
    pub fn offer(&self) -> Option<String> {
        let version = self.ready()?;
        let is_put_off = self.put_off.as_deref() == Some(version);
        (!is_put_off).then(|| format!("Fleetify {version} is ready to install."))
    }
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Updates {
    updater: Arc<Updater>,
    runtime: Handle,
    standing: watch::Sender<Standing>,
    next: Arc<Mutex<Option<Next>>>,
}

impl Updates {
    /// Checks from now on, as the settings in `data_dir` have it.
    pub(crate) fn start(from: UpdatesFrom, data_dir: Option<PathBuf>, runtime: &Handle) -> Self {
        let updater = Updater::new(match from {
            UpdatesFrom::Nowhere => None,
            UpdatesFrom::Releases(channel) => release::source(channel, VERSION),
            UpdatesFrom::Other(source) => Some(source),
        });
        let mut status = updater.status();
        let standing = watch::Sender::new(Standing {
            status: status.borrow_and_update().clone(),
            error: None,
            put_off: None,
            is_leaving: false,
        });
        let told = standing.clone();
        runtime.spawn(async move {
            while status.changed().await.is_ok() {
                let status = status.borrow_and_update().clone();
                told.send_modify(|now| {
                    // A new check: the last try is over.
                    if status == UpdateStatus::Checking {
                        now.error = None;
                    }
                    now.status = status;
                });
            }
        });
        runtime.spawn(updater.clone().run(data_dir));
        Self {
            updater,
            runtime: runtime.clone(),
            standing,
            next: Arc::default(),
        }
    }

    pub fn standing(&self) -> watch::Receiver<Standing> {
        self.standing.subscribe()
    }

    /// Checks now, whether automatic updates are on or not.
    pub fn check(&self) {
        let updater = self.updater.clone();
        self.runtime.spawn(async move { updater.check().await });
    }

    /// Puts the update in that is ready. [`Standing::is_leaving`] says once it
    /// is.
    pub fn restart(&self) {
        let begins = self.standing.send_if_modified(|now| {
            // A second click finds it installing.
            let Some(version) = now.ready().map(str::to_owned) else {
                return false;
            };
            now.status = UpdateStatus::Installing { version };
            now.error = None;
            true
        });
        if !begins {
            return;
        }
        let this = self.clone();
        self.runtime.spawn(async move {
            match this.updater.install().await {
                Ok(next) => {
                    *this.next.lock().unwrap_or_else(PoisonError::into_inner) = Some(next);
                    this.standing.send_modify(|now| now.is_leaving = true);
                }
                Err(why) => this.standing.send_modify(|now| now.error = Some(why)),
            }
        });
    }

    /// Hides the banner until another version is ready.
    pub fn put_off(&self) {
        self.standing.send_modify(|now| {
            now.put_off = now.ready().map(str::to_owned);
        });
    }

    /// Starts the new version, as the last thing this process does.
    pub(crate) fn go_on(&self) {
        let next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(next) = next.clone() {
            next.start();
        }
    }
}
