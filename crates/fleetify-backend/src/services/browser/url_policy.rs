//! Which URLs the Browser panel and the agent's browser may load. One policy
//! covers every way a page gets there: the agent's `navigate` (in the panel or
//! over CDP), the panel's address bar and its mirror of the agent's page, the
//! shell's `browser_embed_*` commands, and a page navigating itself.
//!
//! - Only `http`, `https` and `about:blank` open ([`check_open`]). A page may
//!   also load `about:srcdoc`, `data:` and `blob:` documents, which pages use
//!   in their frames ([`check_page_navigation`]). `file:` and every other
//!   scheme are refused.
//! - Link-local addresses (169.254.0.0/16, fe80::/10) and the cloud metadata
//!   endpoints (`fd00:ec2::254`, Alibaba's `100.100.100.200`,
//!   `metadata.google.internal`, and the bare names `metadata` and
//!   `instance-data`) are always refused.
//! - So is the app itself: a loopback URL on one of the app's own ports (the
//!   backend's, and in a debug build the dev server's), whose pages would
//!   share the app's origin, and the hosts where an app in a web view has its
//!   own schemes (`tauri.localhost`, `asset.localhost`, `ipc.localhost`, and
//!   `fleetify-startup.localhost`), as Fleetify did up to 0.4.0. [`crate::serve`]
//!   records the ports ([`set_app_ports`]).
//! - Other loopback and private addresses stay allowed: dev servers and the
//!   LAN.
//!
//! A host name is judged as written. It isn't resolved, so a name that
//! resolves to a refused address passes.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::RwLock;

use url::{Host, Url};

use fleetify_core::net::embedded_ipv4;

/// Why a URL is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It isn't an absolute URL.
    NotAUrl,
    /// Its scheme isn't one the browser loads.
    Scheme,
    /// It points at a link-local address or a cloud metadata endpoint.
    LinkLocal,
    /// It points at the app's own backend or dev server.
    App,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::NotAUrl => "not an absolute URL",
            Refusal::Scheme => "only http and https URLs can be opened in the browser",
            Refusal::LinkLocal => "link-local and cloud metadata addresses can't be opened",
            Refusal::App => "the app's own addresses can't be opened in the browser",
        })
    }
}

impl std::error::Error for Refusal {}

/// The app's own loopback ports, which [`crate::serve`] records.
fn app_ports_cell() -> &'static RwLock<Vec<u16>> {
    static PORTS: RwLock<Vec<u16>> = RwLock::new(Vec::new());
    &PORTS
}

/// Records the app's own loopback ports: the backend's and, in a debug build,
/// the dev server's. A later call replaces the earlier ones.
pub fn set_app_ports(ports: Vec<u16>) {
    *app_ports_cell()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = ports;
}

pub fn app_ports() -> Vec<u16> {
    app_ports_cell()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Whether the browser may open `raw` when it is asked to: by the agent, the
/// address bar, the mirror or a shell command. The parsed URL, or why not.
pub fn check_open(raw: &str) -> Result<Url, Refusal> {
    let url = Url::parse(raw.trim()).map_err(|_| Refusal::NotAUrl)?;
    check_open_with(&url, &app_ports())?;
    Ok(url)
}

/// Whether a page in the panel may navigate itself, or one of its frames, to
/// `url`. The shell's navigation handler can't tell a frame from the page, so
/// this also lets through the documents frames load: `about:srcdoc`, `data:`
/// and `blob:`.
pub fn check_page_navigation(url: &Url) -> Result<(), Refusal> {
    check_page_navigation_with(url, &app_ports())
}

/// [`check_open`] against the given app ports.
pub fn check_open_with(url: &Url, app_ports: &[u16]) -> Result<(), Refusal> {
    if url.as_str() == "about:blank" {
        return Ok(());
    }
    check_web(url, app_ports)
}

/// [`check_page_navigation`] against the given app ports.
pub fn check_page_navigation_with(url: &Url, app_ports: &[u16]) -> Result<(), Refusal> {
    match url.scheme() {
        "about" if matches!(url.as_str(), "about:blank" | "about:srcdoc") => Ok(()),
        "data" | "blob" => Ok(()),
        _ => check_web(url, app_ports),
    }
}

/// The http and https rules: the scheme, then the host.
fn check_web(url: &Url, app_ports: &[u16]) -> Result<(), Refusal> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Refusal::Scheme);
    }
    let Some(host) = url.host() else {
        return Err(Refusal::NotAUrl);
    };
    if is_link_local(&host) {
        return Err(Refusal::LinkLocal);
    }
    if is_app_host(&host) {
        return Err(Refusal::App);
    }
    let on_app_port = url
        .port_or_known_default()
        .is_some_and(|port| app_ports.contains(&port));
    if on_app_port && is_loopback(&host) {
        return Err(Refusal::App);
    }
    Ok(())
}

/// The cloud metadata names: GCE's, and the bare names that resolve to the
/// metadata service inside GCE and EC2.
const METADATA_NAMES: [&str; 3] = ["metadata.google.internal", "metadata", "instance-data"];

/// The hosts where an app in a web view has its own schemes: Windows spells
/// `tauri://localhost` as `http://tauri.localhost`.
const APP_HOSTS: [&str; 4] = [
    "tauri.localhost",
    "asset.localhost",
    "ipc.localhost",
    "fleetify-startup.localhost",
];

/// One of [`APP_HOSTS`], on any port.
fn is_app_host(host: &Host<&str>) -> bool {
    let Host::Domain(name) = host else {
        return false;
    };
    let name = name.trim_end_matches('.');
    APP_HOSTS.iter().any(|app| name.eq_ignore_ascii_case(app))
}

/// A link-local address or a cloud metadata endpoint.
fn is_link_local(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            METADATA_NAMES.iter().any(|m| name.eq_ignore_ascii_case(m))
        }
        Host::Ipv4(v4) => ipv4_is_link_local(*v4),
        Host::Ipv6(v6) => ipv6_is_link_local(*v6),
    }
}

/// 169.254.0.0/16, or Alibaba Cloud's metadata address.
fn ipv4_is_link_local(v4: Ipv4Addr) -> bool {
    const ALIBABA_METADATA: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 200);
    v4.is_link_local() || v4 == ALIBABA_METADATA
}

/// fe80::/10, the EC2 metadata address `fd00:ec2::254`, or an address that
/// carries an IPv4 one [`ipv4_is_link_local`] refuses.
fn ipv6_is_link_local(v6: Ipv6Addr) -> bool {
    const EC2_METADATA: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254);
    (v6.segments()[0] & 0xffc0) == 0xfe80
        || v6 == EC2_METADATA
        || embedded_ipv4(v6).is_some_and(ipv4_is_link_local)
}

/// A name or address that reaches this machine: `localhost` and its
/// subdomains, 127.0.0.0/8, `::1`, and the unspecified addresses, which
/// connect to this machine too.
fn is_loopback(host: &Host<&str>) -> bool {
    let v4 = |v4: Ipv4Addr| v4.is_loopback() || v4.is_unspecified();
    match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Host::Ipv4(addr) => v4(*addr),
        Host::Ipv6(addr) => {
            addr.is_loopback() || addr.is_unspecified() || embedded_ipv4(*addr).is_some_and(v4)
        }
    }
}

#[cfg(test)]
mod tests;
