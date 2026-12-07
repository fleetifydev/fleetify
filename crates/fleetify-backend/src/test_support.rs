//! Shared test fixtures. Only compiled in tests via `#[cfg(test)]`
//! gating at the call sites, but kept in a regular module so the
//! `static` Mutex has a single canonical definition.

use std::sync::{Arc, Mutex};

/// The crate-wide lock for any change to the process environment. Tests
/// hold it while they set or remove a variable (`HOME`, `USERPROFILE`,
/// `FLEETIFY_HOME`, `POSTHOG_HOST`, …), and while they read one that
/// another test changes. Many modules' tests touch the environment;
/// serialising on a single static keeps them from racing each other.
pub fn home_lock() -> &'static std::sync::Mutex<()> {
    static M: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    M.get_or_init(|| std::sync::Mutex::new(()))
}

/// Puts the environment variables it saved back as they were when it is
/// dropped, however the test ends: the value each had, or none. Hold
/// [`home_lock`] from before it is made until after it is dropped.
pub struct RestoreEnv(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl RestoreEnv {
    /// Save `names` as they are now.
    pub fn saving(names: &[&'static str]) -> Self {
        Self(
            names
                .iter()
                .map(|name| (*name, std::env::var_os(name)))
                .collect(),
        )
    }
}

impl Drop for RestoreEnv {
    fn drop(&mut self) {
        for (name, value) in self.0.drain(..) {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

/// The home folder pinned to a folder of the test's own, under
/// [`home_lock`], which it holds for as long as it lives. What was there
/// comes back when it is dropped, before the lock is released.
///
/// `CLAUDE_CONFIG_DIR` is unset meanwhile. Claude Code's System account is
/// where that variable points when it is set (`accounts::system_config_dir`),
/// so a developer who exports it would otherwise have the test read their
/// own config dir. Without it, System is `<home>/.claude`, unless the test
/// sets the variable itself.
pub struct PinnedHome {
    // Declared first, so it is dropped first: the variables come back while
    // the lock is still held.
    _restore: RestoreEnv,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl PinnedHome {
    /// Pin `HOME` and `USERPROFILE` to `home`, and unset `CLAUDE_CONFIG_DIR`.
    pub fn new(home: &std::path::Path) -> Self {
        let lock = home_lock().lock().unwrap_or_else(|p| p.into_inner());
        let restore = RestoreEnv::saving(&["HOME", "USERPROFILE", "CLAUDE_CONFIG_DIR"]);
        std::env::set_var("HOME", home);
        std::env::set_var("USERPROFILE", home);
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        Self {
            _restore: restore,
            _lock: lock,
        }
    }
}

/// `FLEETIFY_HOME` pinned to a temp folder of the test's own while it lives,
/// for a test that runs code which makes something in Fleetify's home (the
/// helper folder a helper CLI run starts in): never the developer's own.
/// Hold [`home_lock`] from before it is made until after it is dropped.
pub struct PinnedFleetifyHome {
    // Declared first, so it is dropped first: the variable comes back before
    // the folder goes.
    _restore: RestoreEnv,
    dir: tempfile::TempDir,
}

impl PinnedFleetifyHome {
    // Made on purpose, for the test's own lifetime: no `Default`.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let restore = RestoreEnv::saving(&["FLEETIFY_HOME"]);
        std::env::set_var("FLEETIFY_HOME", dir.path());
        Self {
            _restore: restore,
            dir,
        }
    }

    /// The folder `FLEETIFY_HOME` names meanwhile.
    pub fn path(&self) -> &std::path::Path {
        self.dir.path()
    }
}

/// The id of the user [`me`] is.
pub const ME: &str = "user-me";

/// The state the routers' handlers get, over an in-memory database of its
/// own.
pub async fn app_state() -> crate::routers::AppState {
    use crate::auth::{AuthConfig, AuthState};
    let pool = crate::db::init_pool("sqlite::memory:")
        .await
        .expect("open in-memory db");
    let cfg = Arc::new(AuthConfig::from_env());
    let jwks = crate::auth::default_jwks_cache(&cfg.jwks_url);
    let remote = crate::services::remote::RemoteManager::new(
        pool.clone(),
        crate::services::remote::RemoteManagerConfig::for_tests(),
    );
    crate::routers::AppState {
        auth: AuthState { pool, cfg, jwks },
        app_cfg: Arc::new(crate::config::AppConfig::load(None).expect("the built-in config")),
        sm: Box::leak(Box::new(crate::session_manager::SessionManager::for_tests())),
        internal_secret: Arc::new("test-secret".to_string()),
        shell_secret: Arc::new("test-shell-secret".to_string()),
        routing: crate::services::routing::RoutingOrchestrator::with_empty_defaults(false),
        permission_registry: Default::default(),
        ask_registry: Default::default(),
        agent_scan_cache: Default::default(),
        http_health_cache: Default::default(),
        remote,
        session_rt: session_rt().await,
        intelligence: crate::intelligence::installed(),
        session_backends: Default::default(),
    }
}

/// A session runtime over a log in memory, on the system clock, with the
/// default settings and no driver: a send is refused as not ready until a
/// test installs one.
pub async fn session_rt() -> Arc<fleetify_session_runtime::Supervisor> {
    let store = fleetify_session_runtime::LogStore::open_in_memory()
        .await
        .expect("an in-memory session log");
    fleetify_session_runtime::Supervisor::new(
        store,
        fleetify_session_runtime::RuntimeConfig::default(),
        Arc::new(fleetify_session_runtime::SystemClock),
    )
}

/// The signed-in user [`ME`], as the extractor hands it to a handler.
pub fn me() -> crate::auth::AuthUser {
    crate::auth::AuthUser(crate::models::user::User {
        id: ME.to_string(),
        name: None,
        email: None,
        external_sub: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: None,
    })
}

/// Everything logged on this thread while it lives, as plain text. Tests
/// use it to pin what a log line says, and what it never says.
///
/// Every lib test that reaches a logging callsite other tests also reach
/// holds one, whether or not it reads the text: tracing caches a
/// callsite's interest globally, and a test thread with no subscriber of
/// its own can cache it as "never", so another test's capture sees no line.
pub struct LogCapture {
    lines: Arc<Mutex<Vec<u8>>>,
    _guard: tracing::subscriber::DefaultGuard,
}

impl LogCapture {
    pub fn start() -> Self {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || CaptureWriter(Arc::clone(&sink)))
            .finish();
        Self {
            lines,
            _guard: tracing::subscriber::set_default(subscriber),
        }
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.lines.lock().unwrap()).into_owned()
    }
}

struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A stand-in `claude` for tests of the code that starts the CLI: a shell
/// script that says which process it is, what its environment holds, which
/// folder it started in and what arguments it got, then waits until the test
/// lets it finish. So a test can look at what
/// holds while the CLI runs.
///
/// It is a file named `claude` in a folder of its own ([`Self::bin_dir`]).
/// Put that folder first on `PATH` (under [`home_lock`]) for code that
/// looks the CLI up by name, or start [`Self::program`] directly.
#[cfg(unix)]
pub struct StandInClaude {
    dir: tempfile::TempDir,
}

#[cfg(unix)]
impl StandInClaude {
    /// How long the script waits to be released before it gives up, so a
    /// failed test never leaves it running.
    const GIVES_UP_AFTER_SECS: u64 = 60;

    /// `last_words` is what the script prints before it exits: the output
    /// the caller under test expects of the CLI.
    pub fn new(last_words: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("a temp dir");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).expect("the bin folder");
        std::fs::write(dir.path().join("last-words"), last_words).expect("the last words");
        // The pid is written under another name first, so a reader never
        // sees the file half-written. The names of the variables in the
        // environment come before it, without their values, and so do the
        // folder it started in, its arguments, one a line, and where the
        // script's stderr goes, where the system says (Linux).
        // Each run then adds its pid to `runs`, so a test can count them.
        // That line redirects nothing: dash would apply a redirection to
        // the shell itself while the command runs, and so to what it reads.
        let script = format!(
            "#!/bin/sh\n\
             env | sed 's/=.*//' > '{dir}/env'\n\
             pwd -P > '{dir}/cwd'\n\
             for arg in \"$@\"; do printf '%s\\n' \"$arg\"; done > '{dir}/args'\n\
             [ -e /proc/$$/fd/2 ] && readlink /proc/$$/fd/2 > '{dir}/stderr'\n\
             echo $$ > '{dir}/pid.tmp' && mv '{dir}/pid.tmp' '{dir}/pid'\n\
             echo $$ >> '{dir}/runs'\n\
             tries=0\n\
             while [ ! -e '{dir}/release' ] && [ $tries -lt {tries} ]; do\n\
             sleep 0.1\n\
             tries=$((tries + 1))\n\
             done\n\
             cat '{dir}/last-words'\n",
            dir = dir.path().display(),
            tries = Self::GIVES_UP_AFTER_SECS * 10,
        );
        let program = bin.join("claude");
        std::fs::write(&program, script).expect("the script");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("make the script executable");
        Self { dir }
    }

    /// The folder that holds the script, for `PATH`.
    pub fn bin_dir(&self) -> std::path::PathBuf {
        self.dir.path().join("bin")
    }

    /// The script itself.
    pub fn program(&self) -> std::path::PathBuf {
        self.bin_dir().join("claude")
    }

    /// The folder [`Self::on_path`] pins `FLEETIFY_HOME` to.
    pub fn fleetify_home(&self) -> std::path::PathBuf {
        self.dir.path().join("fleetify-home")
    }

    /// Put the script first on `PATH`, until what this returns is dropped.
    /// Hold [`home_lock`] from before the call until after that drop.
    ///
    /// `FLEETIFY_HOME` names [`Self::fleetify_home`] meanwhile: the code
    /// that starts the CLI may make things in Fleetify's home (a helper run
    /// makes the folder it starts in), and never in the developer's.
    pub fn on_path(&self) -> RestorePath {
        let restore = RestoreEnv::saving(&["PATH", "FLEETIFY_HOME"]);
        let before = std::env::var_os("PATH");
        let mut dirs = vec![self.bin_dir()];
        dirs.extend(std::env::split_paths(before.as_deref().unwrap_or_default()));
        std::env::set_var("PATH", std::env::join_paths(dirs).expect("a PATH"));
        std::env::set_var("FLEETIFY_HOME", self.fleetify_home());
        RestorePath { _restore: restore }
    }

    /// The process id of the script, once it runs. Panics when it hasn't
    /// started within 30 s.
    pub async fn pid(&self) -> u32 {
        let file = self.dir.path().join("pid");
        for _ in 0..1500 {
            if let Ok(text) = std::fs::read_to_string(&file) {
                return text.trim().parse().expect("a process id");
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the stand-in claude was never started");
    }

    /// How many times the script has been started.
    pub fn runs(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("runs"))
            .map(|runs| runs.lines().count())
            .unwrap_or(0)
    }

    /// Wait until the script has been started `n` times. Panics when that
    /// hasn't happened within 30 s.
    pub async fn started(&self, n: usize) {
        for _ in 0..1500 {
            if self.runs() >= n {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!(
            "the stand-in claude was started {} times, not {n}",
            self.runs()
        );
    }

    /// Let the script print its last words and exit. The runs started
    /// after this exit at once.
    pub fn release(&self) {
        std::fs::write(self.dir.path().join("release"), "").expect("release the stand-in");
    }

    /// Where the script's stderr went, as the system names it: a pipe,
    /// `/dev/null`, a file. `None` where the system doesn't say, which is
    /// everywhere but Linux. Read once it runs ([`Self::pid`]).
    pub fn stderr_target(&self) -> Option<String> {
        let target = std::fs::read_to_string(self.dir.path().join("stderr")).ok()?;
        Some(target.trim().to_string()).filter(|target| !target.is_empty())
    }

    /// The folder the script was started in, links resolved. Read once it
    /// runs ([`Self::pid`]).
    pub fn cwd(&self) -> std::path::PathBuf {
        let cwd = std::fs::read_to_string(self.dir.path().join("cwd"))
            .expect("the stand-in wrote its folder");
        std::path::PathBuf::from(cwd.trim_end_matches('\n'))
    }

    /// The arguments the script was started with, one a line. Read once it
    /// runs ([`Self::pid`]).
    pub fn args(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("args"))
            .expect("the stand-in wrote its arguments")
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// The names of the variables the script was started with. Read once
    /// it runs ([`Self::pid`]).
    pub fn env_names(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("env"))
            .expect("the stand-in wrote its environment")
            .lines()
            .map(str::to_string)
            .collect()
    }
}

/// Puts `PATH` and `FLEETIFY_HOME` back as they were when dropped
/// ([`StandInClaude::on_path`]).
#[cfg(unix)]
pub struct RestorePath {
    _restore: RestoreEnv,
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Code that starts a stand-in `claude` may make things in Fleetify's
    /// home: a helper run makes the folder it starts in. So while the
    /// stand-in is on PATH, `FLEETIFY_HOME` names a folder of its own, never
    /// the developer's home, and both come back as they were after.
    #[test]
    fn the_stand_in_on_path_pins_fleetify_home_too() {
        let _env = home_lock().lock().unwrap_or_else(|p| p.into_inner());
        let before = (std::env::var_os("PATH"), std::env::var_os("FLEETIFY_HOME"));
        let cli = StandInClaude::new("");

        let path = cli.on_path();
        let pinned = std::env::var_os("FLEETIFY_HOME").map(std::path::PathBuf::from);
        drop(path);

        assert_eq!(pinned, Some(cli.fleetify_home()));
        assert!(cli.fleetify_home().starts_with(cli.dir.path()));
        assert_eq!(
            (std::env::var_os("PATH"), std::env::var_os("FLEETIFY_HOME")),
            before
        );
    }
}
