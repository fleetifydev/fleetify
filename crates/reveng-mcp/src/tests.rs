use std::path::PathBuf;

use super::*;
use crate::guard::{check_url, vet, FenceResolver, Reach};
use crate::tools::discover::quoted_attr_values;
use crate::tools::fetch::{fetch_url_with, MAX_BODY};
use crate::tools::save::write_asset;

/// A fresh folder under the system temp folder, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "reveng-test-{}-{}-{nanos}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn assets(project: &std::path::Path) -> PathBuf {
    project.join(".fleetify").join("reveng-assets")
}

#[test]
fn save_asset_writes_into_the_project_and_replaces_an_earlier_copy() {
    let project = Scratch::new();
    let path = write_asset(project.path(), "app.js", b"one").unwrap();
    // The project as resolved, which may not be the temp folder as named
    // (a short name such as `RUNNER~1` on Windows), and with no `\\?\`.
    let resolved =
        fleetify_core::strip_verbatim_prefix(&std::fs::canonicalize(project.path()).unwrap());
    assert_eq!(path, assets(&resolved).join("app.js"));
    write_asset(project.path(), "app.js", b"two").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"two");
    // Nothing but the asset is left behind in the folder.
    let names: Vec<_> = std::fs::read_dir(assets(project.path()))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["app.js"]);
}

#[test]
fn save_asset_refuses_names_that_are_not_a_plain_file_name() {
    let project = Scratch::new();
    for name in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "C:x",
        "D:",
        "a:b",
        "x\u{0}y",
        "x\ny",
        "x\u{7f}",
        "\u{1b}[31m",
        "CON",
        "nul.txt",
        "Com1.js",
        "lpt9",
    ] {
        assert!(
            write_asset(project.path(), name, b"x").is_err(),
            "{name:?} must be refused"
        );
    }
    assert!(!project.path().join(".fleetify").exists());
}

/// Windows drops a trailing dot or space (`logo.png.` opens `logo.png`) and
/// reserves `COM¹`–`COM³` and `LPT¹`–`LPT³` like `COM1`, with or without an
/// extension: each is refused before anything is made.
#[test]
fn save_asset_refuses_trailing_dots_and_spaces_and_superscript_device_names() {
    let project = Scratch::new();
    for name in [
        "logo.png.",
        "logo.png ",
        "logo.png\u{a0}",
        "logo.png\u{3000}",
        "CON.",
        "NUL ",
        "aux. ",
        "COM\u{b9}",
        "COM\u{b2}",
        "COM\u{b3}",
        "LPT\u{b9}",
        "LPT\u{b2}",
        "LPT\u{b3}",
        "com\u{b9}.txt",
        "Lpt\u{b2}.js",
    ] {
        assert!(
            write_asset(project.path(), name, b"x").is_err(),
            "{name:?} must be refused"
        );
    }
    assert!(!project.path().join(".fleetify").exists());
}

/// The tool trims only leading blanks from the name it is given, so a
/// trailing space is refused rather than trimmed into another asset's name.
#[tokio::test]
async fn the_save_tool_refuses_a_name_with_a_trailing_space() {
    for name in ["logo.png ", "logo.png\u{a0}", "NUL "] {
        let err = save_asset(json!({ "filename": name, "content": "x" }))
            .await
            .unwrap_err();
        assert!(err.contains("dot or space"), "{name:?}: {err}");
    }
}

/// A superscript digit after `COM` or `LPT` other than `¹`, `²` or `³` is not
/// a device name, and neither is a longer name that starts like one.
#[test]
fn save_asset_takes_names_that_only_look_like_devices() {
    let project = Scratch::new();
    for name in [
        "COM\u{2074}.txt",
        "LPT\u{b9}0",
        "COM\u{b9}x.js",
        "console.log",
    ] {
        write_asset(project.path(), name, b"x").unwrap_or_else(|e| panic!("{name:?}: {e}"));
    }
}

#[test]
fn save_asset_refuses_a_project_that_is_not_a_folder() {
    let project = Scratch::new();
    let file = project.path().join("file");
    std::fs::write(&file, "x").unwrap();
    assert!(write_asset(&file, "a.js", b"x").is_err());
    assert!(write_asset(&project.path().join("missing"), "a.js", b"x").is_err());
}

/// A planted symlink for the asset folder, or for either folder on the way,
/// could point anywhere: the save is refused and nothing lands there.
#[cfg(unix)]
#[test]
fn save_asset_refuses_a_symlinked_folder() {
    let elsewhere = Scratch::new();
    let project = Scratch::new();
    std::os::unix::fs::symlink(elsewhere.path(), project.path().join(".fleetify")).unwrap();
    assert!(write_asset(project.path(), "a.js", b"x").is_err());

    let project = Scratch::new();
    std::fs::create_dir(project.path().join(".fleetify")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), assets(project.path())).unwrap();
    assert!(write_asset(project.path(), "a.js", b"x").is_err());

    assert!(std::fs::read_dir(elsewhere.path())
        .unwrap()
        .next()
        .is_none());
}

/// An asset that is a symlink is replaced, not written through.
#[cfg(unix)]
#[test]
fn save_asset_replaces_a_symlinked_file_instead_of_writing_through_it() {
    let elsewhere = Scratch::new();
    let target = elsewhere.path().join("victim");
    std::fs::write(&target, "keep").unwrap();
    let project = Scratch::new();
    std::fs::create_dir_all(assets(project.path())).unwrap();
    let link = assets(project.path()).join("a.js");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    write_asset(project.path(), "a.js", b"new").unwrap();

    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    assert!(!std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read(&link).unwrap(), b"new");
}

/// A body far over the cap is read only up to it.
#[tokio::test]
async fn fetch_url_stops_reading_at_the_cap() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let total = MAX_BODY * 3;
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut req = [0u8; 1024];
        let _ = sock.read(&mut req);
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\n\r\n");
        let _ = sock.write_all(head.as_bytes());
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..total / chunk.len() + 1 {
            // Fails once the client hangs up, which is the point.
            if sock.write_all(&chunk).is_err() {
                break;
            }
        }
    });
    let out = fetch_url_with(json!({ "url": format!("http://{addr}/") }), Reach::Local)
        .await
        .unwrap();
    assert_eq!(out["truncated"], true);
    assert_eq!(out["body"].as_str().unwrap().len(), MAX_BODY);
    assert_eq!(out["bytes"], total);
}

fn url(s: &str) -> reqwest::Url {
    reqwest::Url::parse(s).unwrap()
}

#[test]
fn a_fetch_reaches_only_public_http_urls_by_default() {
    for bad in [
        "file:///etc/passwd",
        "ftp://example.com/x",
        "gopher://example.com/",
        "http://127.0.0.1/",
        "http://127.1/",
        "http://2130706433/",
        "http://0x7f000001/",
        "http://[::1]/",
        "http://[::ffff:127.0.0.1]/",
        "http://10.0.0.1/",
        "http://192.168.1.1:8080/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[fd00:ec2::254]/",
        "http://0.0.0.0/",
        "http://localhost:3000/",
        "http://app.localhost/",
        "http://LOCALHOST./",
        "http://intranet/",
        "http://printer.local/",
        "http://metadata.google.internal/",
        "http://router.lan/",
        "http://nas.home.arpa/",
    ] {
        assert!(
            check_url(&url(bad), Reach::Public).is_err(),
            "{bad} must be refused"
        );
    }
    for ok in [
        "https://example.com/",
        "http://example.com:8080/app.js",
        "https://93.184.215.14/",
        "https://[2606:4700::1111]/",
    ] {
        assert_eq!(check_url(&url(ok), Reach::Public), Ok(()), "{ok}");
    }
}

/// With local targets allowed, loopback and private addresses are fine,
/// but link-local ones, where metadata services answer, never are.
#[test]
fn a_fetch_allowed_local_targets_still_refuses_metadata_addresses() {
    for ok in [
        "http://127.0.0.1:3000/",
        "http://localhost:5173/",
        "http://192.168.1.10/",
        "http://[::1]:8080/",
        "http://devbox/",
    ] {
        assert_eq!(check_url(&url(ok), Reach::Local), Ok(()), "{ok}");
    }
    for bad in [
        "http://169.254.169.254/",
        "http://100.100.100.200/latest/meta-data/",
        "http://192.0.0.192/opc/v2/instance/",
        "http://[fe80::1]/",
        "http://[fd00:ec2::254]/",
        "http://[::ffff:169.254.169.254]/",
        "http://metadata.google.internal/",
        "http://metadata.goog/",
        "file:///etc/passwd",
    ] {
        assert!(
            check_url(&url(bad), Reach::Local).is_err(),
            "{bad} must be refused"
        );
    }
}

#[test]
fn the_resolver_takes_all_public_answers_or_none() {
    let public: std::net::SocketAddr = "93.184.215.14:0".parse().unwrap();
    let lo: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let meta: std::net::SocketAddr = "169.254.169.254:0".parse().unwrap();
    assert_eq!(vet(vec![public], Reach::Public), Ok(vec![public]));
    assert!(vet(vec![], Reach::Public).is_err());
    assert!(vet(vec![lo], Reach::Public).is_err());
    assert!(vet(vec![public, lo], Reach::Public).is_err());
    assert_eq!(vet(vec![lo], Reach::Local), Ok(vec![lo]));
    assert!(vet(vec![meta], Reach::Local).is_err());
    for other in ["100.100.100.200:0", "192.0.0.192:0"] {
        let addr: std::net::SocketAddr = other.parse().unwrap();
        assert!(vet(vec![addr], Reach::Local).is_err(), "{other}");
    }
    assert!(vet(vec![lo, meta], Reach::Local).is_err());
}

#[tokio::test]
async fn the_resolver_refuses_a_name_that_resolves_to_loopback() {
    let name: reqwest::dns::Name = "localhost".parse().unwrap();
    assert!(
        reqwest::dns::Resolve::resolve(&FenceResolver(Reach::Public), name)
            .await
            .is_err()
    );
}

/// A refused URL is never dialled.
#[tokio::test]
async fn a_local_url_is_refused_without_a_connection() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    for target in [
        format!("http://{addr}/"),
        format!("http://localhost:{}/", addr.port()),
    ] {
        let err = fetch_url_with(json!({ "url": target }), Reach::Public)
            .await
            .expect_err(&target);
        assert!(err.contains("public"), "{target}: {err}");
        assert!(
            !err.contains("FLEETIFY_REVENG_ALLOW_LOCAL"),
            "the model is told nothing about the setting: {err}"
        );
    }
    assert_eq!(
        listener.accept().map(|_| ()).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "a refused URL was dialled"
    );
}

/// A local server that answers each request with `head` and no body.
fn answer_with(head: String) -> std::net::SocketAddr {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { break };
            let mut req = [0u8; 1024];
            let _ = sock.read(&mut req);
            let _ = sock.write_all(head.as_bytes());
        }
    });
    addr
}

/// Every redirect is checked like the first URL: a page can't send the
/// fetch to a metadata address, or to a local one by default.
#[tokio::test]
async fn a_redirect_is_checked_like_the_first_url() {
    let ok = answer_with("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".into());
    let to_ok = answer_with(format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{ok}/\r\nContent-Length: 0\r\n\r\n"
    ));
    let out = fetch_url_with(json!({ "url": format!("http://{to_ok}/") }), Reach::Local)
        .await
        .unwrap();
    assert_eq!(out["body"], "ok");

    for location in [
        "http://169.254.169.254/latest/meta-data/",
        "http://[fd00:ec2::254]/",
    ] {
        let redirecting = answer_with(format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n"
        ));
        let err = fetch_url_with(
            json!({ "url": format!("http://{redirecting}/") }),
            Reach::Local,
        )
        .await
        .expect_err(location);
        assert!(err.contains("refused"), "{location}: {err}");
    }

    // A redirect to anything but http(s) isn't followed at all: the
    // redirect itself comes back.
    let to_file = answer_with(
        "HTTP/1.1 302 Found\r\nLocation: file:///etc/passwd\r\nContent-Length: 0\r\n\r\n".into(),
    );
    let out = fetch_url_with(json!({ "url": format!("http://{to_file}/") }), Reach::Local)
        .await
        .unwrap();
    assert_eq!(out["status"], 302);
}

#[test]
fn local_targets_need_the_opt_in() {
    assert_eq!(Reach::from_value(None), Reach::Public);
    assert_eq!(Reach::from_value(Some("0")), Reach::Public);
    assert_eq!(Reach::from_value(Some("yes")), Reach::Public);
    assert_eq!(Reach::from_value(Some("1")), Reach::Local);
}

/// Regression: each hit's context window reaches 60 bytes either side
/// of the URL, and a window edge inside a multi-byte letter panicked.
/// Fetched bundles are full of Turkish, CJK and emoji string literals.
#[test]
fn find_endpoints_context_never_splits_a_letter() {
    let url = "https://api.example.com/v1/items";
    let content = format!("{}a{url} {}", "ş".repeat(40), "ğ".repeat(40));
    let start = content.find(url).unwrap();
    let end = start + url.len();
    assert!(
        !content.is_char_boundary(start - 60) && !content.is_char_boundary(end + 60),
        "fixture must put both window edges inside a letter"
    );

    let out = find_endpoints(json!({ "content": content })).unwrap();

    assert_eq!(out["count"], 1);
    assert_eq!(out["endpoints"][0]["url"], url);
    let context = out["endpoints"][0]["context"].as_str().unwrap();
    assert!(context.contains(url), "{context}");
}

/// Regression: an unquoted value made the scan resume one byte past the
/// `=`, inside the first letter here, and slicing there panicked. Tool
/// calls run inline, so the panic took the whole sidecar down.
#[test]
fn quoted_attr_values_skips_unquoted_non_ascii_value() {
    assert!(quoted_attr_values("<a href=ürünler.html>", "href").is_empty());
}

/// Same crash from a Windows-1254 page: fetch_url's lossy decode turns
/// `\xFC` into U+FFFD, which is 3 bytes.
#[test]
fn quoted_attr_values_skips_unquoted_replacement_char_value() {
    assert!(quoted_attr_values("<a href=\u{FFFD}r\u{FFFD}nler.html>", "href").is_empty());
}

#[test]
fn quoted_attr_values_extracts_quoted_non_ascii_value() {
    assert_eq!(
        quoted_attr_values(r#"<a href="ürünler.html">"#, "href"),
        vec!["ürünler.html"]
    );
}

/// discover_assets buckets values in the order they come back and keeps
/// the first sighting of a URL, so document order is part of the contract.
#[test]
fn quoted_attr_values_keeps_document_order_past_unquoted_values() {
    assert_eq!(
        quoted_attr_values(
            r#"<img src=ü.png><img src="a.png"><script src='b.js'>"#,
            "src"
        ),
        vec!["a.png", "b.js"]
    );
}

/// What the server answers a request for `method` with, under id 7.
async fn reply(method: &str, params: Value) -> Option<Value> {
    handle(json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params })).await
}

#[tokio::test]
async fn initialize_names_the_server_and_its_tools_capability() {
    assert_eq!(
        reply("initialize", json!({})).await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "fleet-reveng-mcp", "version": env!("CARGO_PKG_VERSION") }
            }
        }))
    );
}

#[tokio::test]
async fn tools_list_lists_the_four_tools() {
    let listed = reply("tools/list", json!({})).await.expect("a reply");
    assert_eq!(
        listed,
        json!({ "jsonrpc": "2.0", "id": 7, "result": { "tools": tools_list() } })
    );
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("a list of tools")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "fetch_url",
            "discover_assets",
            "find_endpoints",
            "save_asset"
        ]
    );
}

#[tokio::test]
async fn a_tool_call_answers_with_the_result_as_text() {
    let args = json!({ "content": "fetch('/api/items')", "base_url": "https://example.com/" });
    let expected = find_endpoints(args.clone()).unwrap().to_string();
    assert_eq!(
        reply(
            "tools/call",
            json!({ "name": "find_endpoints", "arguments": args })
        )
        .await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "result": {
                "content": [{ "type": "text", "text": expected }],
                "isError": false
            }
        }))
    );
}

#[tokio::test]
async fn a_failed_or_unknown_tool_is_a_tool_error() {
    assert_eq!(
        reply(
            "tools/call",
            json!({ "name": "find_endpoints", "arguments": {} })
        )
        .await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "result": {
                "content": [{ "type": "text", "text": "content is required" }],
                "isError": true
            }
        }))
    );
    assert_eq!(
        reply("tools/call", json!({ "name": "rm", "arguments": {} }))
            .await
            .expect("a reply")["result"]["content"][0]["text"],
        "unknown tool: rm"
    );
}

#[tokio::test]
async fn an_unknown_method_is_a_json_rpc_error() {
    assert_eq!(
        reply("resources/list", json!({})).await,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 7,
            "error": { "code": -32601, "message": "method not handled: resources/list" }
        }))
    );
}

#[tokio::test]
async fn a_notification_gets_no_reply() {
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(handle(notification).await, None);
}
