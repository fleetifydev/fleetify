//! Starting the shared Chromium, its frame loop, and stopping it.

use super::*;

/// How long [`teardown`] waits for Chrome at each step: to close, to exit,
/// and to exit after a kill.
pub(super) const CLOSE_WAIT: Duration = Duration::from_secs(3);

/// How the shared Chromium is launched, with its profile in `profile`.
pub(super) fn launch_config(profile: &Path) -> BrowserConfigBuilder {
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
pub(super) async fn ensure() -> Result<()> {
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
pub(super) async fn teardown(inner: Inner) {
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
pub(super) trait ChromeProcess {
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
pub(super) async fn stop_chrome<P: ChromeProcess>(chrome: &mut P) {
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
