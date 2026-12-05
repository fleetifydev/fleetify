//! Where `fetch_url` and `discover_assets` may go: the URL check, run on
//! the URL and on every redirect, and the DNS resolver that vets every
//! address before it is dialled.

use std::time::Duration;

/// Where `fetch_url` and `discover_assets` may go. The URLs come from the
/// model, and so from whatever pages it has read, so by default they reach
/// only the public internet: an http or https URL whose host is a public
/// address, or a name that resolves only to public addresses. The check
/// runs on the URL, in the DNS resolver for the addresses the connection
/// then uses, and on every redirect. No proxy is used, as a proxy would
/// resolve and dial the name itself.
///
/// `FLEETIFY_REVENG_ALLOW_LOCAL=1` in the sidecar's environment also
/// allows loopback and private addresses, for a site running on the
/// user's machine or network. Link-local addresses, where cloud metadata
/// services answer, stay refused either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    Public,
    Local,
}

/// The variable that allows local targets.
const ALLOW_LOCAL_VAR: &str = "FLEETIFY_REVENG_ALLOW_LOCAL";

impl Reach {
    pub(crate) fn from_env() -> Self {
        Self::from_value(std::env::var(ALLOW_LOCAL_VAR).ok().as_deref())
    }

    /// Local targets only for exactly `1`.
    pub(crate) fn from_value(value: Option<&str>) -> Self {
        if value == Some("1") {
            Reach::Local
        } else {
            Reach::Public
        }
    }

    fn allows(self, ip: std::net::IpAddr) -> bool {
        if fleetify_core::net::is_link_local_or_metadata(ip) {
            return false;
        }
        match self {
            Reach::Public => fleetify_core::net::is_public_ip(ip),
            Reach::Local => true,
        }
    }

    fn refusal(self, what: &str) -> String {
        match self {
            // The setting that allows local targets is the user's, in the
            // docs: the model isn't pointed at it.
            Reach::Public => format!("refused: {what} is not a public address"),
            Reach::Local => format!("refused: {what} is a link-local or metadata address"),
        }
    }
}

/// Names that are local by convention. With [`Reach::Public`] they are
/// refused before any lookup.
const LOCAL_SUFFIXES: &[&str] = &[".localhost", ".local", ".internal", ".lan", ".home.arpa"];

/// Names of cloud metadata services, refused with either [`Reach`].
const METADATA_NAMES: &[&str] = &["metadata.google.internal", "metadata.goog"];

/// Whether a fetch may go to `url`, by its scheme and host. A name is
/// checked again, by its addresses, in [`FenceResolver`].
pub(crate) fn check_url(url: &reqwest::Url, reach: Reach) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "refused: only http and https URLs can be fetched, not {}:",
            url.scheme()
        ));
    }
    let Some(host) = url.host_str() else {
        return Err("refused: the URL has no host".into());
    };
    // The URL parser writes every IPv4 spelling (`127.1`, `2130706433`,
    // `0x7f000001`) as a dotted quad, and an IPv6 address in brackets.
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return if reach.allows(ip) {
            Ok(())
        } else {
            Err(reach.refusal(&ip.to_string()))
        };
    }
    // Without the root dot: `localhost.` is `localhost`.
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if METADATA_NAMES.contains(&name.as_str()) {
        return Err(Reach::Local.refusal(&name));
    }
    let local = name == "localhost"
        || !name.contains('.')
        || LOCAL_SUFFIXES.iter().any(|s| name.ends_with(s));
    if local && reach == Reach::Public {
        return Err(reach.refusal(&name));
    }
    Ok(())
}

/// The resolver's refusal: the name has no address, or one `reach` refuses.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// `addrs` unchanged when `reach` allows every one, otherwise refused. All
/// or nothing: a name that answers with a refused address next to allowed
/// ones is pointing somewhere it should not.
pub(crate) fn vet(
    addrs: Vec<std::net::SocketAddr>,
    reach: Reach,
) -> Result<Vec<std::net::SocketAddr>, Refused> {
    match addrs.iter().find(|a| !reach.allows(a.ip())) {
        _ if addrs.is_empty() => Err(Refused("refused: the name has no address".into())),
        Some(bad) => Err(Refused(reach.refusal(&bad.ip().to_string()))),
        None => Ok(addrs),
    }
}

/// The fetch client's DNS resolver. The connector dials exactly the
/// addresses returned here, all vetted by [`vet`], so a name can't pass the
/// check on one answer and be dialled on another.
pub(crate) struct FenceResolver(pub(crate) Reach);

/// A lookup still unanswered by now is not worth the rest of the timeout.
const DNS_TIMEOUT: Duration = Duration::from_secs(5);

impl reqwest::dns::Resolve for FenceResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let reach = self.0;
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found = tokio::time::timeout(DNS_TIMEOUT, tokio::net::lookup_host((host, 0)))
                .await
                .map_err(|_| "the lookup timed out")??;
            let vetted = vet(found.collect(), reach)?;
            Ok(Box::new(vetted.into_iter()) as reqwest::dns::Addrs)
        })
    }
}
