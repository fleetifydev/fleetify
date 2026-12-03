//! Backend-owned headless Chromium for the shared, interactive Browser
//! panel. ONE browser + page for the app: both the agent (via the thin
//! `fleet-browser-mcp` sidecar → `/api/internal/browser/action`) and the
//! user (via the panel's `/ws/browser`) drive the SAME page. A background
//! loop JPEG-screenshots the page a few times a second and broadcasts
//! frames to whichever panels are connected (and skips the work when none
//! are).
//!
//! This replaces the earlier model where each MCP sidecar owned its own
//! Chromium — the panel couldn't send input to a stdio MCP, so the user
//! could only watch. Centralising the browser here makes it controllable
//! from both sides, like Cursor's browser.

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, Result};
use chromiumoxide::browser::{Browser, BrowserConfig, BrowserConfigBuilder};
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchKeyEventParams, DispatchKeyEventType, DispatchMouseEventParams, DispatchMouseEventType,
    InsertTextParams, MouseButton,
};
use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotFormat;
use chromiumoxide::page::ScreenshotParams;
use chromiumoxide::Page;
use futures_util::StreamExt as _;
use serde_json::{json, Value};
use tokio::sync::{broadcast, Mutex};

use crate::services::browser_url;

/// Logical viewport the page renders at. The panel scales mouse coords
/// from its on-screen `<img>` size back into this space before sending.
pub const VIEW_W: u32 = 1280;
pub const VIEW_H: u32 = 800;

/// ~20 fps — smooth-enough scroll/typing while keeping retina-sharp
/// screenshots cheap on localhost. Skipped entirely when no panel watches.
const FRAME_INTERVAL: Duration = Duration::from_millis(50);

// Idle-shutdown: headless Chromium holds ~300-600 MB resident even when no
// panel is open and no agent is driving it. The watchdog wakes every
// IDLE_CHECK and closes the browser once it has gone IDLE_SHUTDOWN with no
// panel watching AND no CDP op touching it; the next `page()` re-launches.
const IDLE_CHECK: Duration = Duration::from_secs(20);
const IDLE_SHUTDOWN: Duration = Duration::from_secs(180);

/// Real desktop-Chrome UA. The backend browser IS Chrome, but new-headless
/// stamps "HeadlessChrome" into the UA, which sites read as a bot and serve
/// the stripped page to. Overriding with the matching non-headless Chrome
/// string (engine + UA agree, so no fingerprint mismatch) gets the full
/// modern site.
const CHROME_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/149.0.0.0 Safari/537.36";

struct Inner {
    browser: Browser,
    /// The browser's profile ([`new_profile_dir`]), removed by [`teardown`].
    profile: Profile,
    page: Page,
    handler: tokio::task::JoinHandle<()>,
    frames: tokio::task::JoinHandle<()>,
    urls: tokio::task::JoinHandle<()>,
}

/// One launch's profile dir and the lock that marks it in use: a running
/// browser holds the lock on [`PROFILE_LOCK`], and the sweep at launch
/// removes only dirs whose lock it can take ([`sweep_stale_profiles`]).
/// Fields drop in order, so the lock is released before the dir goes.
struct Profile {
    _lock: std::fs::File,
    dir: tempfile::TempDir,
}

impl Profile {
    fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// The prefix of a profile dir's name in the temp dir.
const PROFILE_PREFIX: &str = "fleetify-browser-";
/// The file in a profile dir whose lock marks it in use.
const PROFILE_LOCK: &str = ".fleetify-lock";
/// How old a profile dir has to be before the sweep may remove it.
#[derive(Clone, Copy)]
struct SweepAges {
    /// Any dir. A younger one may be another instance's, made a moment ago
    /// and not locked yet: it creates the dir, then the lock file, then
    /// takes the lock.
    fresh: Duration,
    /// A dir without a lock file, left by an earlier version.
    unlocked: Duration,
}

/// The ages the sweep at launch uses.
const SWEEP_AGES: SweepAges = SweepAges {
    fresh: Duration::from_secs(60),
    unlocked: Duration::from_secs(24 * 60 * 60),
};
/// How long [`teardown`] waits for Chrome at each step: to close, to exit,
/// and to exit after a kill.
const CLOSE_WAIT: Duration = Duration::from_secs(3);

fn state() -> &'static Mutex<Option<Inner>> {
    static S: OnceLock<Mutex<Option<Inner>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

/// Wall-clock of the last browser touch — a CDP op via `page()` or a launch.
/// The idle watchdog reads this so a browser that's actively driven by an
/// agent over CDP but has no panel attached (receiver_count == 0) is never
/// torn down mid-task. A brief sync lock (no await held), poison-recovering.
fn last_activity() -> &'static std::sync::Mutex<std::time::Instant> {
    static A: OnceLock<std::sync::Mutex<std::time::Instant>> = OnceLock::new();
    A.get_or_init(|| std::sync::Mutex::new(std::time::Instant::now()))
}
fn touch_activity() {
    *last_activity().lock().unwrap_or_else(|e| e.into_inner()) = std::time::Instant::now();
}
fn idle_for() -> Duration {
    last_activity()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .elapsed()
}

fn frame_tx() -> &'static broadcast::Sender<Arc<Vec<u8>>> {
    static TX: OnceLock<broadcast::Sender<Arc<Vec<u8>>>> = OnceLock::new();
    TX.get_or_init(|| broadcast::channel(8).0)
}

/// Subscribe to the live JPEG frame stream (panel WS).
pub fn subscribe() -> broadcast::Receiver<Arc<Vec<u8>>> {
    frame_tx().subscribe()
}

/// Current-URL change broadcast — drives the panel's native-webview URL
/// mirroring (agent navigates the CDP page ⇒ panel follows, and vice versa).
fn url_tx() -> &'static broadcast::Sender<String> {
    static U: OnceLock<broadcast::Sender<String>> = OnceLock::new();
    U.get_or_init(|| broadcast::channel(16).0)
}

/// Subscribe to current-URL changes.
pub fn subscribe_url() -> broadcast::Receiver<String> {
    url_tx().subscribe()
}

/// Current page URL IF the browser is already launched — never launches it
/// (so a panel polling for the URL doesn't spin up Chromium unprompted).
pub async fn current_url_opt() -> Option<String> {
    let p = { state().lock().await.as_ref()?.page.clone() };
    p.url().await.ok().flatten()
}

/// A snapshot read from the panel's NATIVE webview — the exact page the user
/// is looking at. The Tauri shell supplies the reader (it owns the webview);
/// the backend stays Tauri-agnostic and just calls the boxed closure.
#[derive(Clone)]
pub struct EmbeddedPage {
    pub url: String,
    pub title: String,
    pub text: String,
}
type EmbeddedReader =
    Box<dyn Fn() -> futures_util::future::BoxFuture<'static, Option<EmbeddedPage>> + Send + Sync>;
fn embedded_reader() -> &'static OnceLock<EmbeddedReader> {
    static R: OnceLock<EmbeddedReader> = OnceLock::new();
    &R
}
/// Register the shell-provided reader for the native panel webview.
pub fn set_embedded_reader(r: EmbeddedReader) {
    let _ = embedded_reader().set(r);
}
async fn read_embedded() -> Option<EmbeddedPage> {
    let r = embedded_reader().get()?;
    let p = r().await?;
    if p.text.trim().is_empty() {
        return None;
    }
    Some(p)
}

/// Navigate the panel's NATIVE webview (the shell drives it; returns the loaded
/// URL + title). Lets the agent browse like the user — a real browser engine,
/// so it reaches pages a headless Chromium gets WAF-blocked on.
type EmbeddedNavigator = Box<
    dyn Fn(String) -> futures_util::future::BoxFuture<'static, Option<(String, String)>>
        + Send
        + Sync,
>;
fn embedded_navigator() -> &'static OnceLock<EmbeddedNavigator> {
    static N: OnceLock<EmbeddedNavigator> = OnceLock::new();
    &N
}
pub fn set_embedded_navigator(n: EmbeddedNavigator) {
    let _ = embedded_navigator().set(n);
}
async fn navigate_embedded(url: &str) -> Option<(String, String)> {
    let n = embedded_navigator().get()?;
    n(url.to_string()).await
}

/// Last frame seen — sent to a panel the moment it connects so it shows the
/// current page immediately instead of waiting for the next paint.
fn last_frame() -> &'static Mutex<Option<Arc<Vec<u8>>>> {
    static LF: OnceLock<Mutex<Option<Arc<Vec<u8>>>>> = OnceLock::new();
    LF.get_or_init(|| Mutex::new(None))
}

/// Snapshot of the most recent frame, if any.
pub async fn last_frame_snapshot() -> Option<Arc<Vec<u8>>> {
    last_frame().lock().await.clone()
}

/// Match the page's render size to the panel's on-screen size (CSS px) at
/// the display's pixel ratio. This makes the frame FILL the panel (no
/// letterbox) and capture at retina resolution (sharp, not the blurry
/// downscale of a fixed 1280×800). Mouse coords from the panel are then in
/// this same CSS space, so they map 1:1.
pub async fn set_viewport(width: u32, height: u32, dpr: f64) -> Result<()> {
    if width < 2 || height < 2 {
        return Ok(());
    }
    ensure().await?;
    let g = state().lock().await;
    if let Some(inner) = g.as_ref() {
        use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
        if let Ok(p) = SetDeviceMetricsOverrideParams::builder()
            .width(width as i64)
            .height(height as i64)
            .device_scale_factor(dpr.clamp(1.0, 3.0))
            .mobile(false)
            .build()
        {
            let _ = inner.page.execute(p).await;
        }
    }
    Ok(())
}

/// A new profile dir for one launch of the shared Chromium: a randomly named
/// directory in the temp dir, that this call creates, and on Unix readable
/// by this user alone (0700), holding only its locked [`PROFILE_LOCK`]. An
/// existing directory is never reused. chromiumoxide's default, a fixed
/// `temp/chromiumoxide-runner`, keeps a `SingletonLock` from a hard-killed
/// Chrome that aborts every later launch ("Failed to create a
/// ProcessSingleton"); a new dir starts clean.
fn new_profile_dir() -> std::io::Result<Profile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(PROFILE_PREFIX);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir()?;
    let lock = std::fs::File::create(dir.path().join(PROFILE_LOCK))?;
    lock.try_lock().map_err(|e| match e {
        std::fs::TryLockError::Error(e) => e,
        std::fs::TryLockError::WouldBlock => std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "the new profile dir's lock is taken",
        ),
    })?;
    // A launch that stalled between creating the lock file and locking it can
    // find that a sweep took the directory as stale and removed it; the lock
    // then holds an unlinked file. Refuse the launch rather than start Chrome
    // in a directory that is gone.
    if !dir.path().join(PROFILE_LOCK).is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the new profile dir was removed before it was locked",
        ));
    }
    Ok(Profile { _lock: lock, dir })
}

/// Removes this user's profile dirs that no running browser holds, left by
/// a crash or a kill: each `fleetify-browser-*` directory in `root` older
/// than `ages.fresh` whose lock file this call can lock, or that has no lock
/// file and is older than `ages.unlocked`. A symlink is never followed or
/// removed, a directory another user owns is left (on Windows the temp dir
/// is the user's own), and `keep`, this launch's dir, stays. Best-effort:
/// whatever it can't read or remove is left as it is.
fn sweep_stale_profiles(root: &Path, keep: &Path, ages: SweepAges) {
    let Ok(mine) = std::fs::metadata(keep) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let named = entry
            .file_name()
            .to_string_lossy()
            .starts_with(PROFILE_PREFIX);
        if !named || path == keep {
            continue;
        }
        // symlink_metadata: a symlink is a symlink here, not its target.
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_dir() || !same_owner(&meta, &mine) {
            continue;
        }
        if profile_is_stale(&path, &meta, ages) {
            // Held while the dir goes, so a launcher that takes its lock
            // after the probe above finds the dir gone, not half removed.
            let _held = match std::fs::File::open(path.join(PROFILE_LOCK)) {
                Ok(lock) if lock.try_lock().is_ok() => Some(lock),
                Ok(_) => continue,
                Err(_) => None,
            };
            if let Err(e) = std::fs::remove_dir_all(&path) {
                tracing::debug!(target: "browser", "couldn't remove a stale profile dir: {e}");
            }
        }
    }
}

/// Whether no browser holds the profile dir at `dir`: it is older than
/// `ages.fresh`, and its lock file can be locked, or it has none and is
/// older than `ages.unlocked`. A dir whose age can't be read is left.
fn profile_is_stale(dir: &Path, meta: &std::fs::Metadata, ages: SweepAges) -> bool {
    let Some(age) = meta
        .modified()
        .ok()
        .and_then(|modified| modified.elapsed().ok())
    else {
        return false;
    };
    if age < ages.fresh {
        return false;
    }
    match std::fs::File::open(dir.join(PROFILE_LOCK)) {
        Ok(lock) => lock.try_lock().is_ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => age >= ages.unlocked,
        Err(_) => false,
    }
}

/// Whether two files have the same owner. On Windows the temp dir is the
/// user's own, so every entry in it counts as theirs.
fn same_owner(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        a.uid() == b.uid()
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        true
    }
}

/// How the shared Chromium is launched, with its profile in `profile`.
fn launch_config(profile: &Path) -> BrowserConfigBuilder {
    // Chrome 132+ dropped the old `--headless`; it hangs the CDP handshake
    // on Chrome 149. The new headless mode (`--headless=new`) connects.
    //
    // No port is set, so chromiumoxide passes `--remote-debugging-port=0`:
    // CDP listens on a loopback TCP port the OS picks. Moving CDP to a pipe
    // (`--remote-debugging-pipe`) needs a pipe transport chromiumoxide
    // doesn't have yet, and is a planned follow-up.
    //
    // chromiumoxide tells Chrome to ignore certificate errors by default;
    // `respect_https_errors` keeps Chrome's normal TLS checks.
    BrowserConfig::builder()
        .new_headless_mode()
        .respect_https_errors()
        .user_data_dir(profile)
        .window_size(VIEW_W, VIEW_H)
}

/// Launch Chromium on first use + start the frame loop. Idempotent.
async fn ensure() -> Result<()> {
    let mut g = state().lock().await;
    if g.is_some() {
        return Ok(());
    }
    // A new profile dir for each launch (see new_profile_dir). It lives in
    // `Inner`, so it goes when the browser does. Dirs earlier runs left
    // behind (a crash, a kill) are swept in the background.
    let profile = new_profile_dir().map_err(|e| anyhow!("browser profile dir: {e}"))?;
    {
        let keep = profile.path().to_path_buf();
        tokio::task::spawn_blocking(move || {
            sweep_stale_profiles(&std::env::temp_dir(), &keep, SWEEP_AGES);
        });
    }

    let config = launch_config(profile.path())
        .build()
        .map_err(|e| anyhow!("browser config: {e}"))?;
    tracing::info!(target: "browser", "launching headless Chromium…");
    let (browser, mut handler) = Browser::launch(config).await.map_err(|e| {
        tracing::error!(target: "browser", "launch failed: {e}");
        anyhow!("could not launch Chrome ({e}) — is Google Chrome / Chromium installed?")
    })?;
    tracing::info!(target: "browser", "Chromium launched");
    let handler = tokio::spawn(async move { while handler.next().await.is_some() {} });
    let page = browser
        .new_page("about:blank")
        .await
        .map_err(|e| anyhow!("open page: {e}"))?;

    // Present as dark + non-automated: emulate prefers-color-scheme:dark so
    // sites with a dark theme (Google, GitHub, …) render dark like Cursor's
    // browser, and scrub the residual `navigator.webdriver` flag on every
    // document. Both are best-effort — a failure here just means a lighter /
    // slightly more bot-detectable page, never a broken browser.
    {
        use chromiumoxide::cdp::browser_protocol::emulation::{
            MediaFeature, SetEmulatedMediaParams,
        };
        use chromiumoxide::cdp::browser_protocol::network::SetUserAgentOverrideParams;
        use chromiumoxide::cdp::browser_protocol::page::AddScriptToEvaluateOnNewDocumentParams;
        let _ = page
            .execute(
                SetEmulatedMediaParams::builder()
                    .features(vec![MediaFeature {
                        name: "prefers-color-scheme".to_string(),
                        value: "dark".to_string(),
                    }])
                    .build(),
            )
            .await;
        if let Ok(p) = AddScriptToEvaluateOnNewDocumentParams::builder()
            .source("Object.defineProperty(navigator,'webdriver',{get:()=>undefined});")
            .build()
        {
            let _ = page.execute(p).await;
        }
        // Override the "HeadlessChrome" UA with the matching desktop-Chrome
        // string so bot-detecting sites serve the full page instead of a
        // stripped one (see CHROME_UA). Best-effort, like the emulation above.
        if let Ok(ua) = SetUserAgentOverrideParams::builder()
            .user_agent(CHROME_UA.to_string())
            .build()
        {
            let _ = page.execute(ua).await;
        }
    }

    // Sharp retina frames: screenshot the page at its panel-matched device
    // surface (× dpr). A CDP screencast only streams CSS-px frames, which the
    // retina panel then upscales × dpr → blurry; a screenshot captures the
    // full device-pixel surface → crisp, and fills the panel (the device
    // metrics already match the panel aspect). ~20 fps keeps scroll/typing
    // reasonably smooth; idle ticks (no panel watching) are skipped.
    let fpage = page.clone();
    let frames = tokio::spawn(async move {
        loop {
            tokio::time::sleep(FRAME_INTERVAL).await;
            if frame_tx().receiver_count() == 0 {
                continue;
            }
            // The first capture after launch can hang until the first paint;
            // the timeout keeps the loop alive instead of wedging forever.
            let shot = tokio::time::timeout(
                Duration::from_secs(3),
                fpage.screenshot(
                    ScreenshotParams::builder()
                        .format(CaptureScreenshotFormat::Jpeg)
                        .quality(88)
                        .capture_beyond_viewport(false)
                        .build(),
                ),
            )
            .await;
            if let Ok(Ok(bytes)) = shot {
                let b = Arc::new(bytes);
                *last_frame().lock().await = Some(b.clone());
                let _ = frame_tx().send(b);
            }
        }
    });

    // URL poller — broadcasts whenever the page's URL changes (agent
    // navigate / link click / redirect) so the panel can mirror it. Skips the
    // CDP round-trip when nothing is subscribed to URL changes (idle panel),
    // mirroring the frames loop's receiver-count gate.
    let upage = page.clone();
    let urls = tokio::spawn(async move {
        let mut last = String::new();
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if url_tx().receiver_count() == 0 {
                continue;
            }
            if let Ok(Some(mut u)) = upage.url().await {
                // Defensive: never broadcast a panel-internal sentinel fragment.
                if let Some(i) = u.find("#__fleet") {
                    u.truncate(i);
                }
                if !u.is_empty() && u != "about:blank" && u != last {
                    last = u.clone();
                    let _ = url_tx().send(u);
                }
            }
        }
    });

    *g = Some(Inner {
        browser,
        profile,
        page,
        handler,
        frames,
        urls,
    });
    touch_activity();
    drop(g); // release the state lock before spawning the watchdog

    // Idle-shutdown watchdog. Reclaims Chrome's ~300-600 MB once the panel is
    // closed AND no agent has driven the page for IDLE_SHUTDOWN. It holds the
    // state lock across teardown so a concurrent `ensure()` can't launch a
    // second Chrome mid-close. Exactly one runs at a time: `ensure()` only
    // builds `Inner` (and this task) when state was None, and the task
    // returns after tearing down — the next `page()` re-launches lazily.
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(IDLE_CHECK).await;
            if frame_tx().receiver_count() > 0
                || url_tx().receiver_count() > 0
                || idle_for() < IDLE_SHUTDOWN
            {
                continue;
            }
            let mut g = state().lock().await;
            // Re-check under the lock: a panel may have attached or an op may
            // have touched the browser between waking and acquiring the lock.
            if frame_tx().receiver_count() > 0
                || url_tx().receiver_count() > 0
                || idle_for() < IDLE_SHUTDOWN
            {
                continue;
            }
            if let Some(inner) = g.take() {
                teardown(inner).await;
                tracing::info!(
                    target: "browser",
                    "idle {IDLE_SHUTDOWN:?} with no watchers — closed headless Chromium to reclaim memory"
                );
            }
            return;
        }
    });
    Ok(())
}

/// Closes the browser and removes its profile dir. The pollers stop first
/// (they reference the page). Then Chrome is asked to close and given
/// [`CLOSE_WAIT`] to exit, and killed if it hasn't, with another wait, so
/// the dir goes only once Chrome no longer writes to it. Every step is
/// bounded, so an unresponsive Chrome can't wedge the caller, which holds
/// the state lock.
async fn teardown(inner: Inner) {
    let Inner {
        browser,
        profile,
        page,
        handler,
        frames,
        urls,
    } = inner;
    // Dropped in reverse order if this future is cancelled while Chrome
    // stops: the handler's task is aborted, then the browser goes, and the
    // profile dir is removed last.
    let profile = profile;
    let _handler = AbortOnDrop(handler.abort_handle());
    let mut browser = browser;
    frames.abort();
    urls.abort();
    drop(page);
    stop_chrome(&mut browser).await;
    handler.abort();
    drop(browser);
    drop(profile);
}

/// Aborts its task when dropped.
struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What [`stop_chrome`] does to the Chrome process: chromiumoxide's
/// [`Browser`], or a test's stand-in.
trait ChromeProcess {
    /// Asks Chrome to close (CDP `Browser.close`).
    async fn ask_to_close(&mut self);
    /// Waits for the process to exit: whether it did.
    async fn wait_for_exit(&mut self) -> bool;
    /// Kills the process.
    async fn kill_now(&mut self);
}

impl ChromeProcess for Browser {
    async fn ask_to_close(&mut self) {
        let _ = self.close().await;
    }
    async fn wait_for_exit(&mut self) -> bool {
        self.wait().await.is_ok()
    }
    async fn kill_now(&mut self) {
        let _ = self.kill().await;
    }
}

/// Stops Chrome: asks it to close and gives it [`CLOSE_WAIT`] to exit, and
/// kills it if it hasn't, with another wait. Each of the four steps is
/// bounded by [`CLOSE_WAIT`], the kill too: the idle watchdog runs this
/// holding the state lock, so a hung step would wedge every browser call.
async fn stop_chrome<P: ChromeProcess>(chrome: &mut P) {
    let _ = tokio::time::timeout(CLOSE_WAIT, chrome.ask_to_close()).await;
    let exited = matches!(
        tokio::time::timeout(CLOSE_WAIT, chrome.wait_for_exit()).await,
        Ok(true)
    );
    if !exited {
        let _ = tokio::time::timeout(CLOSE_WAIT, chrome.kill_now()).await;
        let _ = tokio::time::timeout(CLOSE_WAIT, chrome.wait_for_exit()).await;
    }
}

/// Closes the shared browser if it is running, and removes its profile dir
/// ([`teardown`]). The shell calls it when the app exits, so Chrome doesn't
/// outlive the app.
pub async fn shutdown() {
    let mut g = state().lock().await;
    if let Some(inner) = g.take() {
        teardown(inner).await;
        tracing::info!(target: "browser", "closed headless Chromium at exit");
    }
}

/// Clone the live page handle (lazy-launching the browser first).
async fn page() -> Result<Page> {
    ensure().await?;
    touch_activity();
    let g = state().lock().await;
    Ok(g.as_ref().expect("ensured").page.clone())
}

async fn snapshot(p: &Page) -> Value {
    let url = p.url().await.ok().flatten().unwrap_or_default();
    let title = p.get_title().await.ok().flatten().unwrap_or_default();
    json!({ "url": url, "title": title })
}

/// Whether the agent may read from, or run script in, the page at `url`. A
/// page can navigate itself, and no `navigate` call checked where it went,
/// so the tools that return page content check the URL it is on now against
/// the URL policy ([`browser_url::check_page_navigation`]). No URL yet is
/// the blank start page.
///
/// Follow-up: this checks the page's own URL only. The headless page's
/// frames and sub-requests aren't checked; frame-level checks or CDP
/// `Fetch` interception would cover them.
fn readable(url: Option<&str>) -> Result<()> {
    let Some(raw) = url.filter(|u| !u.is_empty()) else {
        return Ok(());
    };
    let url = url::Url::parse(raw).map_err(|_| anyhow!("the current page has no usable URL"))?;
    browser_url::check_page_navigation(&url)
        .map_err(|e| anyhow!("the current page can't be read: {e}"))
}

/// The live page, once [`readable`] allows the URL it is on.
async fn readable_page() -> Result<Page> {
    // Tests stand in a page URL here: they have no Chrome to launch.
    #[cfg(test)]
    if let Some(url) = tests::stand_in_page_url() {
        readable(Some(&url))?;
        return Err(anyhow!("no browser in this test"));
    }
    let p = page().await?;
    readable(p.url().await.ok().flatten().as_deref())?;
    Ok(p)
}

pub async fn navigate(url: &str) -> Result<Value> {
    // The URL policy (services::browser_url) comes first, for the panel and
    // for CDP alike, so a refused URL never launches or moves either.
    let url = browser_url::check_open(url).map_err(|e| anyhow!("navigate refused: {e}"))?;
    let url = url.as_str();
    tracing::info!(target: "browser", "navigate -> {url}");
    // Prefer the panel's native webview (real engine ⇒ reaches WAF-protected
    // pages a headless Chromium is blocked on). Falls back to CDP when no
    // panel page is open.
    if let Some((u, t)) = navigate_embedded(url).await {
        tracing::info!(target: "browser", "navigated (panel): {u}");
        return Ok(json!({ "url": u, "title": t, "source": "panel" }));
    }
    let p = page().await?;
    p.goto(url).await.map_err(|e| {
        tracing::error!(target: "browser", "goto failed: {e}");
        anyhow!("navigate: {e}")
    })?;
    let _ = p.wait_for_navigation().await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let snap = snapshot(&p).await;
    tracing::info!(target: "browser", "navigated: {snap}");
    Ok(snap)
}

pub async fn back() -> Result<Value> {
    let p = page().await?;
    let _ = p.evaluate("history.back()").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(snapshot(&p).await)
}

pub async fn forward() -> Result<Value> {
    let p = page().await?;
    let _ = p.evaluate("history.forward()").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(snapshot(&p).await)
}

pub async fn reload() -> Result<Value> {
    let p = page().await?;
    p.reload().await.map_err(|e| anyhow!("reload: {e}"))?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    Ok(snapshot(&p).await)
}

pub async fn read(format: &str) -> Result<Value> {
    // Prefer the page the USER actually has open in the panel (native
    // webview). It's a real browser engine, so it has whatever the user
    // loaded — including pages a headless Chromium would be WAF-blocked on.
    // Falls through to the CDP page when no panel page is open.
    if format != "html" {
        if let Some(ep) = read_embedded().await {
            readable(Some(&ep.url))?;
            let raw = ep.text;
            let content: String = raw.chars().take(40_000).collect();
            let truncated = content.len() < raw.len();
            return Ok(json!({
                "format": "text",
                "content": content,
                "truncated": truncated,
                "url": ep.url,
                "title": ep.title,
                "source": "panel",
            }));
        }
    }
    let p = readable_page().await?;
    let raw = if format == "html" {
        p.content().await.map_err(|e| anyhow!("content: {e}"))?
    } else {
        p.evaluate("document.body ? document.body.innerText : ''")
            .await
            .map_err(|e| anyhow!("read text: {e}"))?
            .into_value::<String>()
            .unwrap_or_default()
    };
    let content: String = raw.chars().take(40_000).collect();
    let truncated = content.len() < raw.len();
    Ok(json!({ "format": format, "content": content, "truncated": truncated, "source": "cdp" }))
}

pub async fn click_selector(selector: &str) -> Result<Value> {
    let p = page().await?;
    let el = p
        .find_element(selector)
        .await
        .map_err(|e| anyhow!("no element for selector {selector:?}: {e}"))?;
    el.click().await.map_err(|e| anyhow!("click: {e}"))?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(json!({ "clicked": selector }))
}

pub async fn fill_selector(selector: &str, value: &str) -> Result<Value> {
    let p = page().await?;
    let el = p
        .find_element(selector)
        .await
        .map_err(|e| anyhow!("no element for selector {selector:?}: {e}"))?;
    let _ = el.click().await;
    el.type_str(value).await.map_err(|e| anyhow!("type: {e}"))?;
    Ok(json!({ "filled": selector }))
}

/// Inspector hover: the element under (x, y) in CSS-viewport coords →
/// `{ selector, tag, rect }`. The panel draws a highlight box from `rect`.
pub async fn hover_at(x: f64, y: f64) -> Result<Value> {
    let p = page().await?;
    let js = format!("{}({x},{y})", INSPECT_FN);
    let v = p
        .evaluate(js)
        .await
        .map_err(|e| anyhow!("hover: {e}"))?
        .into_value::<Value>()
        .unwrap_or(Value::Null);
    Ok(v)
}

/// Inspector pick: like `hover_at` but returns the full rich payload — same
/// shape as `inspect_selector`, resolved by point instead of selector.
pub async fn pick_at(x: f64, y: f64) -> Result<Value> {
    let p = page().await?;
    let js = format!("{ELEMENT_INFO_JS}(document.elementFromPoint({x},{y}))");
    let v = p
        .evaluate(js)
        .await
        .map_err(|e| anyhow!("pick: {e}"))?
        .into_value::<Value>()
        .unwrap_or(Value::Null);
    Ok(v)
}

/// Agent-facing `inspect` tool: rich element info for the first match of a
/// CSS selector on the shared page. Errors when nothing matches so the agent
/// gets a real signal instead of a silent null.
pub async fn inspect_selector(selector: &str) -> Result<Value> {
    let p = readable_page().await?;
    let sel = serde_json::to_string(selector).map_err(|e| anyhow!("selector: {e}"))?;
    let js = format!("{ELEMENT_INFO_JS}(document.querySelector({sel}))");
    let v = p
        .evaluate(js)
        .await
        .map_err(|e| anyhow!("inspect: {e}"))?
        .into_value::<Value>()
        .unwrap_or(Value::Null);
    if v.is_null() {
        return Err(anyhow!("no element matches selector: {selector}"));
    }
    Ok(v)
}

/// In-page helper for hover only: resolve the element at a point to a
/// stable-ish CSS selector + bounding rect. Deliberately light — it runs on
/// every mousemove; picks and the agent's `inspect` use `ELEMENT_INFO_JS`.
const INSPECT_FN: &str = r#"(function(x,y){
  var el=document.elementFromPoint(x,y);
  if(!el)return null;
  function sel(e){
    if(e.id)return e.tagName.toLowerCase()+'#'+e.id;
    var c='';
    if(e.classList&&e.classList.length)c='.'+Array.prototype.slice.call(e.classList,0,2).join('.');
    var t=e.tagName.toLowerCase()+c;
    if(e.parentElement&&document.querySelectorAll(t).length>1){
      var sibs=Array.prototype.filter.call(e.parentElement.children,function(s){return s.tagName===e.tagName;});
      if(sibs.length>1)t+=':nth-of-type('+(sibs.indexOf(e)+1)+')';
    }
    return t;
  }
  var r=el.getBoundingClientRect();
  return {selector:sel(el),tag:el.tagName.toLowerCase(),rect:{x:r.left,y:r.top,w:r.width,h:r.height}};
})"#;

/// Rich element info, given an Element: selector path, xpath, rect, key
/// attributes, curated computed styles, and React/Vue component + dev source
/// when detectable. The payload shape matches what the embedded Browser
/// pane's picker captures — keep in lockstep with `SELECT_JS` in
/// `src-tauri/src/shell/ipc/mod.rs`.
const ELEMENT_INFO_JS: &str = r#"(function (el) {
  if (!el || el.nodeType !== 1) return null;
  function cssPath(e) {
    if (!e) return '';
    if (e.id) return '#' + e.id;
    var parts = [];
    while (e && e.nodeType === 1 && parts.length < 5) {
      var sel = e.nodeName.toLowerCase();
      if (e.className && typeof e.className === 'string') {
        var c = e.className.trim().split(/\s+/).slice(0, 2).join('.');
        if (c) sel += '.' + c;
      }
      var p = e.parentNode;
      if (p && p.children) {
        var sibs = Array.prototype.filter.call(p.children, function (s) { return s.nodeName === e.nodeName; });
        if (sibs.length > 1) sel += ':nth-of-type(' + (sibs.indexOf(e) + 1) + ')';
      }
      parts.unshift(sel);
      e = p;
    }
    return parts.join(' > ');
  }
  function xPath(e) {
    if (!e || e.nodeType !== 1) return '';
    var parts = [], anchored = false;
    while (e && e.nodeType === 1) {
      if (e.id) { parts.unshift('*[@id="' + e.id + '"]'); anchored = true; break; }
      var idx = 1, sib = e.previousElementSibling;
      while (sib) { if (sib.nodeName === e.nodeName) idx++; sib = sib.previousElementSibling; }
      parts.unshift(e.nodeName.toLowerCase() + '[' + idx + ']');
      e = e.parentElement;
    }
    return (anchored ? '//' : '/') + parts.join('/');
  }
  function attrInfo(e) {
    try {
      var out = {}, keep = ['id', 'class', 'data-testid', 'aria-label', 'role', 'name', 'type', 'placeholder', 'href', 'src', 'alt', 'title', 'for'];
      for (var i = 0; i < keep.length; i++) {
        var v = e.getAttribute && e.getAttribute(keep[i]);
        if (v) out[keep[i]] = String(v).slice(0, 200);
      }
      if (e.tagName === 'INPUT' && e.type !== 'password' && e.value) out.value = String(e.value).slice(0, 120);
      return out;
    } catch (_) { return null; }
  }
  function styleInfo(e) {
    try {
      var cs = getComputedStyle(e), out = {};
      var keys = ['display', 'position', 'width', 'height', 'padding', 'margin', 'color', 'background-color', 'font-size', 'font-weight', 'line-height', 'text-align', 'border', 'border-radius', 'gap', 'flex-direction', 'justify-content', 'align-items', 'opacity', 'overflow', 'z-index'];
      for (var i = 0; i < keys.length; i++) {
        var v = cs.getPropertyValue(keys[i]);
        if (!v || v === 'auto' || v === 'normal' || v === 'none' || v === 'visible' || v === 'static' || v === 'stretch' || v === '1' || v === '0px' || v === 'rgba(0, 0, 0, 0)' || v.indexOf('0px none') === 0 || v.indexOf('0px 0px') === 0) continue;
        out[keys[i]] = v;
      }
      return out;
    } catch (_) { return null; }
  }
  function frameworkInfo(e) {
    try {
      var node = e, key = null, hop = 0, k;
      while (node && hop < 4 && !key) {
        for (k in node) { if (k.indexOf('__reactFiber$') === 0) { key = k; break; } }
        if (!key) { node = node.parentElement; hop++; }
      }
      if (key) {
        var f = node[key], names = [], src = null, guard = 0, t, n, s, fn, i2;
        while (f && guard < 60) {
          t = f.type; n = null;
          if (typeof t === 'function') n = t.displayName || t.name || null;
          else if (t && typeof t === 'object') n = t.displayName || (t.render && (t.render.displayName || t.render.name)) || null;
          if (n && n !== 'Fragment' && names.indexOf(n) < 0 && names.length < 6) names.push(n);
          if (!src && f._debugSource) {
            s = f._debugSource; fn = String(s.fileName || '').replace(/\\/g, '/');
            i2 = fn.indexOf('/src/');
            if (i2 >= 0) fn = fn.slice(i2 + 1);
            src = fn + (s.lineNumber ? ':' + s.lineNumber : '');
          }
          f = f.return; guard++;
        }
        if (names.length || src) return { component: names[0] || null, tree: names, source: src };
      }
      var v = e.__vueParentComponent || (e.parentElement && e.parentElement.__vueParentComponent);
      if (v) {
        var vn = [], c = v, g = 0, ty, n2, vsrc = null;
        while (c && g < 10) {
          ty = c.type || {}; n2 = ty.name || ty.__name || null;
          if (n2 && vn.indexOf(n2) < 0 && vn.length < 6) vn.push(n2);
          if (!vsrc && ty.__file) vsrc = ty.__file;
          c = c.parent; g++;
        }
        if (vn.length || vsrc) return { component: vn[0] || null, tree: vn, source: vsrc };
      }
    } catch (_) {}
    return null;
  }
  var r = el.getBoundingClientRect();
  var info = {
    selector: cssPath(el),
    xpath: xPath(el),
    tag: el.nodeName.toLowerCase(),
    text: (el.innerText || el.textContent || '').trim().slice(0, 2000),
    url: location.href,
    rect: { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) },
    html: String(el.outerHTML || '').slice(0, 1500)
  };
  var a = attrInfo(el); if (a && Object.keys(a).length) info.attrs = a;
  var st = styleInfo(el); if (st && Object.keys(st).length) info.styles = st;
  var fw = frameworkInfo(el);
  if (fw) {
    if (fw.component) info.component = fw.component;
    if (fw.tree && fw.tree.length) info.componentTree = fw.tree;
    if (fw.source) info.source = fw.source;
  }
  return info;
})"#;

pub async fn eval(script: &str) -> Result<Value> {
    let p = readable_page().await?;
    let v = p
        .evaluate(script)
        .await
        .map_err(|e| anyhow!("eval: {e}"))?
        .into_value::<Value>()
        .unwrap_or(Value::Null);
    Ok(json!({ "result": v }))
}

pub async fn screenshot_b64() -> Result<String> {
    let p = readable_page().await?;
    let bytes = p
        .screenshot(
            ScreenshotParams::builder()
                .format(CaptureScreenshotFormat::Png)
                .build(),
        )
        .await
        .map_err(|e| anyhow!("screenshot: {e}"))?;
    use base64::Engine as _;
    Ok(base64::engine::general_purpose::STANDARD.encode(&bytes))
}

// ── User input forwarding (panel → CDP) ──────────────────────────────

pub async fn click_xy(x: f64, y: f64) -> Result<()> {
    let p = page().await?;
    for ty in [
        DispatchMouseEventType::MousePressed,
        DispatchMouseEventType::MouseReleased,
    ] {
        let ev = DispatchMouseEventParams::builder()
            .r#type(ty)
            .x(x)
            .y(y)
            .button(MouseButton::Left)
            .click_count(1)
            .build()
            .map_err(|e| anyhow!("mouse event: {e}"))?;
        p.execute(ev).await.map_err(|e| anyhow!("dispatch: {e}"))?;
    }
    Ok(())
}

pub async fn scroll(x: f64, y: f64, delta_y: f64) -> Result<()> {
    let p = page().await?;
    let ev = DispatchMouseEventParams::builder()
        .r#type(DispatchMouseEventType::MouseWheel)
        .x(x)
        .y(y)
        .delta_x(0.0)
        .delta_y(delta_y)
        .build()
        .map_err(|e| anyhow!("wheel event: {e}"))?;
    p.execute(ev).await.map_err(|e| anyhow!("dispatch: {e}"))?;
    Ok(())
}

pub async fn type_text(text: &str) -> Result<()> {
    let p = page().await?;
    let ev = InsertTextParams::builder()
        .text(text)
        .build()
        .map_err(|e| anyhow!("insert text: {e}"))?;
    p.execute(ev).await.map_err(|e| anyhow!("dispatch: {e}"))?;
    Ok(())
}

/// A handful of named keys the panel forwards (Enter / Backspace / Tab /
/// arrows). Plain characters go through `type_text`.
pub async fn key(name: &str) -> Result<()> {
    let (key, code, vk) = match name {
        "Enter" => ("Enter", "Enter", 13),
        "Backspace" => ("Backspace", "Backspace", 8),
        "Tab" => ("Tab", "Tab", 9),
        "ArrowLeft" => ("ArrowLeft", "ArrowLeft", 37),
        "ArrowUp" => ("ArrowUp", "ArrowUp", 38),
        "ArrowRight" => ("ArrowRight", "ArrowRight", 39),
        "ArrowDown" => ("ArrowDown", "ArrowDown", 40),
        _ => return Ok(()),
    };
    let p = page().await?;
    for ty in [DispatchKeyEventType::KeyDown, DispatchKeyEventType::KeyUp] {
        let ev = DispatchKeyEventParams::builder()
            .r#type(ty)
            .key(key)
            .code(code)
            .windows_virtual_key_code(vk)
            .build()
            .map_err(|e| anyhow!("key event: {e}"))?;
        p.execute(ev)
            .await
            .map_err(|e| anyhow!("key dispatch: {e}"))?;
    }
    Ok(())
}

/// Dispatch one named action (agent tool path → `/api/internal/browser/action`).
pub async fn action(name: &str, args: &Value) -> Result<Value> {
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("");
    match name {
        "navigate" => navigate(s("url")).await,
        "read_page" => {
            read(if s("format").is_empty() {
                "text"
            } else {
                s("format")
            })
            .await
        }
        "click" => click_selector(s("selector")).await,
        "fill" => fill_selector(s("selector"), s("value")).await,
        "inspect" => inspect_selector(s("selector")).await,
        "back" => back().await,
        "forward" => forward().await,
        "reload" => reload().await,
        "eval" => eval(s("script")).await,
        "screenshot" => Ok(json!({ "format": "png", "image_base64": screenshot_b64().await? })),
        other => Err(anyhow!("unknown action: {other}")),
    }
}

#[cfg(test)]
mod tests {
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
}
