//! Runs the updates of an app that has no updater of its own framework: it
//! checks on time, downloads, keeps what is ready and puts it in once the user
//! says so. Where an update comes from, and how it gets in, is a [`Source`]'s.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::watch;

use super::package::Next;
use super::{
    auto_updates_enabled, why_unfit, Throttle, UpdateStatus, UpdaterState, CHECK_FAILED,
    CHECK_INTERVAL, DOWNLOAD_FAILED, FIRST_CHECK_DELAY, INSTALL_FAILED,
};
use crate::config::load_config_from;

/// The target of the log lines, as in the Tauri app.
const LOG_TARGET: &str = "fleetify.updater";

/// A newer version, and where to get it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub version: String,
    pub url: url::Url,
    /// Of the file at `url`, as the release has it.
    pub signature: String,
}

/// Hears how many bytes are there, and of how many if that is known.
pub type Progress = Box<dyn FnMut(u64, Option<u64>) + Send>;

pub(super) type Answer<'a, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 'a>>;

/// Where updates come from, and how one is put in.
pub trait Source: Send + Sync + 'static {
    /// A version newer than this one, if there is one.
    fn find(&self) -> Answer<'_, Option<Found>>;

    /// Its file. It returns only what it has verified.
    fn download<'a>(&'a self, found: &'a Found, progress: Progress) -> Answer<'a, Vec<u8>>;

    /// Puts it in place, and says what to start as this process ends. It may
    /// wait for the user, so it blocks. The running app stays usable when it
    /// fails.
    fn install(&self, found: &Found, file: &[u8]) -> anyhow::Result<Next>;
}

/// The app's updates. Without a [`Source`] they are off for good.
pub struct Updater {
    state: UpdaterState<(Found, Vec<u8>)>,
    source: Option<Arc<dyn Source>>,
    status: watch::Sender<UpdateStatus>,
}

impl Updater {
    pub fn new(source: Option<Arc<dyn Source>>) -> Arc<Self> {
        let state = UpdaterState::new(source.is_some());
        Arc::new(Self {
            status: watch::Sender::new(state.status()),
            state,
            source,
        })
    }

    /// The status, and each change of it.
    pub fn status(&self) -> watch::Receiver<UpdateStatus> {
        self.status.subscribe()
    }

    /// Checks shortly after the start and then every few hours, each time only
    /// while the settings in `data_dir` have automatic updates on. It ends only
    /// if there is nothing to check.
    pub async fn run(self: Arc<Self>, data_dir: Option<PathBuf>) {
        if self.source.is_none() {
            return;
        }
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        loop {
            let config = data_dir.as_deref().map(load_config_from);
            if config.as_ref().is_none_or(auto_updates_enabled) {
                self.check().await;
            }
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    }

    /// Checks now, and downloads what is newer. Does nothing while a check can't
    /// start ([`UpdaterState::try_begin_check`]).
    pub async fn check(self: &Arc<Self>) {
        let Some(source) = self.source.clone() else {
            return;
        };
        if !self.state.try_begin_check() {
            return;
        }
        self.tell(UpdateStatus::Checking);
        // Whoever asked may be gone before the answer is there.
        let this = self.clone();
        let checks = tokio::spawn(async move {
            let status = this.find_and_download(&*source).await;
            this.tell(status);
        });
        if let Err(error) = checks.await {
            tracing::error!(target: LOG_TARGET, %error, "the update check stopped");
            self.tell(failed(CHECK_FAILED));
        }
    }

    async fn find_and_download(self: &Arc<Self>, source: &dyn Source) -> UpdateStatus {
        let found = match source.find().await {
            Ok(Some(found)) => found,
            Ok(None) => return UpdateStatus::UpToDate,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, error = format!("{error:#}"), "update check failed");
                return failed(CHECK_FAILED);
            }
        };
        let version = found.version.clone();
        if let Some(why) = self.state.unfit(&version) {
            return failed(&why);
        }
        let downloading = {
            let version = version.clone();
            move |downloaded, total| UpdateStatus::Downloading {
                version: version.clone(),
                downloaded,
                total,
            }
        };
        self.tell(downloading(0, None));
        let this = self.clone();
        let mut throttle = Throttle::new(Instant::now());
        let progress = Box::new(move |downloaded, total| {
            if throttle.ready(Instant::now()) {
                this.tell(downloading(downloaded, total));
            }
        });
        match source.download(&found, progress).await {
            Ok(file) => {
                if let Some(why) = why_unfit(&version, &file) {
                    tracing::info!(target: LOG_TARGET, %version, "the update can't run here");
                    self.state.keep_unfit(&version, &why);
                    return failed(&why);
                }
                tracing::info!(target: LOG_TARGET, %version, "update ready");
                self.state.keep_ready((found, file));
                UpdateStatus::Ready { version }
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, error = format!("{error:#}"), "update download failed");
                failed(DOWNLOAD_FAILED)
            }
        }
    }

    /// Puts the update in that is ready. The app is to quit then, and to start
    /// what this returns as the last thing it does.
    ///
    /// # Errors
    ///
    /// Why not, for people. The update usually stays ready, as after a password
    /// that wasn't given.
    pub async fn install(self: &Arc<Self>) -> Result<Next, String> {
        let source = self.source.clone().ok_or(INSTALL_FAILED)?;
        let (found, file) = self.state.take_ready()?;
        let version = found.version.clone();
        self.tell(UpdateStatus::Installing {
            version: version.clone(),
        });
        tracing::info!(target: LOG_TARGET, %version, "installing update");
        let this = self.clone();
        let installs = tokio::task::spawn_blocking(move || {
            let next = source.install(&found, &file);
            if next.is_err() {
                this.state.keep_ready((found, file));
            }
            next
        });
        let (error, status) = match installs.await {
            Ok(Ok(next)) => {
                tracing::info!(target: LOG_TARGET, %version, "update installed, restarting");
                return Ok(next);
            }
            Ok(Err(error)) => (error, UpdateStatus::Ready { version }),
            // The update went with it.
            Err(error) => (error.into(), failed(INSTALL_FAILED)),
        };
        tracing::warn!(target: LOG_TARGET, error = format!("{error:#}"), "update install failed");
        self.tell(status);
        Err(INSTALL_FAILED.to_owned())
    }

    fn tell(&self, status: UpdateStatus) {
        self.status.send_replace(self.state.set(status));
    }
}

fn failed(message: &str) -> UpdateStatus {
    UpdateStatus::Failed {
        message: message.to_owned(),
    }
}
