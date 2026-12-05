use super::*;

/// The config [`ensure`] launches with, built against a stand-in
/// executable so that no Chrome has to be installed.
fn config_for(profile: &Path) -> BrowserConfig {
    launch_config(profile)
        .chrome_executable("fleetify-test-chrome")
        .build()
        .expect("the launch config builds")
}

#[test]
fn the_shared_browser_checks_tls_certificates() {
    // chromiumoxide ignores certificate errors unless told otherwise,
    // and its fields are private: Debug is the one way to read it.
    let shown = format!("{:?}", config_for(Path::new("profile")));
    assert!(shown.contains("ignore_https_errors: false"), "{shown}");
}

#[test]
fn each_launch_gets_a_new_profile_dir_of_its_own() {
    let first = new_profile_dir().expect("a profile dir");
    let second = new_profile_dir().expect("another profile dir");
    assert_ne!(first.path(), second.path());
    assert!(first.path().is_dir());
    // Created by this call, so it holds only its lock file: nothing left
    // by an earlier run or anyone else is reused.
    let names: Vec<_> = std::fs::read_dir(first.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, [PROFILE_LOCK]);
    // The lock is held while the profile lives, so a sweep leaves it.
    let lock = std::fs::File::open(first.path().join(PROFILE_LOCK)).unwrap();
    assert!(lock.try_lock().is_err(), "the profile's lock isn't held");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(first.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "mode {:o}", mode & 0o777);
    }
    // Dropping it, as the idle shutdown does, removes it.
    let path = first.path().to_path_buf();
    drop(first);
    assert!(!path.exists());
}

/// The URL [`readable_page`] takes the headless page to be on, in tests.
static STAND_IN_PAGE_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(super) fn stand_in_page_url() -> Option<String> {
    STAND_IN_PAGE_URL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn set_stand_in_page_url(url: Option<&str>) {
    *STAND_IN_PAGE_URL.lock().unwrap_or_else(|e| e.into_inner()) = url.map(str::to_string);
}

#[tokio::test]
async fn the_read_tools_refuse_a_page_that_went_where_the_policy_refuses() {
    // The panel's page, read through the shell's embedded reader.
    set_embedded_reader(Box::new(|| {
        Box::pin(async {
            Some(EmbeddedPage {
                url: "file:///etc/passwd".into(),
                title: String::new(),
                text: "root:x:0:0".into(),
            })
        })
    }));
    let err = read("text")
        .await
        .expect_err("read a file: page")
        .to_string();
    assert!(err.contains("can't be read"), "{err}");

    // The headless page, for the tools that work on it.
    for url in [
        "file:///etc/passwd",
        "http://169.254.169.254/latest/meta-data/",
    ] {
        set_stand_in_page_url(Some(url));
        let results = [
            ("read html", read("html").await.map(drop)),
            ("inspect", inspect_selector("body").await.map(drop)),
            ("eval", eval("document.body.innerText").await.map(drop)),
            ("screenshot", screenshot_b64().await.map(drop)),
        ];
        for (tool, result) in results {
            let err = result.expect_err(tool).to_string();
            assert!(err.contains("can't be read"), "{tool} on {url}: {err}");
        }
    }
    // An allowed page gets past the check, to the browser this test
    // doesn't have.
    set_stand_in_page_url(Some("https://example.com/"));
    let err = eval("1").await.expect_err("no browser").to_string();
    assert!(err.contains("no browser in this test"), "{err}");
    set_stand_in_page_url(None);
}

#[tokio::test]
async fn navigate_refuses_what_the_url_policy_refuses_before_opening_anything() {
    // Refused before the panel or Chrome is touched: these tests have
    // neither, and launching Chrome would fail or hang instead.
    for url in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,hi",
        "http://169.254.169.254/latest/meta-data/",
        "http://metadata.google.internal/",
        "not a url",
    ] {
        let err = action("navigate", &json!({ "url": url }))
            .await
            .expect_err(url)
            .to_string();
        assert!(err.starts_with("navigate refused: "), "{url}: {err}");
    }
}

#[test]
fn a_page_is_readable_unless_it_went_where_the_policy_refuses() {
    for url in [
        None,
        Some(""),
        Some("about:blank"),
        Some("https://example.com/"),
        Some("http://localhost:5173/"),
        Some("data:text/html,hi"),
    ] {
        assert!(readable(url).is_ok(), "{url:?}");
    }
    for url in [
        "file:///etc/passwd",
        "http://169.254.169.254/",
        "chrome://settings",
        "not a url",
    ] {
        assert!(readable(Some(url)).is_err(), "{url}");
    }
}

/// A `fleetify-browser-*` dir in `root` with a lock file.
fn profile_in(root: &Path, name: &str) -> std::path::PathBuf {
    let dir = root.join(format!("{PROFILE_PREFIX}{name}"));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(PROFILE_LOCK), "").unwrap();
    std::fs::write(dir.join("Cookies"), "x").unwrap();
    dir
}

/// The sweep, with dirs this young (`fresh`) left whatever their lock.
fn sweep(root: &Path, keep: &Path, fresh: Duration, unlocked: Duration) {
    sweep_stale_profiles(root, keep, SweepAges { fresh, unlocked });
}

#[test]
fn a_profile_dir_made_a_moment_ago_is_left_before_its_lock_is_taken() {
    // Another instance creates its dir, then its lock file, then takes
    // the lock: in between, the lock can be taken by anyone.
    let root = tempfile::tempdir().unwrap();
    let keep = profile_in(root.path(), "this-launch");
    let just_made = profile_in(root.path(), "just-made");

    sweep(root.path(), &keep, Duration::from_secs(60), Duration::ZERO);
    assert!(just_made.exists(), "a dir made a moment ago was swept");

    sweep(root.path(), &keep, Duration::ZERO, Duration::ZERO);
    assert!(!just_made.exists(), "an unheld dir past the grace was left");
}

/// A stand-in Chrome that never closes, never exits and never dies.
#[derive(Default)]
struct StuckChrome {
    killed: bool,
}

impl ChromeProcess for StuckChrome {
    async fn ask_to_close(&mut self) {
        std::future::pending::<()>().await
    }
    async fn wait_for_exit(&mut self) -> bool {
        std::future::pending::<bool>().await
    }
    async fn kill_now(&mut self) {
        self.killed = true;
        std::future::pending::<()>().await
    }
}

#[tokio::test(start_paused = true)]
async fn stopping_chrome_is_bounded_even_when_it_never_dies() {
    let mut chrome = StuckChrome::default();
    let started = tokio::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(60), stop_chrome(&mut chrome))
        .await
        .expect("stopping a stuck Chrome hung");
    assert!(chrome.killed, "a Chrome that didn't exit wasn't killed");
    assert_eq!(started.elapsed(), CLOSE_WAIT * 4);
}

#[test]
fn the_sweep_removes_only_this_users_profiles_no_browser_holds() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let keep = profile_in(root, "this-launch");
    let stale = profile_in(root, "stale");
    let live = profile_in(root, "live");
    let held = std::fs::File::open(live.join(PROFILE_LOCK)).unwrap();
    held.try_lock().unwrap();
    let unlocked = root.join(format!("{PROFILE_PREFIX}no-lock"));
    std::fs::create_dir(&unlocked).unwrap();
    let other = root.join("not-a-profile");
    std::fs::create_dir(&other).unwrap();

    // A young dir without a lock file may be another instance's, just
    // being created.
    sweep(root, &keep, Duration::ZERO, Duration::from_secs(3600));
    assert!(!stale.exists(), "a profile no browser holds was left");
    assert!(live.join("Cookies").exists(), "a held profile was removed");
    assert!(
        keep.join("Cookies").exists(),
        "this launch's profile was removed"
    );
    assert!(
        unlocked.exists(),
        "a young dir without a lock file was removed"
    );
    assert!(other.exists(), "a dir with another name was removed");

    // An old one is left over from an earlier version.
    sweep(root, &keep, Duration::ZERO, Duration::ZERO);
    assert!(
        !unlocked.exists(),
        "an old dir without a lock file was left"
    );
    assert!(live.exists() && keep.exists() && other.exists());
    drop(held);
}

#[cfg(unix)]
#[test]
fn the_sweep_never_follows_or_removes_a_symlink() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("data");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("precious"), "x").unwrap();
    let keep = profile_in(root.path(), "this-launch");
    let link = root.path().join(format!("{PROFILE_PREFIX}link"));
    std::os::unix::fs::symlink(&target, &link).unwrap();

    sweep(root.path(), &keep, Duration::ZERO, Duration::ZERO);
    assert!(
        target.join("precious").exists(),
        "the sweep followed a symlink"
    );
    assert!(
        std::fs::symlink_metadata(&link).is_ok(),
        "the sweep removed a symlink"
    );
}

#[tokio::test]
async fn shutdown_without_a_running_browser_returns_at_once() {
    tokio::time::timeout(Duration::from_secs(1), shutdown())
        .await
        .expect("shutdown waited with nothing to close");
}

#[test]
fn the_shared_browser_uses_the_profile_it_is_given() {
    let config = config_for(Path::new("profile"));
    assert_eq!(config.user_data_dir.as_deref(), Some(Path::new("profile")));
}

/// A name the agent tool doesn't know is refused by name, before any page
/// or browser is touched.
#[tokio::test]
async fn an_unknown_action_is_refused_by_name() {
    let err = action("teleport", &json!({}))
        .await
        .expect_err("unknown")
        .to_string();
    assert_eq!(err, "unknown action: teleport");
}
