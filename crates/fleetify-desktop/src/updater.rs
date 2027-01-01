//! What an in-app updater shares whatever fetches and installs the update: its
//! timing, its status and the rules for a check, the update kept until the
//! user restarts, and on Linux the certificate paths.

#[cfg(target_os = "macos")]
mod mac;
pub mod package;
pub mod release;
mod runner;

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub use self::runner::{Found, Progress, Source, Updater};

/// How long after launch the first check runs.
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(10);
/// How long after one check the next one runs.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// How long a request to an update endpoint may take. A request that hangs
/// then fails, and the check asks the next endpoint.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a download may go without receiving data before it fails. Each
/// read starts the wait again, so a slow download still finishes.
pub const DOWNLOAD_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Download progress goes out at most this often: four times a second.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

/// What the renderer shows when a check, a download or an install fails. The
/// details go to the log.
pub const CHECK_FAILED: &str = "Couldn't check for updates.";
pub const DOWNLOAD_FAILED: &str = "Couldn't download the update.";
pub const INSTALL_FAILED: &str = "Couldn't install the update.";
/// `updater_restart`'s error when no update has downloaded.
const NO_READY_UPDATE: &str = "no update is ready";

/// Where the updater is, as the renderer gets it: `{"state":"ready",
/// "version":"0.2.1"}` and so on.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UpdateStatus {
    /// A debug build, which never checks.
    Disabled,
    /// No check has run yet.
    Idle,
    /// A check is asking the update endpoints.
    Checking,
    /// The last check found no newer version.
    UpToDate,
    /// `version` is downloading: `downloaded` bytes so far, of `total` when
    /// the server gives a size.
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    /// `version` has downloaded and its signature checks out. It installs on
    /// Restart to update, and stays ready when an install fails.
    Ready { version: String },
    /// `version` is installing, and the app restarts once it has.
    Installing { version: String },
    /// A check or a download failed, or an install failed and lost the
    /// update; `message` says which.
    Failed { message: String },
}

/// Whether automatic updates are on in `cfg`, the saved `fleet.config.json`:
/// they are unless `updatesAuto` is `false`. Without a value, or with one
/// that isn't a bool, they are on, as Settings shows them.
pub fn auto_updates_enabled(cfg: &serde_json::Value) -> bool {
    cfg.get("updatesAuto")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
}

/// The updater's state, which the app manages: the status, and the update
/// that has downloaded, once one has: `R` is what the app installs it from.
pub struct UpdaterState<R> {
    status: Mutex<UpdateStatus>,
    /// Kept once a download has verified, taken by `updater_restart`.
    ready: Mutex<Option<R>>,
    /// The version that can't run on this system, and why. It would only be
    /// downloaded again on each check.
    unfit: Mutex<Option<(String, String)>>,
}

impl<R> UpdaterState<R> {
    /// A release build starts [`UpdateStatus::Idle`]. Any other build stays
    /// [`UpdateStatus::Disabled`] for as long as it runs.
    pub fn new(release_build: bool) -> Self {
        let status = if release_build {
            UpdateStatus::Idle
        } else {
            UpdateStatus::Disabled
        };
        Self {
            status: Mutex::new(status),
            ready: Mutex::new(None),
            unfit: Mutex::new(None),
        }
    }

    /// The current status.
    pub fn status(&self) -> UpdateStatus {
        lock(&self.status).clone()
    }

    /// Starts a check, and the status becomes [`UpdateStatus::Checking`].
    /// False when a check can't start: in a debug build, while one checks or
    /// downloads, and once an update is ready or installing. It tests and
    /// sets the status under one lock, so of callers racing, only one starts
    /// a check.
    pub fn try_begin_check(&self) -> bool {
        let mut status = lock(&self.status);
        let can_start = match *status {
            UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::Failed { .. } => true,
            UpdateStatus::Disabled
            | UpdateStatus::Checking
            | UpdateStatus::Downloading { .. }
            | UpdateStatus::Ready { .. }
            | UpdateStatus::Installing { .. } => false,
        };
        if can_start {
            *status = UpdateStatus::Checking;
        }
        can_start
    }

    /// Makes `status` the current status, and returns the status as it now
    /// is: a disabled updater stays [`UpdateStatus::Disabled`].
    pub fn set(&self, status: UpdateStatus) -> UpdateStatus {
        let mut current = lock(&self.status);
        if *current != UpdateStatus::Disabled {
            *current = status;
        }
        current.clone()
    }

    /// Keeps `update`, downloaded and verified, for
    /// `updater_restart`.
    pub fn keep_ready(&self, update: R) {
        *self.ready() = Some(update);
    }

    /// Why `version` can't run on this system, once it was downloaded and
    /// [`why_unfit`] said so.
    pub fn unfit(&self, version: &str) -> Option<String> {
        let unfit = lock(&self.unfit);
        let (of, why) = unfit.as_ref()?;
        (of == version).then(|| why.clone())
    }

    /// Remembers that `version` can't run on this system.
    pub fn keep_unfit(&self, version: &str, why: &str) {
        *lock(&self.unfit) = Some((version.to_owned(), why.to_owned()));
    }

    /// The update that is ready, for an install that puts it back when it
    /// fails.
    pub fn ready(&self) -> MutexGuard<'_, Option<R>> {
        lock(&self.ready)
    }

    /// Takes the update that is ready to install, as [`ready_update`] does.
    pub fn take_ready(&self) -> Result<R, String> {
        ready_update(&mut lock(&self.ready))
    }
}

/// Why `update`, the verified file of `version`, can't run on this system, in the
/// words for the user. Only a Mac app says what it needs. To be asked before the
/// update is offered: put in, it would leave the user with an app that doesn't open.
pub fn why_unfit(version: &str, update: &[u8]) -> Option<String> {
    #[cfg(target_os = "macos")]
    match mac::newer_system(update) {
        Ok(None) => None,
        Ok(Some((needed, own))) => Some(format!(
            "Fleetify {version} needs macOS {needed} or newer. This Mac has {own}."
        )),
        Err(error) => {
            let error = format!("{error:#}");
            tracing::warn!(target: "fleetify.updater", %error, "couldn't tell which macOS an update needs");
            None
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (version, update);
        None
    }
}

/// Takes the update that `ready` holds. With none, it's an error, and
/// nothing changes.
pub fn ready_update<T>(ready: &mut Option<T>) -> Result<T, String> {
    ready.take().ok_or_else(|| NO_READY_UPDATE.to_string())
}

/// Locks `mutex`. A thread that panicked while holding the lock left a whole
/// value behind: every holder either reads the value or replaces it whole.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Spaces download progress updates at least [`PROGRESS_INTERVAL`] apart.
pub struct Throttle {
    last_sent: Instant,
}

impl Throttle {
    /// A throttle whose last update went out at `sent`.
    pub fn new(sent: Instant) -> Self {
        Self { last_sent: sent }
    }

    /// Whether an update may go out at `now`. If it may, it counts as sent.
    pub fn ready(&mut self, now: Instant) -> bool {
        if now.saturating_duration_since(self.last_sent) < PROGRESS_INTERVAL {
            return false;
        }
        self.last_sent = now;
        true
    }
}

/// CA certificate bundles, in the order they are looked for.
#[cfg(target_os = "linux")]
const CA_BUNDLES: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt", // Debian, Ubuntu, Arch
    "/etc/pki/tls/certs/ca-bundle.crt",   // Fedora, RHEL
    "/etc/ssl/ca-bundle.pem",             // openSUSE
    "/etc/pki/tls/cacert.pem",            // OpenELEC
    "/etc/ssl/cert.pem",                  // Alpine and others
];

/// CA certificate directories, in the order they are looked for.
#[cfg(target_os = "linux")]
const CA_DIRS: &[&str] = &["/etc/ssl/certs", "/etc/pki/tls/certs"];

/// Points `SSL_CERT_FILE` and `SSL_CERT_DIR` at this system's CA
/// certificates, each only if it is unset ([`cert_env_to_set`]).
///
/// When the two are unset, the updater plugin sets them to Debian's paths on
/// each update check, and every process the app starts after that (agents,
/// git) inherits them. Fedora, RHEL and openSUSE keep their certificates
/// elsewhere, so TLS can fail in those processes. Once they hold this
/// system's paths, the plugin leaves them as they are.
///
/// Call it before the app starts any thread: setting a variable while
/// another thread reads the environment is a data race.
#[cfg(target_os = "linux")]
pub fn set_system_cert_env() {
    let to_set = cert_env_to_set(
        std::env::var_os("SSL_CERT_FILE").as_deref(),
        std::env::var_os("SSL_CERT_DIR").as_deref(),
        |path| std::path::Path::new(path).exists(),
    );
    for (name, value) in to_set {
        // Sound: run() calls this first, while its thread is the only one.
        std::env::set_var(name, value);
    }
}

/// The certificate variables to set, with their values: `SSL_CERT_FILE` to
/// the first of [`CA_BUNDLES`] that `exists`, and `SSL_CERT_DIR` to the first
/// of [`CA_DIRS`]. A variable that is set already (`current_file`,
/// `current_dir`), even to an empty value, stays as it is, and so does one
/// with no candidate on this system.
#[cfg(target_os = "linux")]
fn cert_env_to_set(
    current_file: Option<&std::ffi::OsStr>,
    current_dir: Option<&std::ffi::OsStr>,
    exists: impl Fn(&str) -> bool,
) -> Vec<(&'static str, &'static str)> {
    let mut to_set = Vec::new();
    if current_file.is_none() {
        if let Some(bundle) = first_existing(CA_BUNDLES, &exists) {
            to_set.push(("SSL_CERT_FILE", bundle));
        }
    }
    if current_dir.is_none() {
        if let Some(dir) = first_existing(CA_DIRS, &exists) {
            to_set.push(("SSL_CERT_DIR", dir));
        }
    }
    to_set
}

/// The first of `candidates` that `exists`.
#[cfg(target_os = "linux")]
fn first_existing<'a>(candidates: &[&'a str], exists: impl Fn(&str) -> bool) -> Option<&'a str> {
    candidates
        .iter()
        .copied()
        .find(|candidate| exists(candidate))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn auto_updates_default_on_and_respect_an_explicit_false() {
        assert!(auto_updates_enabled(&json!({})));
        assert!(auto_updates_enabled(&json!({ "updatesAuto": true })));
        assert!(!auto_updates_enabled(&json!({ "updatesAuto": false })));
        // Anything but a bool reads as the default.
        assert!(auto_updates_enabled(&json!({ "updatesAuto": "no" })));
        assert!(auto_updates_enabled(&json!({ "updatesAuto": null })));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn certificate_paths_are_looked_for_in_order() {
        assert_eq!(
            CA_BUNDLES,
            [
                "/etc/ssl/certs/ca-certificates.crt",
                "/etc/pki/tls/certs/ca-bundle.crt",
                "/etc/ssl/ca-bundle.pem",
                "/etc/pki/tls/cacert.pem",
                "/etc/ssl/cert.pem",
            ]
        );
        assert_eq!(CA_DIRS, ["/etc/ssl/certs", "/etc/pki/tls/certs"]);
        let candidates = ["/a", "/b", "/c"];
        assert_eq!(first_existing(&candidates, |_| true), Some("/a"));
        assert_eq!(first_existing(&candidates, |path| path != "/a"), Some("/b"));
        assert_eq!(first_existing(&candidates, |path| path == "/c"), Some("/c"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fedora_system_gets_its_pki_certificate_paths() {
        // Fedora and RHEL have no /etc/ssl/certs/ca-certificates.crt, the
        // file the updater plugin would set: their bundle is the pki one.
        // With only the pki paths there, both variables point into
        // /etc/pki/tls/certs.
        let pki_only = ["/etc/pki/tls/certs/ca-bundle.crt", "/etc/pki/tls/certs"];
        assert_eq!(
            cert_env_to_set(None, None, |path| pki_only.contains(&path)),
            [
                ("SSL_CERT_FILE", "/etc/pki/tls/certs/ca-bundle.crt"),
                ("SSL_CERT_DIR", "/etc/pki/tls/certs"),
            ]
        );
        // A real Fedora also links /etc/ssl/certs to ../pki/tls/certs, so
        // SSL_CERT_DIR gets /etc/ssl/certs: the same directory.
        let fedora = [
            "/etc/pki/tls/certs/ca-bundle.crt",
            "/etc/pki/tls/certs",
            "/etc/ssl/certs",
        ];
        assert_eq!(
            cert_env_to_set(None, None, |path| fedora.contains(&path)),
            [
                ("SSL_CERT_FILE", "/etc/pki/tls/certs/ca-bundle.crt"),
                ("SSL_CERT_DIR", "/etc/ssl/certs"),
            ]
        );
        let opensuse = ["/etc/ssl/ca-bundle.pem", "/etc/ssl/certs"];
        assert_eq!(
            cert_env_to_set(None, None, |path| opensuse.contains(&path)),
            [
                ("SSL_CERT_FILE", "/etc/ssl/ca-bundle.pem"),
                ("SSL_CERT_DIR", "/etc/ssl/certs"),
            ]
        );
        // Debian and Ubuntu get the paths the plugin would set.
        let debian = ["/etc/ssl/certs/ca-certificates.crt", "/etc/ssl/certs"];
        assert_eq!(
            cert_env_to_set(None, None, |path| debian.contains(&path)),
            [
                ("SSL_CERT_FILE", "/etc/ssl/certs/ca-certificates.crt"),
                ("SSL_CERT_DIR", "/etc/ssl/certs"),
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn with_no_certificates_found_nothing_is_set() {
        assert_eq!(first_existing(CA_BUNDLES, |_| false), None);
        assert_eq!(first_existing(CA_DIRS, |_| false), None);
        let to_set = cert_env_to_set(None, None, |_| false);
        assert!(to_set.is_empty(), "{to_set:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_certificate_variable_already_set_is_never_overwritten() {
        let everything = |_: &str| true;
        let mine = std::ffi::OsStr::new("/home/me/company-ca.pem");
        assert_eq!(
            cert_env_to_set(Some(mine), None, everything),
            [("SSL_CERT_DIR", "/etc/ssl/certs")]
        );
        assert_eq!(
            cert_env_to_set(None, Some(mine), everything),
            [("SSL_CERT_FILE", "/etc/ssl/certs/ca-certificates.crt")]
        );
        // An empty value counts as set, as it does for the plugin.
        let empty = std::ffi::OsStr::new("");
        let to_set = cert_env_to_set(Some(empty), Some(mine), everything);
        assert!(to_set.is_empty(), "{to_set:?}");
    }

    fn downloading(downloaded: u64, total: Option<u64>) -> UpdateStatus {
        UpdateStatus::Downloading {
            version: "0.2.1".into(),
            downloaded,
            total,
        }
    }

    #[test]
    fn status_serialises_for_the_renderer() {
        let version = || "0.2.1".to_string();
        let cases = [
            (UpdateStatus::Disabled, r#"{"state":"disabled"}"#),
            (UpdateStatus::Idle, r#"{"state":"idle"}"#),
            (UpdateStatus::Checking, r#"{"state":"checking"}"#),
            (UpdateStatus::UpToDate, r#"{"state":"upToDate"}"#),
            (
                downloading(5, Some(10)),
                r#"{"state":"downloading","version":"0.2.1","downloaded":5,"total":10}"#,
            ),
            (
                downloading(5, None),
                r#"{"state":"downloading","version":"0.2.1","downloaded":5,"total":null}"#,
            ),
            (
                UpdateStatus::Ready { version: version() },
                r#"{"state":"ready","version":"0.2.1"}"#,
            ),
            (
                UpdateStatus::Installing { version: version() },
                r#"{"state":"installing","version":"0.2.1"}"#,
            ),
            (
                UpdateStatus::Failed {
                    message: "x".into(),
                },
                r#"{"state":"failed","message":"x"}"#,
            ),
        ];
        for (status, expected) in cases {
            assert_eq!(serde_json::to_string(&status).unwrap(), expected);
        }
    }

    #[test]
    fn only_one_check_runs_at_a_time() {
        let state = UpdaterState::<()>::new(true);
        assert_eq!(state.status(), UpdateStatus::Idle);
        assert!(state.try_begin_check(), "a check starts from idle");
        assert_eq!(state.status(), UpdateStatus::Checking);
        assert!(!state.try_begin_check(), "not while one checks");
        state.set(downloading(0, None));
        assert!(!state.try_begin_check(), "not while one downloads");
        state.set(UpdateStatus::UpToDate);
        assert!(state.try_begin_check(), "again once one found nothing");
        state.set(UpdateStatus::Failed {
            message: CHECK_FAILED.into(),
        });
        assert!(state.try_begin_check(), "again once one failed");
        state.set(UpdateStatus::Ready {
            version: "0.2.1".into(),
        });
        assert!(!state.try_begin_check(), "not once an update is ready");
        state.set(UpdateStatus::Installing {
            version: "0.2.1".into(),
        });
        assert!(!state.try_begin_check(), "not while one installs");

        // Callers racing from idle: exactly one of them starts a check.
        let state = UpdaterState::<()>::new(true);
        let start = std::sync::Barrier::new(8);
        let started = std::thread::scope(|scope| {
            let racers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        state.try_begin_check()
                    })
                })
                .collect();
            racers
                .into_iter()
                .map(|racer| racer.join().unwrap())
                .filter(|started| *started)
                .count()
        });
        assert_eq!(started, 1);
    }

    #[test]
    fn a_failed_check_allows_the_next_one() {
        assert_eq!(CHECK_FAILED, "Couldn't check for updates.");
        assert_eq!(DOWNLOAD_FAILED, "Couldn't download the update.");
        assert_eq!(INSTALL_FAILED, "Couldn't install the update.");
        let installing = UpdateStatus::Installing {
            version: "0.2.1".into(),
        };
        for (failed_while, message) in [
            (UpdateStatus::Checking, CHECK_FAILED),
            (downloading(5, Some(10)), DOWNLOAD_FAILED),
            (installing, INSTALL_FAILED),
        ] {
            let state = UpdaterState::<()>::new(true);
            state.set(failed_while);
            state.set(UpdateStatus::Failed {
                message: message.into(),
            });
            assert!(state.try_begin_check(), "no check after: {message}");
            assert_eq!(state.status(), UpdateStatus::Checking);
        }
    }

    #[test]
    fn debug_builds_never_check() {
        let state = UpdaterState::<()>::new(false);
        assert_eq!(state.status(), UpdateStatus::Disabled);
        assert!(!state.try_begin_check());
        // Off for good: no status change turns it on.
        for status in [
            UpdateStatus::Idle,
            UpdateStatus::UpToDate,
            UpdateStatus::Failed {
                message: "x".into(),
            },
        ] {
            assert_eq!(state.set(status), UpdateStatus::Disabled);
            assert!(!state.try_begin_check());
        }
        assert_eq!(state.status(), UpdateStatus::Disabled);
    }

    #[test]
    fn restart_needs_a_ready_update() {
        assert_eq!(
            ready_update::<()>(&mut None),
            Err("no update is ready".to_string())
        );
        // The update that is ready is taken once.
        let mut pending = Some(("0.2.1", vec![1u8, 2, 3]));
        assert_eq!(ready_update(&mut pending), Ok(("0.2.1", vec![1, 2, 3])));
        assert_eq!(
            ready_update(&mut pending),
            Err("no update is ready".to_string())
        );
        // The app's state with nothing downloaded: an error, and the status
        // stays as it was.
        let state = UpdaterState::<()>::new(true);
        assert_eq!(
            state.take_ready().err().as_deref(),
            Some("no update is ready")
        );
        assert_eq!(state.status(), UpdateStatus::Idle);
    }

    #[test]
    fn download_progress_goes_out_at_most_four_times_a_second() {
        let start = Instant::now();
        // The first progress update goes out as the download starts, then a
        // chunk arrives every millisecond for two seconds.
        let mut throttle = Throttle::new(start);
        let sent: Vec<u64> = (1..=2000u64)
            .filter(|ms| throttle.ready(start + Duration::from_millis(*ms)))
            .collect();
        assert_eq!(sent, [250, 500, 750, 1000, 1250, 1500, 1750, 2000]);
    }

    #[test]
    fn the_request_timeout_is_twenty_seconds() {
        // A request to fleetify.dev that hangs gives up after this, and the
        // check moves on to GitHub.
        assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(20));
    }

    #[test]
    fn a_stalled_download_gives_up_after_a_minute_of_silence() {
        // Each read may wait this long. The wait starts again after every
        // read, so a slow download still finishes.
        assert_eq!(DOWNLOAD_IDLE_TIMEOUT, Duration::from_secs(60));
    }
}
