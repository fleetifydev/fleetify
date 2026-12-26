//! Where a link may take the user, and which images load. Agents and projects
//! write both, so neither is followed as it is.

use percent_encoding::percent_decode_str;
use url::Url;

use crate::regex;

/// What following a link does.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LinkTarget {
    /// Opens another site in the system browser, or a mail in the mail app.
    External(String),
    /// Opens a file in the app.
    File(FileLink),
    /// Scrolls to the part of the page with this ID.
    Anchor(String),
    /// Nothing: a scheme the app doesn't open, or a link it can't read.
    Blocked,
}

/// A place in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FileLink {
    /// Absolute, or relative to the project.
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// Where a link to `url`, as the markdown has it, goes.
pub fn link_target(url: &str) -> LinkTarget {
    if let Some(file) = file_link(url) {
        return LinkTarget::File(file);
    }
    let href = encoded(url);
    if let Some(fragment) = href.strip_prefix('#') {
        return LinkTarget::Anchor(decoded(fragment));
    }
    // A relative link leads nowhere: the app has no pages.
    match Url::parse(&href) {
        Ok(url) if matches!(url.scheme(), "http" | "https" | "mailto") => {
            LinkTarget::External(url.into())
        }
        _ => LinkTarget::Blocked,
    }
}

/// Whether `path` starts at a drive's top: `C:\…` or `C:/…`.
fn is_drive_path(path: &str) -> bool {
    regex!(r"^[A-Za-z]:[\\/]").is_match(path)
}

/// The file `url` names, in the ways agents and tools write one: `foo.rs`,
/// `src/foo.rs:41`, `src/foo.rs:41:5` or `foo.rs#L41`. `None` when it is
/// another kind of link, as `foo.rs:41` without a folder looks to be, or its
/// name has no ending the app knows.
fn file_link(url: &str) -> Option<FileLink> {
    let elsewhere = url.starts_with("//")
        || url.starts_with('#')
        || regex!(r"^[A-Za-z][A-Za-z0-9+.-]*:").is_match(url);
    if url.is_empty() || (elsewhere && !is_drive_path(url)) {
        return None;
    }
    let number = |digits: &str| digits.parse().ok();
    let path = url.split('?').next().unwrap_or_default();
    let (path, fragment) = path.split_once('#').unwrap_or((path, ""));
    let mut line = regex!(r"^L([0-9]+)$")
        .captures(fragment)
        .and_then(|found| number(&found[1]));
    let mut column = None;
    let mut path = path;
    // Only after an ending, so a folder with a colon in it stays whole.
    let place = regex!(r"^(.*?\.[A-Za-z0-9]+):([0-9]+)(?::([0-9]+))?$");
    if let Some(found) = place.captures(path) {
        line = line.or_else(|| number(&found[2]));
        column = found.get(3).and_then(|digits| number(digits.as_str()));
        path = found.get(1)?.as_str();
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let known = regex!(concat!(
        r"(?i)\.(go|java|kt|kts|ts|tsx|js|jsx|mjs|cjs|py|pyi|rb|php|swift|",
        "rs|c|cc|cpp|h|hpp|cs|scala|clj|cljs|ex|exs|elm|fs|fsx|dart|lua|r|m|mm|",
        "html|htm|css|scss|sass|less|vue|svelte|astro|",
        "json|jsonc|yaml|yml|toml|ini|env|conf|xml|md|mdx|markdown|txt|rst|",
        "sh|bash|zsh|fish|ps1|bat|cmd|",
        "sql|graphql|gql|proto|prisma|",
        "dockerfile|makefile|gemfile|rakefile)$",
    ));
    known.is_match(name).then(|| FileLink {
        path: decoded(path),
        line,
        column,
    })
}

/// `text` with its `%20`s read. As it is when they don't make up text.
fn decoded(text: &str) -> String {
    match percent_decode_str(text).decode_utf8() {
        Ok(decoded) => decoded.into_owned(),
        Err(_) => text.to_owned(),
    }
}

/// `url` with what a URL can't hold percent-encoded, and what is encoded
/// already left alone.
fn encoded(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    let bytes = url.as_bytes();
    for (at, c) in url.char_indices() {
        let kept = match c {
            '%' => bytes
                .get(at + 1..at + 3)
                .is_some_and(|next| next.iter().all(u8::is_ascii_alphanumeric)),
            '!' | '#' | '$' | '&'..=';' | '=' | '?'..='Z' | '_' | 'a'..='z' | '~' => true,
            _ => false,
        };
        if kept {
            out.push(c);
        } else {
            let mut buffer = [0; 4];
            for byte in c.encode_utf8(&mut buffer).bytes() {
                out.push_str(percent_encoding::percent_encode_byte(byte));
            }
        }
    }
    out
}

/// Which `https:` images load without a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImagePolicy {
    /// None: loading one tells its host that it was seen.
    #[default]
    Ask,
    /// Those of a few well-known hosts, for a plugin's README and changelog.
    KnownHosts,
}

/// What to do about an image.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ImageSource {
    /// Show it.
    Load(String),
    /// Load it once the user agrees to `host`.
    Ask { url: String, host: String },
    /// Show its description: it is no image the app loads.
    Description,
}

/// What to do about the image at `url`, as the markdown has it.
pub fn image_source(url: &str, policy: ImagePolicy) -> ImageSource {
    const HOSTS: [&str; 7] = [
        "raw.githubusercontent.com",
        "github.com",
        "user-images.githubusercontent.com",
        "private-user-images.githubusercontent.com",
        "camo.githubusercontent.com",
        "avatars.githubusercontent.com",
        "img.shields.io",
    ];
    let src = encoded(url);
    if regex!("(?i)^data:image/").is_match(&src) {
        return ImageSource::Load(src);
    }
    let Ok(url) = Url::parse(&src) else {
        return ImageSource::Description;
    };
    if url.scheme() != "https" {
        return ImageSource::Description;
    }
    let host = url.host_str().unwrap_or_default().to_owned();
    // Only the listed host itself: not another port, nor with a password.
    let listed = policy == ImagePolicy::KnownHosts
        && HOSTS.contains(&host.as_str())
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if listed {
        return ImageSource::Load(url.into());
    }
    let host = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    };
    ImageSource::Ask {
        url: url.into(),
        host,
    }
}
