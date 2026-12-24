//! Plugin icons, inlined as `data:` URIs.
//!
//! Manifests point `icon` at a remote image, almost always the Iconify API.
//! The renderer used to hand that URL straight to an `<img>`, which means the
//! WebView fetched it. Iconify's CDN answers WebKitGTK (the Linux WebView) with
//! a Cloudflare 403 block page: a browser-looking User-Agent on a non-browser
//! TLS stack trips its bot rule. Every card then rendered an empty tile.
//!
//! The backend's own HTTP client is not blocked, so it fetches the image and
//! rewrites `icon` to a `data:` URI (already allowed by the CSP's `img-src`).
//! The WebView makes no third-party request at all, and icons survive offline.
//!
//! The rule that keeps it so: once [`inline_all`] returns, every `icon` is a
//! `data:` URI or `None`, never a URL. An icon that is not inlined shows an
//! expired cached copy if there is one; otherwise it is dropped, and the
//! renderer draws its fallback glyph. The URL is never the fallback. The
//! WebView would load it itself, with its own DNS and with any cookies for
//! the host, and follow any redirect, since the CSP lets it load any https
//! image. A host can fail the backend's fetch on purpose, telling the backend
//! apart by its User-Agent, and then send the WebView to an internal address
//! the backend would never dial.
//!
//! A catalog load fetches each distinct icon URL once, a few at a time, and
//! waits at most `INLINE_BUDGET` for them. An icon still downloading then
//! shows an expired cached copy, or nothing, for that load, and the download
//! goes on to fill the cache for the next one.
//!
//! Manifests are third-party input, so the fetch is fenced in. The client
//! dials only addresses `is_public_ip` accepts, vetted inside its own DNS
//! resolver so nothing is checked first and resolved again later. It never
//! uses a proxy and never follows a redirect, and a URL that just failed is
//! left alone for `FAILURE_TTL` instead of stalling every catalog load. A URL
//! whose host the resolver refused is left alone as long, without a lookup.
//!
//! One residual risk: a NAT64 network-specific prefix (RFC 6052) cannot be
//! told apart from ordinary global unicast, so on a network that translates
//! one, a name can still reach an internal IPv4 address through it.

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime};

use crate::services::fs::atomic_file;

use base64::Engine;
use parking_lot::Mutex;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use sha2::{Digest, Sha256};

use super::types::PluginManifest;

/// Icons are tiny; anything bigger is not an icon.
const MAX_ICON_BYTES: usize = 256 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
/// A lookup still unanswered by now is not worth the rest of `FETCH_TIMEOUT`.
const DNS_TIMEOUT: Duration = Duration::from_secs(3);
/// Icons change far less often than the catalog that references them.
const CACHE_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// How long a URL whose fetch failed is skipped before it is tried again.
const FAILURE_TTL: Duration = Duration::from_secs(600);
/// Most icon fetches one catalog load runs at once.
const ICON_CONCURRENCY: usize = 8;
/// How long a catalog load waits for its icons. A fetch still running then
/// finishes in the background and fills the cache for the next load.
const INLINE_BUDGET: Duration = Duration::from_secs(3);

const ALLOWED_MIME: &[&str] = &[
    "image/svg+xml",
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
];

fn cache_dir() -> PathBuf {
    fleetify_core::fleetify_home()
        .join("marketplace-cache")
        .join("icons")
}

/// The URL to fetch for a manifest `icon`, or `None` when it must not be
/// fetched: already inline, not https, or pointed somewhere a third-party
/// manifest has no business sending the backend (credentials, IP literals,
/// local names). Apart from an inline icon, such an icon is then dropped.
/// An Iconify icon in the old `prefix:name.svg` form comes back as
/// `prefix/name.svg`, where Iconify serves it now.
pub fn fetch_target(icon: &str) -> Option<reqwest::Url> {
    let mut url = reqwest::Url::parse(icon.trim()).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    // Without the root dot: `localhost.` is `localhost`, and `printer.` a
    // single label, however the URL spelled that dot.
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    // IP literals are refused outright; names are vetted again after DNS.
    if host
        .trim_matches(|c| c == '[' || c == ']')
        .parse::<IpAddr>()
        .is_ok()
    {
        return None;
    }
    const LOCAL_SUFFIXES: &[&str] = &[".localhost", ".local", ".internal", ".lan", ".home.arpa"];
    if host == "localhost"
        || !host.contains('.')
        || LOCAL_SUFFIXES.iter().any(|s| host.ends_with(s))
    {
        return None;
    }
    // api.iconify.design answers its old `prefix:name.svg` form with 404; the
    // same icon is at `prefix/name.svg`. Catalogs, and caches of them, still
    // carry the old form.
    if host == "api.iconify.design" {
        let iconify_path = url
            .path()
            .strip_prefix('/')
            .and_then(|rest| rest.split_once(':'))
            .filter(|(prefix, name)| {
                !prefix.is_empty()
                    && !name.is_empty()
                    && !prefix.contains('/')
                    && !name.contains(['/', ':'])
            })
            .map(|(prefix, name)| format!("/{prefix}/{name}"));
        if let Some(path) = iconify_path {
            url.set_path(&path);
        }
    }
    Some(url)
}

/// False for every address a public icon host could not legitimately resolve
/// to. Manifests are third-party input, so the backend must not be steerable
/// at the user's own machine or network. The same line every fetch steered
/// by outside input holds (`fleetify_core::net`).
pub use fleetify_core::net::is_public_ip;

/// `addrs` unchanged when every one is public, otherwise an error. All or
/// nothing: a name that answers with a private address next to public ones
/// is pointing somewhere it should not.
pub(crate) fn public_only(addrs: Vec<SocketAddr>) -> Result<Vec<SocketAddr>, NonPublicAddress> {
    if addrs.is_empty() {
        Err(NonPublicAddress)
    } else if addrs.iter().all(|a| is_public_ip(a.ip())) {
        Ok(addrs)
    } else {
        Err(NonPublicAddress)
    }
}

/// [`public_only`]'s refusal: the icon host resolves to no address at all,
/// or to one [`is_public_ip`] refuses. Unlike a lookup that fails or times
/// out, this is the policy saying no, and it is remembered as a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NonPublicAddress;

impl std::fmt::Display for NonPublicAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the icon host resolves to a non-public address, or to none")
    }
}

impl std::error::Error for NonPublicAddress {}

/// The icon client's DNS resolver. The connector dials exactly the addresses
/// returned here, all vetted by [`public_only`], so a name cannot pass a
/// check on one answer and then be dialled on another (DNS rebinding).
pub(crate) struct PublicOnlyResolver;

impl Resolve for PublicOnlyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(vet_lookup(tokio::net::lookup_host((host, 0))))
    }
}

/// The error type of a reqwest resolver.
type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// [`PublicOnlyResolver`]'s answer: the addresses `lookup` finds, if
/// [`public_only`] passes them. Only that check fails with
/// [`NonPublicAddress`]. A lookup that errors or outlasts `DNS_TIMEOUT` is
/// an ordinary error, so it counts as transient.
async fn vet_lookup<I>(lookup: impl Future<Output = std::io::Result<I>>) -> Result<Addrs, BoxError>
where
    I: Iterator<Item = SocketAddr>,
{
    let found = tokio::time::timeout(DNS_TIMEOUT, lookup)
        .await
        .map_err(|_| "the icon host lookup timed out")??;
    let vetted = public_only(found.collect())?;
    Ok(Box::new(vetted.into_iter()))
}

/// Whether `err` is, or wraps, [`NonPublicAddress`]. reqwest buries a
/// resolver's error a few layers down: in 0.12 that is reqwest's error, then
/// hyper-util's client error, then its connector's "dns error". The whole
/// `source()` chain is searched rather than one assumed layer.
fn is_refusal(err: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(err), |e| e.source()).any(|e| e.is::<NonPublicAddress>())
}

/// What one icon fetch came to. Only `Inlined` gives an icon to show. After
/// any other outcome the icon shows an expired cached copy, or nothing.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The icon, as a `data:` URI.
    Inlined(String),
    /// The fence refused the icon's host. The host is not looked up again
    /// within `FAILURE_TTL`.
    Refused,
    /// Anything else: a timeout, a dead host, an HTTP error or a redirect,
    /// a body that is not an acceptable image. Tried again after
    /// `FAILURE_TTL`.
    Failed,
}

/// The client for icon fetches. Only [`PublicOnlyResolver`] turns names into
/// addresses. There is no proxy, because a proxy would resolve the name
/// itself and dial whatever it found.
fn icon_client() -> Option<reqwest::Client> {
    fleetify_core::tls::http_client_builder()
        .timeout(FETCH_TIMEOUT)
        .user_agent("Fleet-Marketplace/0.1")
        // A redirect could land anywhere, so an icon behind one is not inlined.
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .dns_resolver(Arc::new(PublicOnlyResolver))
        .build()
        .ok()
}

/// URLs whose last fetch failed, and when. A dead or slow icon host then
/// costs one `FETCH_TIMEOUT` per `ttl` instead of one per catalog load.
pub(crate) struct FailureCache {
    ttl: Duration,
    failed: Mutex<HashMap<String, Instant>>,
}

impl FailureCache {
    fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            failed: Mutex::new(HashMap::new()),
        }
    }

    fn is_recent(&self, url: &str, now: Instant) -> bool {
        self.failed
            .lock()
            .get(url)
            .is_some_and(|&at| now.saturating_duration_since(at) < self.ttl)
    }

    fn record(&self, url: &str, now: Instant) {
        let mut failed = self.failed.lock();
        // Expired entries are dead weight: the map holds one TTL's worth.
        failed.retain(|_, at| now.saturating_duration_since(*at) < self.ttl);
        failed.insert(url.to_owned(), now);
    }
}

static FAILURES: LazyLock<FailureCache> = LazyLock::new(|| FailureCache::new(FAILURE_TTL));

/// URLs whose host was refused, and when. Within `FAILURE_TTL` such an icon
/// counts as refused without a fetch, so not even DNS is asked again.
static REFUSALS: LazyLock<FailureCache> = LazyLock::new(|| FailureCache::new(FAILURE_TTL));

/// Encode a fetched body as a `data:` URI, or `None` when it is not an
/// acceptable image. The content type is what rejects a 200-with-HTML block
/// page as firmly as it rejects a 403.
pub fn to_data_uri(content_type: &str, body: &[u8]) -> Option<String> {
    let mime = content_type.split(';').next()?.trim().to_ascii_lowercase();
    if !ALLOWED_MIME.contains(&mime.as_str()) || body.is_empty() || body.len() > MAX_ICON_BYTES {
        return None;
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(body);
    Some(format!("data:{mime};base64,{b64}"))
}

fn cache_path(dir: &Path, url: &str) -> PathBuf {
    let digest = Sha256::digest(url.as_bytes());
    dir.join(format!("{}.txt", super::inventory::hex(&digest)))
}

pub fn read_cached(dir: &Path, url: &str, ttl: Duration) -> Option<String> {
    let path = cache_path(dir, url);
    let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default();
    if age >= ttl {
        return None;
    }
    let uri = std::fs::read_to_string(&path).ok()?;
    uri.starts_with("data:image/").then_some(uri)
}

pub fn write_cached(dir: &Path, url: &str, data_uri: &str) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    // A temp file of this write's own, renamed into place: a reader never
    // sees a half-written file. A failed write is dropped; the icon is
    // fetched again next time.
    let _ = atomic_file::write(
        &cache_path(dir, url),
        data_uri.as_bytes(),
        atomic_file::Access::Inherit,
    );
}

/// Fetch one icon and encode it. Split from [`fetch_target`] so the transport
/// rules can be exercised against a local server.
pub async fn fetch_data_uri(client: &reqwest::Client, url: reqwest::Url) -> Outcome {
    match client.get(url).send().await {
        Ok(resp) => read_icon(resp)
            .await
            .map_or(Outcome::Failed, Outcome::Inlined),
        Err(err) if is_refusal(&err) => Outcome::Refused,
        Err(_) => Outcome::Failed,
    }
}

/// The icon `resp` carries, as a `data:` URI, or `None` when it is not one.
async fn read_icon(mut resp: reqwest::Response) -> Option<String> {
    if !resp.status().is_success()
        || resp
            .content_length()
            .is_some_and(|n| n > MAX_ICON_BYTES as u64)
    {
        return None;
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .to_string();
    // Read with a running cap: Content-Length is optional and can lie.
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_ICON_BYTES {
            return None;
        }
    }
    to_data_uri(&content_type, &body)
}

/// Fetch one icon as a `data:` URI. A URL that failed within `FAILURE_TTL`
/// is not tried again: retrying it would make every catalog load wait out
/// the same failure.
async fn inline_one(client: reqwest::Client, url: reqwest::Url) -> Outcome {
    if FAILURES.is_recent(url.as_str(), Instant::now()) {
        return Outcome::Failed;
    }
    let outcome = fetch_data_uri(&client, url.clone()).await;
    if matches!(outcome, Outcome::Failed) {
        FAILURES.record(url.as_str(), Instant::now());
    }
    outcome
}

/// Whether `icon` is already inline: a `data:` URI, which loads nothing.
/// Only a literal `data:` prefix counts. With anything in front of it, the
/// WebView would read a relative URL instead.
fn is_inline(icon: &str) -> bool {
    icon.starts_with("data:")
}

/// Rewrite every `icon` in `manifests`, in place, to a `data:` URI or to
/// `None`. No icon is left as a URL; the module docs say why.
pub async fn inline_all(manifests: &mut [&mut PluginManifest]) {
    inline_all_in(&cache_dir(), manifests, icon_client()).await;
}

/// [`inline_all`] with the cache directory and the client given. Should the
/// client have failed to build, nothing is fetched, but every icon still
/// goes through [`inline_all_with`], so none is left as a URL.
async fn inline_all_in(
    dir: &Path,
    manifests: &mut [&mut PluginManifest],
    client: Option<reqwest::Client>,
) {
    match client {
        Some(client) => {
            inline_all_with(dir, manifests, |url| inline_one(client.clone(), url)).await;
        }
        None => inline_all_with(dir, manifests, |_| async { Outcome::Failed }).await,
    }
}

/// [`inline_all_in`] with the fetch injected. `fetch` only ever sees a URL
/// that [`fetch_target`] accepted, that has no fresh copy in the cache and
/// whose host was not refused within `FAILURE_TTL`.
///
/// Each distinct URL is fetched once, at most [`ICON_CONCURRENCY`] at a
/// time, and this returns when every fetch is done or [`INLINE_BUDGET`] has
/// passed. Every icon is then a `data:` URI or `None`. An icon not inlined
/// by then (refused, failed, skipped after a recent failure, or still
/// running) gets an expired cached copy if there is one and is otherwise
/// dropped. An icon [`fetch_target`] refuses is dropped, unless it is
/// already inline. The fetches run on a task of their own, so those still
/// running finish anyway and fill the cache, or [`REFUSALS`], for the next
/// load.
async fn inline_all_with<F, Fut>(dir: &Path, manifests: &mut [&mut PluginManifest], fetch: F)
where
    F: Fn(reqwest::Url) -> Fut,
    Fut: Future<Output = Outcome> + Send + 'static,
{
    let mut shown_by: HashMap<reqwest::Url, Vec<usize>> = HashMap::new();
    for (i, m) in manifests.iter_mut().enumerate() {
        let Some(icon) = m.icon.as_deref() else {
            continue;
        };
        if let Some(url) = fetch_target(icon) {
            shown_by.entry(url).or_default().push(i);
        } else if !is_inline(icon) {
            // Refused. As a URL it would send the WebView there instead.
            m.icon = None;
        }
    }
    // Catalog order, so the first icons on the page are fetched first.
    let mut wanted: Vec<_> = shown_by.into_iter().collect();
    wanted.sort_unstable_by_key(|(_, at)| at[0]);

    // What each URL came to so far; `None` until its fetch reports.
    let now = Instant::now();
    let mut outcomes: Vec<_> = wanted
        .iter()
        .map(|(url, _)| match read_cached(dir, url.as_str(), CACHE_TTL) {
            Some(uri) => Some(Outcome::Inlined(uri)),
            None if REFUSALS.is_recent(url.as_str(), now) => Some(Outcome::Refused),
            None => None,
        })
        .collect();
    let fetches: Vec<_> = wanted
        .iter()
        .enumerate()
        .filter(|&(k, _)| outcomes[k].is_none())
        .map(|(k, (url, _))| (k, url.clone(), fetch(url.clone())))
        .collect();
    if !fetches.is_empty() {
        let mut arrived = spawn_fetches(dir.to_path_buf(), fetches);
        let deadline = tokio::time::Instant::now() + INLINE_BUDGET;
        while let Ok(Some((k, outcome))) = tokio::time::timeout_at(deadline, arrived.recv()).await {
            outcomes[k] = Some(outcome);
        }
    }
    for ((url, at), outcome) in wanted.into_iter().zip(outcomes) {
        let icon = match outcome {
            Some(Outcome::Inlined(uri)) => Some(uri),
            // Refused, failed, skipped or still running. An expired copy is
            // local, so it may stand in; without one the icon goes. The URL
            // may not: the WebView would fetch from a host that just refused,
            // failed or stalled the backend, which a host can do on purpose.
            Some(Outcome::Refused | Outcome::Failed) | None => {
                read_cached(dir, url.as_str(), Duration::MAX)
            }
        };
        for i in at {
            manifests[i].icon = icon.clone();
        }
    }
}

/// Run `fetches` on a task of their own, [`ICON_CONCURRENCY`] at a time,
/// caching each icon and recording each refusal as it arrives, and
/// reporting every outcome, with its slot, on the returned channel.
///
/// The task does not stop when the caller stops listening, so a slow icon
/// still lands in the cache, and a slow refusal in [`REFUSALS`]. It ends
/// when the last fetch does, and each real fetch is bounded by
/// `FETCH_TIMEOUT`. A runtime that shuts down drops the task without polling
/// it again, which cancels the fetches; a cache write is synchronous and
/// atomic, so none is left half-done.
fn spawn_fetches<Fut>(
    dir: PathBuf,
    fetches: Vec<(usize, reqwest::Url, Fut)>,
) -> tokio::sync::mpsc::UnboundedReceiver<(usize, Outcome)>
where
    Fut: Future<Output = Outcome> + Send + 'static,
{
    use futures_util::StreamExt;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut done = futures_util::stream::iter(fetches)
            .map(|(k, url, fetch)| async move { (k, url, fetch.await) })
            .buffer_unordered(ICON_CONCURRENCY);
        while let Some((k, url, outcome)) = done.next().await {
            match &outcome {
                Outcome::Inlined(uri) => write_cached(&dir, url.as_str(), uri),
                Outcome::Refused => REFUSALS.record(url.as_str(), Instant::now()),
                Outcome::Failed => {}
            }
            // Fails only once the caller's budget has run out.
            let _ = tx.send((k, outcome));
        }
    });
    rx
}

#[cfg(test)]
mod tests;
