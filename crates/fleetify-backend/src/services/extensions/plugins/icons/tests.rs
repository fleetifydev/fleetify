use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"/>"#;

#[test]
fn fetch_target_accepts_a_public_https_icon() {
    let u = fetch_target("https://api.iconify.design/logos:asana-icon.svg").unwrap();
    assert_eq!(u.host_str(), Some("api.iconify.design"));
    // A fully qualified name, root dot included, is still fetchable.
    let u = fetch_target("https://example.com./x.svg").unwrap();
    assert_eq!(u.host_str(), Some("example.com."));
}

/// api.iconify.design answers its old `prefix:name.svg` form with 404,
/// and catalogs (or caches of them) still carry it. The same icon is at
/// `prefix/name.svg`, so that is what gets fetched.
#[test]
fn fetch_target_rewrites_iconifys_old_prefix_name_form() {
    let u = fetch_target("https://api.iconify.design/logos:asana-icon.svg").unwrap();
    assert_eq!(
        u.as_str(),
        "https://api.iconify.design/logos/asana-icon.svg"
    );
    // A query, such as a colour, stays.
    let u = fetch_target("https://api.iconify.design/mdi:home.svg?color=red").unwrap();
    assert_eq!(
        u.as_str(),
        "https://api.iconify.design/mdi/home.svg?color=red"
    );
    // Only Iconify's API, and only that one-segment shape.
    let u = fetch_target("https://example.com/logos:asana-icon.svg").unwrap();
    assert_eq!(u.path(), "/logos:asana-icon.svg");
    let u = fetch_target("https://api.iconify.design/logos/aws.svg").unwrap();
    assert_eq!(u.path(), "/logos/aws.svg");
}

#[test]
fn fetch_target_leaves_inline_and_non_https_icons_alone() {
    assert!(fetch_target("data:image/svg+xml;base64,AAAA").is_none());
    assert!(fetch_target("http://api.iconify.design/logos:aws.svg").is_none());
    assert!(fetch_target("icons/logo.svg").is_none());
    assert!(fetch_target("").is_none());
}

#[test]
fn fetch_target_refuses_hosts_a_manifest_should_not_reach() {
    for bad in [
        "https://127.0.0.1/icon.svg",
        "https://10.0.0.5/icon.svg",
        "https://[::1]/icon.svg",
        "https://localhost/icon.svg",
        "https://LOCALHOST:8765/icon.svg",
        "https://printer.local/icon.svg",
        "https://db.internal/icon.svg",
        "https://user:pw@api.iconify.design/x.svg",
        // A trailing dot (the DNS root) names the same host.
        "https://localhost./i.png",
        "https://localhost../i.png",
        "https://foo.localhost./i.png",
        "https://nas.local./i.png",
        "https://printer./i.png",
        "https://router.lan./i.png",
        // Spellings the URL parser turns into that dot.
        "https://localhost%2e/i.png",
        "https://localhost\u{3002}/i.png",
    ] {
        assert!(fetch_target(bad).is_none(), "{bad} should be refused");
    }
}

#[test]
fn public_only_is_all_or_nothing() {
    let p: SocketAddr = "8.8.8.8:0".parse().unwrap();
    let l: SocketAddr = "127.0.0.1:0".parse().unwrap();
    assert!(public_only(vec![]).is_err());
    assert!(public_only(vec![p, l]).is_err());
    assert_eq!(public_only(vec![p]).unwrap(), vec![p]);
}

#[tokio::test]
async fn resolver_refuses_a_name_that_resolves_to_loopback() {
    let name: reqwest::dns::Name = "localhost".parse().unwrap();
    assert!(PublicOnlyResolver.resolve(name).await.is_err());
}

/// A local TCP listener that counts every connection and hangs up at
/// once, so a fetch through it fails fast and each dial is observable.
async fn hang_up_listener() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let dials = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&dials);
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            drop(conn);
        }
    });
    (addr, dials)
}

/// Whether vetting `found` ended in a refusal. Panics if it was let
/// through, since every caller expects an error.
fn refused(found: Result<Addrs, BoxError>) -> bool {
    match found {
        Ok(_) => panic!("the lookup was let through"),
        Err(err) => is_refusal(&*err),
    }
}

/// Only an answer `public_only` rejects is a refusal. A lookup that
/// fails, or outlasts `DNS_TIMEOUT`, is transient: the icon keeps its
/// URL and is tried again later.
#[tokio::test(start_paused = true)]
async fn the_resolver_refuses_only_a_non_public_answer() {
    type Found = std::vec::IntoIter<SocketAddr>;
    let answer = |ip: &str| -> std::io::Result<Found> {
        Ok(vec![SocketAddr::new(ip.parse().unwrap(), 0)].into_iter())
    };

    assert!(refused(vet_lookup(async { answer("127.0.0.1") }).await));
    assert!(refused(vet_lookup(async { answer("10.0.0.1") }).await));
    let none: std::io::Result<Found> = Ok(Vec::new().into_iter());
    assert!(refused(vet_lookup(async { none }).await));

    let failed: std::io::Result<Found> = Err(std::io::Error::other("no such host"));
    assert!(!refused(vet_lookup(async { failed }).await));
    let started = tokio::time::Instant::now();
    let hung = std::future::pending::<std::io::Result<Found>>();
    assert!(!refused(vet_lookup(hung).await));
    assert_eq!(started.elapsed(), DNS_TIMEOUT);

    let public: Vec<_> = vet_lookup(async { answer("8.8.8.8") })
        .await
        .expect("a public answer passes")
        .collect();
    assert_eq!(public, [SocketAddr::new("8.8.8.8".parse().unwrap(), 0)]);
}

/// The resolver is what the icon client's connector dials through, so a
/// name that resolves to loopback never gets a connection at all.
#[tokio::test]
async fn icon_client_never_dials_a_name_that_resolves_to_loopback() {
    let (addr, dials) = hang_up_listener().await;
    let client = icon_client().unwrap();
    let sent = client
        .get(format!("https://localhost:{}/icon.svg", addr.port()))
        .send()
        .await;
    assert!(sent.is_err());
    assert_eq!(
        dials.load(Ordering::SeqCst),
        0,
        "a loopback address was dialled"
    );
}

/// Past `fetch_target`, the resolver is the policy. Its refusal reaches
/// `inline_one` through reqwest's error, and comes back `Refused`, not
/// `Failed`, without a connection.
#[tokio::test]
async fn inline_one_reports_a_resolver_refusal_as_refused() {
    let (addr, dials) = hang_up_listener().await;
    // `fetch_target` would refuse this name too. `inline_one` is handed
    // it directly, so the resolver is the check that refuses it.
    let url = reqwest::Url::parse(&format!("https://localhost:{}/i.png", addr.port())).unwrap();
    let outcome = inline_one(icon_client().unwrap(), url).await;
    assert_eq!(outcome, Outcome::Refused);
    assert_eq!(
        dials.load(Ordering::SeqCst),
        0,
        "a loopback address was dialled"
    );
}

#[test]
fn to_data_uri_encodes_an_svg() {
    let uri = to_data_uri("image/svg+xml; charset=utf-8", SVG).unwrap();
    let b64 = uri.strip_prefix("data:image/svg+xml;base64,").unwrap();
    let back = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap();
    assert_eq!(back, SVG);
}

#[test]
fn to_data_uri_rejects_the_cloudflare_block_page_and_other_non_images() {
    // What the WebView actually received: `403 text/html`. A proxy that
    // returns the same page with a 200 must be rejected just as firmly.
    assert!(to_data_uri("text/html; charset=UTF-8", b"<html>blocked</html>").is_none());
    assert!(to_data_uri("application/json", b"{}").is_none());
    assert!(to_data_uri("", SVG).is_none());
}

#[test]
fn to_data_uri_rejects_empty_and_oversized_bodies() {
    assert!(to_data_uri("image/png", b"").is_none());
    assert!(to_data_uri("image/png", &vec![0u8; MAX_ICON_BYTES + 1]).is_none());
    assert!(to_data_uri("image/png", &vec![0u8; MAX_ICON_BYTES]).is_some());
}

#[test]
fn cache_round_trips_and_expires() {
    let dir = tempfile::tempdir().unwrap();
    let url = "https://api.iconify.design/logos:aws.svg";
    assert!(read_cached(dir.path(), url, CACHE_TTL).is_none());
    write_cached(dir.path(), url, "data:image/png;base64,AAAA");
    assert_eq!(
        read_cached(dir.path(), url, CACHE_TTL).as_deref(),
        Some("data:image/png;base64,AAAA")
    );
    // Another URL never sees this entry.
    assert!(read_cached(
        dir.path(),
        "https://api.iconify.design/logos:gcp.svg",
        CACHE_TTL
    )
    .is_none());
    // A zero TTL means everything is already stale.
    assert!(read_cached(dir.path(), url, Duration::ZERO).is_none());
}

/// Writers racing on one URL must each put a whole file in place, so a
/// reader sees one complete value or another, never a prefix or a mix.
#[test]
fn write_cached_concurrent_writers_never_expose_partial_files() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let url = "https://api.iconify.design/logos:aws.svg";
    // A length and a filler of its own per writer, so a torn or
    // interleaved file cannot pass for any whole value.
    let values: Vec<String> = (0..16u8)
        .map(|i| {
            let fill = char::from(b'A' + i).to_string();
            let body = fill.repeat((usize::from(i) + 1) * 4096);
            format!("data:image/png;base64,{body}")
        })
        .collect();
    let writers_done = AtomicBool::new(false);
    let torn = std::thread::scope(|s| {
        let reader = s.spawn(|| loop {
            let finished = writers_done.load(Ordering::SeqCst);
            if let Some(got) = read_cached(dir, url, CACHE_TTL) {
                if !values.contains(&got) {
                    return Some(got.len());
                }
            }
            if finished {
                return None;
            }
        });
        let writers: Vec<_> = values
            .iter()
            .map(|v| s.spawn(move || (0..50).for_each(|_| write_cached(dir, url, v))))
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        writers_done.store(true, Ordering::SeqCst);
        reader.join().unwrap()
    });
    assert_eq!(torn, None, "a reader saw a torn file of that many bytes");
    assert!(values.contains(&read_cached(dir, url, CACHE_TTL).unwrap()));
    let left: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "temp files left behind: {left:?}");
}

/// Temp names are unique, so one a failed write leaves behind would never
/// be reused: every failure would add a file.
#[test]
fn write_cached_removes_its_temp_file_when_the_rename_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let url = "https://api.iconify.design/logos:aws.svg";
    // A directory where the cache file belongs, so the rename fails.
    std::fs::create_dir(cache_path(tmp.path(), url)).unwrap();
    write_cached(tmp.path(), url, "data:image/png;base64,AAAA");
    let left: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "temp files left behind: {left:?}");
}

#[test]
fn failure_cache_suppresses_retries_within_ttl() {
    let c = FailureCache::new(Duration::from_secs(600));
    let t0 = Instant::now();
    c.record("https://x.test/i.png", t0);
    assert!(c.is_recent("https://x.test/i.png", t0 + Duration::from_secs(599)));
    assert!(!c.is_recent("https://x.test/i.png", t0 + Duration::from_secs(601)));
    assert!(!c.is_recent("https://y.test/i.png", t0));
}

/// One dead icon host must not cost every catalog load a fresh timeout.
#[tokio::test]
async fn inline_one_skips_the_network_for_a_recently_failed_url() {
    let (addr, dials) = hang_up_listener().await;
    let host = "failing-icons.example";
    // No proxy: an HTTPS_PROXY in the environment would bypass `resolve`.
    let client = fleetify_core::tls::http_client_builder()
        .no_proxy()
        .resolve(host, addr)
        .build()
        .unwrap();
    let icon = format!("https://{host}/logo.svg");
    let url = fetch_target(&icon).unwrap();
    let dir = tempfile::tempdir().unwrap();

    // A connection that drops is transient, not a refusal.
    assert_eq!(inline_one(client.clone(), url).await, Outcome::Failed);
    assert_eq!(dials.load(Ordering::SeqCst), 1);
    assert!(FAILURES.is_recent(&icon, Instant::now()));

    // Within FAILURE_TTL the host is not dialled again, yet an expired
    // copy is still served rather than a blank tile.
    write_expired_copy(dir.path(), &icon, "data:image/png;base64,AAAA");
    let mut m = manifest("failing", &icon);
    inline_all_with(dir.path(), &mut [&mut m], |url| {
        inline_one(client.clone(), url)
    })
    .await;
    assert_eq!(m.icon.as_deref(), Some("data:image/png;base64,AAAA"));
    assert_eq!(dials.load(Ordering::SeqCst), 1);
}

fn manifest(name: &str, icon: &str) -> PluginManifest {
    serde_json::from_value(serde_json::json!({
        "name": name, "version": "1.0.0", "providers": ["claude"], "declares": {},
        "icon": icon,
    }))
    .unwrap()
}

/// A cached copy of `url` that is already past `CACHE_TTL`.
fn write_expired_copy(dir: &Path, url: &str, data_uri: &str) {
    write_cached(dir, url, data_uri);
    std::fs::File::options()
        .write(true)
        .open(cache_path(dir, url))
        .unwrap()
        .set_modified(SystemTime::now() - CACHE_TTL - Duration::from_secs(60))
        .unwrap();
}

#[tokio::test]
async fn inline_all_fetches_each_url_once() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://icons.example.com/shared.svg";
    let uri = to_data_uri("image/svg+xml", SVG).unwrap();
    let mut ms: Vec<_> = (0..3).map(|i| manifest(&format!("p{i}"), icon)).collect();
    let calls = AtomicUsize::new(0);
    let mut refs: Vec<_> = ms.iter_mut().collect();
    inline_all_with(dir.path(), &mut refs, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        let uri = uri.clone();
        async move { Outcome::Inlined(uri) }
    })
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    for m in &ms {
        assert_eq!(m.icon.as_deref(), Some(uri.as_str()));
    }
}

#[tokio::test]
async fn inline_all_uses_a_fresh_cached_copy_without_fetching() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://icons.example.com/cached.svg";
    write_cached(dir.path(), icon, "data:image/png;base64,AAAA");
    let mut m = manifest("cached", icon);
    let calls = AtomicUsize::new(0);
    inline_all_with(dir.path(), &mut [&mut m], |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Outcome::Failed }
    })
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(m.icon.as_deref(), Some("data:image/png;base64,AAAA"));
}

/// The SSRF policy lives in `fetch_target`, ahead of any fetcher: an IP
/// literal never reaches the resolver that would otherwise vet it.
#[tokio::test]
async fn inline_all_only_fetches_what_fetch_target_accepts() {
    let dir = tempfile::tempdir().unwrap();
    let inline = "data:image/png;base64,AAAA";
    let icons = [
        "https://icons.example.com/ok.svg",
        "http://icons.example.com/plain.svg",
        "https://10.0.0.1/i.png",
        "https://localhost/i.png",
        inline,
    ];
    let mut ms: Vec<_> = icons.iter().map(|icon| manifest("p", icon)).collect();
    let asked = Mutex::new(Vec::new());
    let mut refs: Vec<_> = ms.iter_mut().collect();
    inline_all_with(dir.path(), &mut refs, |url| {
        asked.lock().push(url.to_string());
        async { Outcome::Failed }
    })
    .await;
    assert_eq!(*asked.lock(), ["https://icons.example.com/ok.svg"]);
    assert_eq!(ms[4].icon.as_deref(), Some(inline));
}

/// `fetch_target` refuses an IP literal outright. Left as a URL, the
/// icon would send the WebView to that address instead.
#[tokio::test]
async fn inline_all_drops_an_icon_at_a_non_public_ip_literal() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!is_public_ip("10.0.0.1".parse().unwrap()));
    let mut m = manifest("private", "https://10.0.0.1/i.png");
    let calls = AtomicUsize::new(0);
    inline_all_with(dir.path(), &mut [&mut m], |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Outcome::Failed }
    })
    .await;
    assert_eq!(m.icon, None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// Whatever `fetch_target` refuses is dropped, except an icon that is
/// already inline: a `data:` URI loads nothing.
#[tokio::test]
async fn inline_all_drops_every_refused_icon_but_keeps_inline_ones() {
    let dir = tempfile::tempdir().unwrap();
    let refused = [
        "http://icons.example.com/plain.svg",
        "https://[::1]/i.png",
        "https://user:pw@icons.example.com/i.png",
        "https://printer.local/i.png",
        "//10.0.0.1/i.png",
        "icons/logo.svg",
        // Not inline to the WebView: with anything in front of `data:`
        // it reads a relative URL.
        "\u{a0}data:image/png;base64,AAAA",
    ];
    let inline = "data:image/png;base64,AAAA";
    let mut ms: Vec<_> = refused
        .iter()
        .chain([&inline])
        .map(|icon| manifest("p", icon))
        .collect();
    let calls = AtomicUsize::new(0);
    let mut refs: Vec<_> = ms.iter_mut().collect();
    inline_all_with(dir.path(), &mut refs, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Outcome::Failed }
    })
    .await;
    for (icon, m) in refused.iter().zip(&ms) {
        assert_eq!(m.icon, None, "{icon} should be dropped");
    }
    assert_eq!(ms[refused.len()].icon.as_deref(), Some(inline));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// The production wiring end to end. The icon names `localhost` at the
/// port of a listener that counts dials: it is dropped, and nothing is
/// dialled. `fetch_target` refuses `localhost` before any lookup, so this
/// pins that outcome, not the resolver; the resolver's refusal is
/// `inline_one_reports_a_resolver_refusal_as_refused`.
#[tokio::test]
async fn inline_all_drops_a_name_that_resolves_to_loopback_without_dialling() {
    let (addr, dials) = hang_up_listener().await;
    let dir = tempfile::tempdir().unwrap();
    let icon = format!("https://localhost:{}/i.png", addr.port());
    let mut m = manifest("loopback", &icon);
    inline_all_in(dir.path(), &mut [&mut m], icon_client()).await;
    assert_eq!(m.icon, None);
    assert_eq!(
        dials.load(Ordering::SeqCst),
        0,
        "a loopback address was dialled"
    );
}

/// A failed fetch leaves no URL behind either, since a host can fail the
/// backend's fetch on purpose and then redirect the WebView. Without an
/// expired copy the icon is dropped.
#[tokio::test]
async fn inline_all_drops_an_icon_whose_fetch_failed() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://flaky-icons.example/logo.svg";
    let mut m = manifest("flaky", icon);
    inline_all_with(dir.path(), &mut [&mut m], |_| async { Outcome::Failed }).await;
    assert_eq!(m.icon, None);
}

/// Should the icon client ever fail to build, nothing is fetched, yet the
/// icons are settled all the same: a cached copy stays, a URL does not.
#[tokio::test]
async fn inline_all_in_leaves_no_url_without_a_client() {
    let dir = tempfile::tempdir().unwrap();
    let aged = "https://no-client-icons.example/aged.svg";
    write_expired_copy(dir.path(), aged, "data:image/png;base64,AAAA");
    let mut new = manifest("new", "https://no-client-icons.example/new.svg");
    let mut old = manifest("old", aged);
    inline_all_in(dir.path(), &mut [&mut new, &mut old], None).await;
    assert_eq!(new.icon, None);
    assert_eq!(old.icon.as_deref(), Some("data:image/png;base64,AAAA"));
}

/// A refusal is remembered: the next load drops the icon without
/// fetching it, so not even DNS is asked again.
#[tokio::test]
async fn inline_all_drops_a_refused_icon_again_without_fetching() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://rebinding-icons.example/logo.svg";
    let mut first = manifest("first", icon);
    inline_all_with(dir.path(), &mut [&mut first], |_| async {
        Outcome::Refused
    })
    .await;
    assert_eq!(first.icon, None);

    let mut second = manifest("second", icon);
    let calls = AtomicUsize::new(0);
    inline_all_with(dir.path(), &mut [&mut second], |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Outcome::Failed }
    })
    .await;
    assert_eq!(second.icon, None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// An expired copy is a local `data:` URI, so it may stand in for a
/// refused icon. The URL may not.
#[tokio::test]
async fn inline_all_serves_a_refused_icon_from_an_expired_copy() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://refused-icons.example/old.svg";
    write_expired_copy(dir.path(), icon, "data:image/png;base64,AAAA");
    let mut m = manifest("refused", icon);
    inline_all_with(dir.path(), &mut [&mut m], |_| async { Outcome::Refused }).await;
    assert_eq!(m.icon.as_deref(), Some("data:image/png;base64,AAAA"));
}

/// A refusal that lands after the budget is too late for that load, which
/// shows no icon, but the background fetch still records it, so the next
/// load does not fetch the icon again.
#[tokio::test(start_paused = true)]
async fn inline_all_remembers_a_refusal_that_lands_after_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://late-refusal-icons.example/logo.svg";
    let mut first = manifest("first", icon);
    inline_all_with(dir.path(), &mut [&mut first], |_| async {
        tokio::time::sleep(Duration::from_secs(10)).await;
        Outcome::Refused
    })
    .await;
    assert_eq!(first.icon, None);

    tokio::time::sleep(Duration::from_secs(10)).await;
    let mut second = manifest("second", icon);
    let calls = AtomicUsize::new(0);
    inline_all_with(dir.path(), &mut [&mut second], |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Outcome::Failed }
    })
    .await;
    assert_eq!(second.icon, None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// Tokio's clock is paused, so the fetcher sleeps and the budget runs
/// out in virtual time: no real waiting, and nothing to race.
#[tokio::test(start_paused = true)]
async fn inline_all_returns_within_budget() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://slow-icons.example/logo.svg";
    let mut m = manifest("slow", icon);
    let started = tokio::time::Instant::now();
    inline_all_with(dir.path(), &mut [&mut m], |_| async {
        tokio::time::sleep(Duration::from_secs(10)).await;
        Outcome::Inlined(to_data_uri("image/svg+xml", SVG).unwrap())
    })
    .await;
    let waited = started.elapsed();
    assert!(waited < Duration::from_secs(4), "waited {waited:?}");
    assert!(waited >= INLINE_BUDGET, "gave up after only {waited:?}");
    assert_eq!(m.icon, None);
}

/// A fetch still running when the budget runs out leaves the icon its
/// expired copy, if there is one, rather than its URL.
#[tokio::test(start_paused = true)]
async fn inline_all_serves_an_expired_copy_when_the_budget_runs_out() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://slow-icons.example/aged.svg";
    write_expired_copy(dir.path(), icon, "data:image/png;base64,AAAA");
    let mut m = manifest("aged", icon);
    inline_all_with(dir.path(), &mut [&mut m], |_| async {
        tokio::time::sleep(Duration::from_secs(10)).await;
        Outcome::Inlined(to_data_uri("image/svg+xml", SVG).unwrap())
    })
    .await;
    assert_eq!(m.icon.as_deref(), Some("data:image/png;base64,AAAA"));
}

/// Whatever became of each icon, none is handed to the WebView as a URL:
/// each one ends as a `data:` URI or as nothing.
#[tokio::test(start_paused = true)]
async fn inline_all_leaves_every_icon_inline_or_none() {
    let dir = tempfile::tempdir().unwrap();
    let base = "https://mixed-icons.example";
    let cached_refusal = format!("{base}/cached-refusal.svg");
    REFUSALS.record(&cached_refusal, Instant::now());
    let aged = format!("{base}/aged.svg");
    write_expired_copy(dir.path(), &aged, "data:image/png;base64,AAAA");
    let icons = [
        format!("{base}/inlined.svg"),
        format!("{base}/failed.svg"),
        format!("{base}/slow.svg"),
        format!("{base}/refused.svg"),
        cached_refusal,
        aged,
        "data:image/png;base64,BBBB".to_owned(),
        "https://10.0.0.1/i.png".to_owned(),
    ];
    let mut ms: Vec<_> = icons.iter().map(|icon| manifest("p", icon)).collect();
    let mut refs: Vec<_> = ms.iter_mut().collect();
    inline_all_with(dir.path(), &mut refs, |url| async move {
        match url.path() {
            "/inlined.svg" => Outcome::Inlined(to_data_uri("image/svg+xml", SVG).unwrap()),
            "/slow.svg" => {
                tokio::time::sleep(Duration::from_secs(10)).await;
                Outcome::Inlined(to_data_uri("image/svg+xml", SVG).unwrap())
            }
            "/refused.svg" => Outcome::Refused,
            _ => Outcome::Failed,
        }
    })
    .await;
    for (icon, m) in icons.iter().zip(&ms) {
        if let Some(got) = &m.icon {
            assert!(got.starts_with("data:"), "{icon} was left as {got}");
        }
    }
    let got: Vec<_> = ms.iter().map(|m| m.icon.as_deref()).collect();
    let inlined = to_data_uri("image/svg+xml", SVG).unwrap();
    assert_eq!(
        got,
        [
            Some(inlined.as_str()),
            None,
            None,
            None,
            None,
            Some("data:image/png;base64,AAAA"),
            Some("data:image/png;base64,BBBB"),
            None,
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn inline_all_keeps_filling_the_cache_after_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let icon = "https://slow-icons.example/late.svg";
    let uri = to_data_uri("image/svg+xml", SVG).unwrap();
    let mut m = manifest("late", icon);
    inline_all_with(dir.path(), &mut [&mut m], |_| {
        let uri = uri.clone();
        async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            Outcome::Inlined(uri)
        }
    })
    .await;
    assert_eq!(m.icon, None);
    assert_eq!(read_cached(dir.path(), icon, CACHE_TTL), None);

    // The fetch outlives the load that gave up on it, so the next load
    // finds the icon in the cache.
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(read_cached(dir.path(), icon, CACHE_TTL), Some(uri));
}

#[tokio::test(start_paused = true)]
async fn inline_all_runs_at_most_icon_concurrency_fetches_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut ms: Vec<_> = (0..ICON_CONCURRENCY + 2)
        .map(|i| format!("https://icons.example.com/{i}.svg"))
        .map(|icon| manifest("p", &icon))
        .collect();
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut refs: Vec<_> = ms.iter_mut().collect();
    inline_all_with(dir.path(), &mut refs, |_| {
        let (in_flight, peak) = (Arc::clone(&in_flight), Arc::clone(&peak));
        async move {
            let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_secs(1)).await;
            in_flight.fetch_sub(1, Ordering::SeqCst);
            Outcome::Inlined(to_data_uri("image/svg+xml", SVG).unwrap())
        }
    })
    .await;
    // In parallel but never past the cap. Two one-second rounds fit the
    // budget, so every icon arrives.
    assert_eq!(peak.load(Ordering::SeqCst), ICON_CONCURRENCY);
    for m in &ms {
        let icon = m.icon.as_deref().unwrap();
        assert!(icon.starts_with("data:image/svg+xml;"), "kept {icon}");
    }
}

/// Live network. Proves the premise of this module end to end: the
/// backend's client is NOT blocked by the CDN that blocks the WebView.
/// The icon uses Iconify's old `prefix:name` form, so it also proves that
/// form is still inlined. Run with
/// `cargo test -p fleetify-backend --lib icons -- --ignored`.
#[tokio::test]
#[ignore = "hits api.iconify.design"]
async fn live_iconify_icon_is_inlined() {
    let cache = tempfile::tempdir().unwrap();
    let mut m: PluginManifest = serde_json::from_value(serde_json::json!({
        "name": "asana", "version": "1.0.0", "providers": ["claude"], "declares": {},
        "icon": "https://api.iconify.design/logos:asana-icon.svg",
    }))
    .unwrap();
    inline_all_in(cache.path(), &mut [&mut m], icon_client()).await;
    let icon = m.icon.unwrap();
    assert!(
        icon.starts_with("data:image/svg+xml;base64,"),
        "got {icon:.80}"
    );
    if let Ok(out) = std::env::var("ICON_PROBE_OUT") {
        std::fs::write(out, icon).unwrap();
    }
}

/// A client that ignores any proxy set in the environment, so a test
/// talks to its local server and nothing else.
fn direct_client() -> reqwest::Client {
    fleetify_core::tls::http_client_builder()
        .no_proxy()
        .build()
        .unwrap()
}

#[tokio::test]
async fn fetch_data_uri_inlines_an_image_response() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/logo.svg"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(SVG, "image/svg+xml"))
        .mount(&server)
        .await;
    let url = reqwest::Url::parse(&format!("{}/logo.svg", server.uri())).unwrap();
    let got = fetch_data_uri(&direct_client(), url).await;
    assert!(
        matches!(&got, Outcome::Inlined(uri) if uri.starts_with("data:image/svg+xml;base64,")),
        "got {got:?}"
    );
}

#[tokio::test]
async fn fetch_data_uri_gives_up_on_a_block_page() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/blocked.svg"))
        .respond_with(ResponseTemplate::new(403).set_body_raw("<html>blocked</html>", "text/html"))
        .mount(&server)
        .await;
    let url = reqwest::Url::parse(&format!("{}/blocked.svg", server.uri())).unwrap();
    // An HTTP error is transient, not a refusal.
    let got = fetch_data_uri(&direct_client(), url).await;
    assert_eq!(got, Outcome::Failed);
}
