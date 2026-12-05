use super::*;

/// The app's ports in these tests: a backend on 8765, a dev server on
/// 3000.
const APP_PORTS: &[u16] = &[8765, 3000];

fn open(raw: &str) -> Result<(), Refusal> {
    let url = Url::parse(raw).map_err(|_| Refusal::NotAUrl)?;
    check_open_with(&url, APP_PORTS)
}

fn page(raw: &str) -> Result<(), Refusal> {
    let url = Url::parse(raw).map_err(|_| Refusal::NotAUrl)?;
    check_page_navigation_with(&url, APP_PORTS)
}

#[test]
fn web_pages_dev_servers_and_the_lan_open() {
    for raw in [
        "https://example.com/",
        "http://example.com:8080/a?b=1#c",
        "http://localhost:5173/",
        "http://127.0.0.1:8080/",
        "http://[::1]:4000/",
        "http://192.168.1.10/",
        "http://10.0.0.2:9000/",
        "http://printer.local/",
        "about:blank",
    ] {
        assert_eq!(open(raw), Ok(()), "{raw}");
        assert_eq!(page(raw), Ok(()), "{raw}");
    }
}

#[test]
fn only_http_https_and_about_blank_open() {
    for raw in [
        "file:///etc/passwd",
        "file://localhost/etc/passwd",
        "data:text/html,hi",
        "javascript:alert(1)",
        "blob:https://example.com/0b6f0d4e",
        "about:srcdoc",
        "about:config",
        "ftp://example.com/",
        "ws://example.com/",
        "chrome://settings",
        "view-source:https://example.com/",
        "fleetify-startup://localhost/",
    ] {
        assert_eq!(open(raw), Err(Refusal::Scheme), "{raw}");
    }
}

#[test]
fn a_page_may_also_load_the_documents_frames_use() {
    for raw in [
        "about:srcdoc",
        "data:text/html,hi",
        "blob:https://example.com/0b6f0d4e",
    ] {
        assert_eq!(page(raw), Ok(()), "{raw}");
    }
    for raw in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "about:config",
        "chrome://settings",
        "ftp://example.com/",
    ] {
        assert_eq!(page(raw), Err(Refusal::Scheme), "{raw}");
    }
}

#[test]
fn link_local_and_metadata_addresses_never_open() {
    for raw in [
        "http://169.254.169.254/latest/meta-data/",
        "http://169.254.0.1:8080/",
        // Other spellings of 169.254.169.254, which the parser
        // normalizes.
        "http://2852039166/",
        "http://0xa9.0xfe.0xa9.0xfe/",
        "http://[::ffff:169.254.169.254]/",
        "http://[fe80::1]/",
        "http://[febf::1]/",
        "http://[fd00:ec2::254]/",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://METADATA.GOOGLE.INTERNAL./",
        "https://metadata.google.internal/",
    ] {
        assert_eq!(open(raw), Err(Refusal::LinkLocal), "{raw}");
        assert_eq!(page(raw), Err(Refusal::LinkLocal), "{raw}");
    }
    // Neighbours that aren't.
    for raw in [
        "http://169.253.0.1/",
        "http://[fec0::1]/",
        "http://metadata.example/",
    ] {
        assert_eq!(open(raw), Ok(()), "{raw}");
    }
}

#[test]
fn the_apps_own_ports_never_open_on_a_loopback_host() {
    for raw in [
        "http://127.0.0.1:8765/",
        "http://localhost:8765/api/fs/dir",
        "http://LOCALHOST:8765/",
        "http://localhost.:8765/",
        "http://app.localhost:8765/",
        "http://127.0.0.2:8765/",
        "http://0.0.0.0:8765/",
        "http://[::1]:8765/",
        "http://[::]:8765/",
        "http://[::ffff:127.0.0.1]:8765/",
        "http://localhost:3000/",
        "https://127.0.0.1:3000/",
    ] {
        assert_eq!(open(raw), Err(Refusal::App), "{raw}");
        assert_eq!(page(raw), Err(Refusal::App), "{raw}");
    }
    // The same ports on another machine, and other local ports, are
    // someone else's.
    for raw in [
        "http://192.168.1.10:8765/",
        "http://example.com:3000/",
        "http://127.0.0.1:8766/",
        "http://localhost/",
    ] {
        assert_eq!(open(raw), Ok(()), "{raw}");
    }
}

#[test]
fn alibabas_metadata_address_never_opens() {
    for raw in [
        "http://100.100.100.200/latest/meta-data/",
        "http://[::ffff:100.100.100.200]/",
        "http://1684301000/",
    ] {
        assert_eq!(open(raw), Err(Refusal::LinkLocal), "{raw}");
        assert_eq!(page(raw), Err(Refusal::LinkLocal), "{raw}");
    }
    for raw in ["http://100.100.100.201/", "http://100.64.0.1/"] {
        assert_eq!(open(raw), Ok(()), "{raw}");
    }
}

#[test]
fn bare_metadata_names_never_open() {
    for raw in [
        "http://metadata/computeMetadata/v1/",
        "http://METADATA./",
        "http://metadata../",
        "http://instance-data/latest/meta-data/",
        "https://instance-data.:8443/",
    ] {
        assert_eq!(open(raw), Err(Refusal::LinkLocal), "{raw}");
        assert_eq!(page(raw), Err(Refusal::LinkLocal), "{raw}");
    }
    for raw in [
        "http://metadata.example/",
        "http://instance-data.example.com/",
    ] {
        assert_eq!(open(raw), Ok(()), "{raw}");
    }
}

#[test]
fn the_apps_own_tauri_hosts_never_open_on_any_port() {
    for raw in [
        "http://tauri.localhost/",
        "https://tauri.localhost/index.html",
        "http://asset.localhost/C:/x",
        "http://ipc.localhost/plugin%3Aevent%7Clisten",
        "http://fleetify-startup.localhost/",
        "http://TAURI.LOCALHOST.:8080/",
    ] {
        assert_eq!(open(raw), Err(Refusal::App), "{raw}");
        assert_eq!(page(raw), Err(Refusal::App), "{raw}");
    }
    // Other localhost names are dev servers.
    assert_eq!(open("http://myapp.localhost:5173/"), Ok(()));
}

#[test]
fn check_open_trims_parses_and_uses_the_recorded_ports() {
    set_app_ports(vec![4321]);
    assert_eq!(
        check_open("  https://example.com/x  ").map(|u| u.to_string()),
        Ok("https://example.com/x".to_string())
    );
    assert_eq!(check_open("http://localhost:4321/"), Err(Refusal::App));
    assert_eq!(check_open("not a url"), Err(Refusal::NotAUrl));
    assert_eq!(check_open("/relative/path"), Err(Refusal::NotAUrl));
    assert_eq!(check_open(""), Err(Refusal::NotAUrl));
    let page_url = Url::parse("http://127.0.0.1:4321/").unwrap();
    assert_eq!(check_page_navigation(&page_url), Err(Refusal::App));
    assert_eq!(app_ports(), [4321]);
}
