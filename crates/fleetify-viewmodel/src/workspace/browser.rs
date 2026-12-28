//! The browser beside a chat (`workspace/views/browser-view.tsx`): what its
//! address field makes of what is typed, the pages that were visited, and the
//! dev servers that it offers.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use url::form_urlencoded::byte_serialize;
use url::Url;

use super::tasks::{served, Heard};

/// How many pages are remembered while the app runs, and how many bookmarks.
const MOST_VISITS: usize = 200;
const MOST_BOOKMARKS: usize = 50;
/// How many visited pages are suggested.
const SUGGESTED: usize = 6;
/// Pages from longer ago are listed apart.
const RECENT: i64 = 7 * 24 * 60 * 60 * 1000;
/// How much of what a terminal printed last is searched for an address.
const TAIL: usize = 4096;

/// How wide a page is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "PageViewport")
)]
#[serde(rename_all = "lowercase")]
pub enum Viewport {
    /// As the view is.
    #[default]
    Responsive,
    Desktop,
    Tablet,
    Mobile,
}

impl Viewport {
    pub const ALL: [Self; 4] = [Self::Responsive, Self::Desktop, Self::Tablet, Self::Mobile];

    pub fn name(self) -> &'static str {
        match self {
            Self::Responsive => "Responsive",
            Self::Desktop => "Desktop",
            Self::Tablet => "Tablet",
            Self::Mobile => "Mobile",
        }
    }

    pub fn width(self) -> Option<u16> {
        match self {
            Self::Responsive => None,
            Self::Desktop => Some(1280),
            Self::Tablet => Some(820),
            Self::Mobile => Some(390),
        }
    }
}

/// What a press on the page does while the user picks from it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(rename_all = "lowercase")]
pub enum PickMode {
    /// The user can write something about the element, which goes to the chat.
    #[default]
    Ask,
    /// It copies what stands for the element, and the user goes on picking.
    Css,
    Xpath,
    Component,
    Html,
    Text,
}

impl PickMode {
    pub const ALL: [Self; 6] = [
        Self::Ask,
        Self::Css,
        Self::Xpath,
        Self::Component,
        Self::Html,
        Self::Text,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Css => "Copy (CSS)",
            Self::Xpath => "Copy (XPath)",
            Self::Component => "Copy (Component)",
            Self::Html => "Copy (HTML)",
            Self::Text => "Copy (Text)",
        }
    }

    /// Has the picker in the page begin like that. It is true if there is one.
    pub fn starts(self) -> String {
        let mode = match self {
            Self::Ask => "ask",
            Self::Css => "copy:css",
            Self::Xpath => "copy:xpath",
            Self::Component => "copy:component",
            Self::Html => "copy:html",
            Self::Text => "copy:text",
        };
        format!("!!window.__fleetStartSelect && (window.__fleetStartSelect('{mode}'), true)")
    }
}

/// Has the picker in the page end.
pub const ENDS_PICKING: &str = "window.__fleetStopSelect && window.__fleetStopSelect()";

/// What is remembered of the browser from one launch to the next.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserSettings {
    /// Their addresses, the newest first.
    pub bookmarks: Vec<String>,
    /// They show under the address.
    pub has_bar: bool,
    pub viewport: Viewport,
    pub picks: PickMode,
}

impl BrowserSettings {
    /// Adds a bookmark, or takes it away.
    pub fn turn_bookmark(&mut self, address: &str) {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|kept| kept != address);
        if self.bookmarks.len() == before {
            self.bookmarks.insert(0, address.to_owned());
            self.bookmarks.truncate(MOST_BOOKMARKS);
        }
    }
}

/// Whether what is typed is an address. Else it is searched for.
pub fn is_address(typed: &str) -> bool {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        let address = r"^(?:(?i:https?://)|(?i:localhost)(?::\d+)?(?:/|$)|[^\s./]+\.\S{2,})";
        Regex::new(address).expect("a constant pattern is valid")
    });
    let typed = typed.trim();
    has_scheme(typed) || (!typed.contains(char::is_whitespace) && ADDRESS.is_match(typed))
}

fn has_scheme(typed: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        let start = typed.get(..scheme.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

/// The page that what is typed leads to.
pub fn target(typed: &str) -> String {
    static HERE: LazyLock<Regex> = LazyLock::new(|| {
        let here = r"(?i)^(?:localhost|127(?:\.\d{1,3}){3}|0\.0\.0\.0)(?::\d+)?(?:[/?#]|$)";
        Regex::new(here).expect("a constant pattern is valid")
    });
    let typed = typed.trim();
    if !is_address(typed) {
        let words: String = byte_serialize(typed.as_bytes()).collect();
        format!("https://www.google.com/search?q={words}")
    } else if has_scheme(typed) {
        typed.to_owned()
    } else if HERE.is_match(typed) {
        // Dev servers don't speak https.
        format!("http://{typed}")
    } else {
        format!("https://{typed}")
    }
}

/// The host of an address, with its port if it isn't the usual one.
pub fn host_of(address: &str) -> String {
    let host = Url::parse(address).ok().and_then(|url| {
        let host = url.host_str().filter(|host| !host.is_empty())?;
        let port = url.port();
        Some(port.map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")))
    });
    host.unwrap_or_else(|| address.to_owned())
}

/// An address as it reads while nobody writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "PageAddress")
)]
pub struct Address {
    pub host: String,
    /// What comes after it.
    pub rest: String,
}

impl Address {
    pub fn of(address: &str) -> Self {
        let whole = if has_scheme(address) {
            address.to_owned()
        } else {
            format!("https://{address}")
        };
        let Some(url) = Url::parse(&whole).ok().filter(Url::has_host) else {
            return Self {
                host: address.to_owned(),
                rest: String::new(),
            };
        };
        let mut rest = url.path().trim_end_matches('/').to_owned();
        if let Some(query) = url.query() {
            rest.push('?');
            rest.push_str(query);
        }
        if let Some(part) = url.fragment() {
            rest.push('#');
            rest.push_str(part);
        }
        Self {
            host: host_of(&whole),
            rest,
        }
    }
}

/// A page that was visited.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record), uniffi(name = "PageVisit"))]
pub struct Visit {
    pub address: String,
    pub title: String,
    pub host: String,
    /// The last time, in Unix milliseconds.
    pub at: i64,
}

impl Visit {
    /// `query` is small letters.
    fn has(&self, query: &str) -> bool {
        self.title.to_lowercase().contains(query) || self.address.to_lowercase().contains(query)
    }
}

/// The pages that were visited since the app started, the newest last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History(Vec<Visit>);

impl History {
    pub fn visit(&mut self, address: &str, now: i64) {
        let host = host_of(address);
        let known = self.0.iter().position(|visit| visit.address == address);
        let title = known.map(|at| self.0.remove(at).title);
        self.0.push(Visit {
            address: address.to_owned(),
            title: title.unwrap_or_else(|| host.clone()),
            host,
            at: now,
        });
        let too_many = self.0.len().saturating_sub(MOST_VISITS);
        self.0.drain(..too_many);
    }

    /// A page says what it is called.
    pub fn name(&mut self, address: &str, title: &str) {
        let known = self.0.iter_mut().find(|visit| visit.address == address);
        if let Some(visit) = known.filter(|_| !title.is_empty()) {
            title.clone_into(&mut visit.title);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Those that have what is typed in their name or their address, the newest
    /// first.
    pub fn suggest(&self, typed: &str) -> Vec<Visit> {
        let query = typed.trim().to_lowercase();
        let fits = self.0.iter().rev().filter(|visit| visit.has(&query));
        fits.take(SUGGESTED).cloned().collect()
    }

    /// The bookmarks and the pages that have the query, as they are at `now`.
    pub fn list(&self, bookmarks: &[String], query: &str, now: i64) -> Pages {
        let query = query.trim().to_lowercase();
        let marked = bookmarks.iter();
        let marked = marked.filter(|address| address.to_lowercase().contains(&query));
        let fits = self.0.iter().rev().filter(|visit| visit.has(&query));
        let (recent, older) = fits.cloned().partition(|visit| now - visit.at < RECENT);
        Pages {
            bookmarks: marked.cloned().collect(),
            recent,
            older,
        }
    }
}

/// The bookmarks and the pages that were visited, the newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "KnownPages")
)]
pub struct Pages {
    pub bookmarks: Vec<String>,
    /// Of the last seven days.
    pub recent: Vec<Visit>,
    pub older: Vec<Visit>,
}

/// A server on this computer that serves what somebody works on.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DevServer {
    pub address: String,
    pub host: String,
    pub name: String,
    /// The folder whose terminal told of it.
    pub folder: Option<String>,
}

/// The dev servers of the folders, as long as the app runs: what a terminal
/// printed there, and what the user said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DevServers(Vec<Served>);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Served {
    folder: String,
    /// The end of what its terminals printed: an address may come in two pieces.
    tail: String,
    found: Option<String>,
    /// It goes before the one that was found.
    pinned: Option<String>,
}

impl DevServers {
    fn of(&mut self, folder: &str) -> &mut Served {
        let folder = folder.trim_end_matches('/');
        let at = self.0.iter().position(|served| served.folder == folder);
        let at = at.unwrap_or_else(|| {
            self.0.push(Served {
                folder: folder.to_owned(),
                ..Served::default()
            });
            self.0.len() - 1
        });
        &mut self.0[at]
    }

    /// A terminal that works in `folder` printed something. Whether another
    /// server is known now.
    pub fn hear(&mut self, folder: &str, printed: &str) -> bool {
        let served = self.of(folder);
        served.tail.push_str(printed);
        let mut from = served.tail.len().saturating_sub(TAIL);
        while !served.tail.is_char_boundary(from) {
            from += 1;
        }
        served.tail.drain(..from);
        if !served.tail.contains("://") {
            return false;
        }
        let found = served_at(&served.tail);
        let is_new = found.is_some() && found != served.found;
        if is_new {
            served.found = found;
        }
        is_new
    }

    /// The user says where the server of `folder` is. Only one on this computer
    /// is kept.
    pub fn pin(&mut self, folder: &str, address: &str) {
        let url = Url::parse(address).ok();
        let is_here = url.is_some_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1"))
        });
        if is_here {
            self.of(folder).pinned = Some(address.to_owned());
        }
    }

    /// Where the server of `folder` is.
    pub fn at(&self, folder: &str) -> Option<&str> {
        let folder = folder.trim_end_matches('/');
        let served = self.0.iter().find(|served| served.folder == folder)?;
        served.address()
    }

    /// Those of a session that works in `folder`: its own first, then those of
    /// the other folders, then those that its agent started.
    pub fn list(&self, folder: Option<&str>, heard: &Heard) -> Vec<DevServer> {
        let folder = folder.map(|folder| folder.trim_end_matches('/'));
        let own = |served: &&Served| Some(&*served.folder) == folder;
        let first = self.0.iter().filter(own);
        let others = self.0.iter().filter(|served| !own(served));
        let terminals = first.chain(others).filter_map(|served| {
            let name = served.folder.rsplit(['/', '\\']).next();
            let name = name.unwrap_or_default();
            Some((served.address()?, name, Some(served.folder.clone())))
        });
        let mut seen = HashSet::new();
        let agents = heard.servers().map(|(address, name)| (address, name, None));
        let all = terminals.chain(agents);
        all.filter(|(address, ..)| seen.insert(address.trim_end_matches('/').to_owned()))
            .map(|(address, name, folder)| DevServer {
                address: address.to_owned(),
                host: host_of(address),
                name: name.to_owned(),
                folder,
            })
            .collect()
    }
}

impl Served {
    fn address(&self) -> Option<&str> {
        self.pinned.as_deref().or(self.found.as_deref())
    }
}

fn served_at(printed: &str) -> Option<String> {
    served(printed).map(|port| format!("http://localhost:{port}"))
}
