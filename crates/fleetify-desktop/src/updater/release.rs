//! Fleetify's own releases as a [`Source`] of updates, by the rules the Tauri
//! app has: an endpoint says which version is the newest and where it is, and
//! the file there has to be signed with the release key, under the version that
//! was announced. That answer isn't signed itself, so without the version in
//! the signature an old release could be passed off as a new one. The file also
//! has to match the release's `SHA256SUMS`, as the install scripts have it.

use std::collections::HashMap;

use anyhow::{bail, ensure, Context as _};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use minisign_verify::{PublicKey, Signature};
use reqwest::header::ACCEPT;
use reqwest::{Client, Response, StatusCode};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use url::Url;

use super::package::{Next, Package};
use super::runner::{Found, Progress, Source};
use super::{DOWNLOAD_IDLE_TIMEOUT, REQUEST_TIMEOUT};

const SUMS: &str = "SHA256SUMS";
/// More than any package has: a server that never stops sending doesn't fill the
/// memory.
const LARGEST: u64 = 1 << 30;

/// Where a build looks for updates. A build from this repository has none.
#[derive(Debug, Clone)]
pub struct Channel {
    /// Asked in this order, until one answers. In a URL, `{{target}}`,
    /// `{{arch}}`, `{{current_version}}` and `{{bundle_type}}` stand for what
    /// runs here.
    pub endpoints: Vec<String>,
    /// The release key: a minisign public key file in base64, as Tauri's
    /// `plugins.updater.pubkey` is.
    pub key: String,
    /// Whether an update may come over plain HTTP. For the rehearsal of a release,
    /// whose server is on the same computer; no build that leaves it has this.
    pub allows_plain_http: bool,
}

/// The releases of a [`Channel`] for a package.
struct Releases {
    channel: Channel,
    package: Package,
    current: Version,
}

/// The updates of `channel` for this app, whose version is `current`. `None`
/// when it wasn't installed from a package that can update itself.
pub fn source(channel: Channel, current: &str) -> Option<std::sync::Arc<dyn Source>> {
    let current = version(current)
        .inspect_err(|error| tracing::warn!(%error, "no updates: this app has no version"))
        .ok()?;
    Some(std::sync::Arc::new(Releases {
        channel,
        package: Package::of_this_app()?,
        current,
    }))
}

/// What an endpoint answers: one file, or one for each system.
#[derive(Deserialize)]
struct Release {
    version: String,
    #[serde(flatten)]
    file: Option<File>,
    #[serde(default)]
    platforms: HashMap<String, File>,
}

#[derive(Deserialize)]
struct File {
    url: Url,
    signature: String,
}

impl Release {
    fn file(mut self, package: &Package) -> anyhow::Result<File> {
        if let Some(file) = self.file {
            return Ok(file);
        }
        let system = format!("{}-{}", package.system(), std::env::consts::ARCH);
        let own = format!("{system}-{}", package.name());
        let file = self.platforms.remove(&own);
        // The name without a kind is the one kind that needs no package manager.
        let file = file.or_else(|| {
            let is_plain = package.is_plain();
            is_plain.then(|| self.platforms.remove(&system)).flatten()
        });
        file.with_context(|| format!("the release has nothing for {own}"))
    }
}

impl Releases {
    fn client(&self) -> reqwest::Result<Client> {
        // A debug build may try it with a server of its own.
        let is_plain = self.channel.allows_plain_http || cfg!(debug_assertions);
        fleetify_core::tls::http_client_builder()
            .https_only(!is_plain)
            .user_agent("fleetify-updater")
            .connect_timeout(REQUEST_TIMEOUT)
            .read_timeout(DOWNLOAD_IDLE_TIMEOUT)
            .build()
    }

    async fn newest(&self) -> anyhow::Result<Option<Found>> {
        let mut last = None;
        for endpoint in &self.channel.endpoints {
            match self.ask(endpoint).await {
                Ok(None) => return Ok(None),
                Ok(Some(release)) => return self.newer(release),
                Err(error) => {
                    tracing::debug!(error = format!("{error:#}"), "an update endpoint failed");
                    last = Some(error);
                }
            }
        }
        Err(last.unwrap_or_else(|| anyhow::anyhow!("there is no update endpoint")))
    }

    fn newer(&self, release: Release) -> anyhow::Result<Option<Found>> {
        let announced = version(&release.version)?;
        if announced <= self.current {
            return Ok(None);
        }
        let file = release.file(&self.package)?;
        Ok(Some(Found {
            version: announced.to_string(),
            url: file.url,
            signature: file.signature,
        }))
    }

    /// What `endpoint` says; nothing when it knows that there is no update.
    async fn ask(&self, endpoint: &str) -> anyhow::Result<Option<Release>> {
        // `+` would be a space to some servers.
        let current = self.current.to_string().replace('+', "%2B");
        let url = endpoint
            .replace("{{current_version}}", &current)
            .replace("{{target}}", self.package.system())
            .replace("{{arch}}", std::env::consts::ARCH)
            .replace("{{bundle_type}}", self.package.name());
        let asks = self
            .client()?
            .get(url)
            .header(ACCEPT, "application/json")
            .timeout(REQUEST_TIMEOUT);
        let answer = asks.send().await?.error_for_status()?;
        if answer.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        Ok(Some(answer.json().await?))
    }
}

impl Source for Releases {
    fn find(&self) -> super::runner::Answer<'_, Option<Found>> {
        Box::pin(self.newest())
    }

    fn download<'a>(
        &'a self,
        found: &'a Found,
        progress: Progress,
    ) -> super::runner::Answer<'a, Vec<u8>> {
        Box::pin(async move {
            let client = self.client()?;
            let answer = client.get(found.url.clone()).send().await?;
            let file = read(answer.error_for_status()?, progress).await?;
            verify(&file, &found.signature, &self.channel.key, &found.version)?;
            let sums = client
                .get(sums_beside(&found.url)?)
                .timeout(REQUEST_TIMEOUT);
            let sums = sums.send().await?.error_for_status()?.text().await?;
            compare(&file, &sums, &name_of(&found.url)?)?;
            Ok(file)
        })
    }

    fn install(&self, found: &Found, file: &[u8]) -> anyhow::Result<Next> {
        self.package.install(&found.version, file)
    }
}

async fn read(mut answer: Response, mut progress: Progress) -> anyhow::Result<Vec<u8>> {
    let total = answer.content_length();
    let mut file = Vec::new();
    while let Some(chunk) = answer.chunk().await? {
        file.extend_from_slice(&chunk);
        let downloaded = file.len() as u64;
        ensure!(downloaded <= LARGEST, "the update is too large");
        progress(downloaded, total);
    }
    Ok(file)
}

fn version(text: &str) -> anyhow::Result<Version> {
    Version::parse(text.trim_start_matches('v')).with_context(|| format!("no version: {text}"))
}

/// Whether `file` is what the release key signed as `announced`.
fn verify(file: &[u8], signature: &str, key: &str, announced: &str) -> anyhow::Result<()> {
    let key = PublicKey::decode(&unwrapped(key)?).context("the release key can't be read")?;
    let signature = Signature::decode(&unwrapped(signature)?).context("no signature")?;
    key.verify(file, &signature, true)
        .context("the signature doesn't fit")?;
    // Only now is the comment to be trusted: the signature covers it.
    let comment = signature.trusted_comment();
    let signed = comment
        .split('\t')
        .find_map(|part| part.strip_prefix("version:"));
    let signed = signed.context("the signature names no version")?;
    ensure!(
        version(signed)? == version(announced)?,
        "it is signed as {signed}, but was announced as {announced}"
    );
    Ok(())
}

fn unwrapped(text: &str) -> anyhow::Result<String> {
    Ok(String::from_utf8(STANDARD.decode(text.trim())?)?)
}

/// Where the checksums are of the release that `file` belongs to.
fn sums_beside(file: &Url) -> anyhow::Result<Url> {
    let mut sums = file.join(SUMS)?;
    sums.set_query(None);
    Ok(sums)
}

fn name_of(file: &Url) -> anyhow::Result<String> {
    let name = file.path_segments().and_then(|mut parts| parts.next_back());
    let name = name.filter(|name| !name.is_empty());
    let name = name.context("the update's URL has no file name")?;
    // `SHA256SUMS` has the names as they are, and an escaped one isn't in there.
    Ok(name.to_owned())
}

/// Whether `file` has the checksum that `sums` has for `name`, on exactly one
/// line.
fn compare(file: &[u8], sums: &str, name: &str) -> anyhow::Result<()> {
    let mut of_it = sums.lines().filter_map(|line| {
        let (sum, of) = line.split_once(' ')?;
        // A star is for a file that was read as binary.
        let of = of.trim_start_matches([' ', '*']).trim_end();
        (of == name).then_some(sum)
    });
    let (Some(sum), None) = (of_it.next(), of_it.next()) else {
        bail!("{SUMS} has not one line for {name}");
    };
    let own = Sha256::digest(file);
    let own: String = own.iter().map(|byte| format!("{byte:02x}")).collect();
    ensure!(sum == own, "{name} doesn't match {SUMS}");
    Ok(())
}
