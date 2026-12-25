//! Pictures from the web that a text names which the app didn't write, such as
//! a plugin's README.
//!
//! Whoever wrote the text chooses the address, so the fetch is fenced in. Only
//! `https:` is asked, and only at addresses on the internet, which are checked
//! as the name is looked up: never the user's own machine or network, also not
//! by a redirect. No proxy is used, for it would look the name up itself. The
//! host learns no more than a browser tells it that sends no referrer and no
//! cookies.

use std::net::SocketAddr;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use fleetify_core::net::is_public_ip;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::CONTENT_TYPE;
use reqwest::redirect::{Attempt, Policy};
use thiserror::Error;
use url::{Host, Url};

/// Larger than any picture in a README should be.
const LARGEST: usize = 10 * 1024 * 1024;
const LONGEST: Duration = Duration::from_secs(20);
const MOST_REDIRECTS: usize = 5;

/// A picture, and what kind it is: `image/png`, say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub kind: String,
    pub bytes: Vec<u8>,
}

/// Why there is no picture.
#[derive(Debug, Error)]
pub enum NoPicture {
    #[error("the address isn't one on the web")]
    Address,
    #[error("the picture couldn't be loaded")]
    Load(#[from] reqwest::Error),
    #[error("the server answered {0}")]
    Refused(reqwest::StatusCode),
    #[error("what is there is no picture")]
    Kind,
    #[error("the picture is too large")]
    Size,
}

impl NoPicture {
    /// The same without the address, for the log: it may say who the user is.
    pub fn reason(&self) -> String {
        let Self::Load(why) = self else {
            return self.to_string();
        };
        let what = if why.is_timeout() {
            "it took too long"
        } else if why.is_connect() {
            "the server can't be reached"
        } else {
            "the server's answer broke off"
        };
        format!("{self}: {what}")
    }
}

/// Loads the picture at `url`.
///
/// # Errors
///
/// If the address isn't allowed, the server can't be reached or refuses, or
/// what it sends is no picture, or too large a one.
pub async fn fetch(url: &str) -> Result<Picture, NoPicture> {
    static CLIENT: LazyLock<Result<reqwest::Client, reqwest::Error>> = LazyLock::new(client);
    let url = Url::parse(url).map_err(|_| NoPicture::Address)?;
    if !is_allowed(&url) {
        return Err(NoPicture::Address);
    }
    let Ok(client) = &*CLIENT else {
        return Err(NoPicture::Address);
    };
    let mut answer = client.get(url).send().await?;
    if !answer.status().is_success() {
        return Err(NoPicture::Refused(answer.status()));
    }
    let kind = answer.headers().get(CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default();
    let kind = kind.trim().to_ascii_lowercase();
    if !kind.starts_with("image/") {
        return Err(NoPicture::Kind);
    }
    let mut bytes = Vec::new();
    // What the server says of the length may be wrong, or missing.
    while let Some(part) = answer.chunk().await? {
        if bytes.len() + part.len() > LARGEST {
            return Err(NoPicture::Size);
        }
        bytes.extend_from_slice(&part);
    }
    Ok(Picture { kind, bytes })
}

fn client() -> Result<reqwest::Client, reqwest::Error> {
    fleetify_core::tls::http_client_builder()
        .timeout(LONGEST)
        .user_agent("Fleetify")
        .referer(false)
        .redirect(Policy::custom(follow))
        .no_proxy()
        .dns_resolver(Arc::new(OnlyPublic))
        .build()
}

fn follow(attempt: Attempt<'_>) -> reqwest::redirect::Action {
    if attempt.previous().len() > MOST_REDIRECTS || !is_allowed(attempt.url()) {
        attempt.stop()
    } else {
        attempt.follow()
    }
}

/// Whether the address may be asked at all. Of a name it is only known once it
/// is looked up ([`OnlyPublic`]), and that is never done for a number.
fn is_allowed(url: &Url) -> bool {
    let is_outside = match url.host() {
        Some(Host::Domain(_)) => true,
        Some(Host::Ipv4(ip)) => is_public_ip(ip.into()),
        Some(Host::Ipv6(ip)) => is_public_ip(ip.into()),
        None => false,
    };
    url.scheme() == "https" && is_outside && url.username().is_empty() && url.password().is_none()
}

/// Looks names up, and refuses those that lead to the user's own network. What
/// it gives is what is connected to: nothing is looked up again.
struct OnlyPublic;

impl Resolve for OnlyPublic {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((host, 0)).await?.collect();
            if found.is_empty() || !found.iter().all(|at| is_public_ip(at.ip())) {
                return Err("the name leads to no address on the internet".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}
