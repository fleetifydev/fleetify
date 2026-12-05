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

pub mod url_policy;

mod actions;
mod input;
mod launch;
mod page;
mod profile;

pub use actions::*;
pub use input::*;
pub use launch::*;
pub use page::*;
use profile::*;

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

#[cfg(test)]
mod tests;
