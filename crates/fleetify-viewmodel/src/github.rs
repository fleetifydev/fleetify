//! The GitHub sign-in that Fleetify and its agents use
//! (`hooks/use-github-identity.ts`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clock;

/// How the user is signed in to GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// Fleetify's own app on GitHub, in the browser.
    Oauth,
    /// GitHub's CLI on this computer.
    Cli,
}

impl Method {
    /// What the backend calls it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Oauth => "oauth",
            Self::Cli => "cli",
        }
    }
}

/// What the user chose. It is kept from one launch to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Choice {
    pub method: Option<Method>,
    /// Whether GitHub isn't paused.
    pub is_on: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            method: None,
            is_on: true,
        }
    }
}

impl Choice {
    /// The sign-in to use now.
    pub fn in_use(self) -> Option<Method> {
        self.method.filter(|_| self.is_on)
    }
}

/// The account that Fleetify's app on GitHub is linked to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Link {
    pub login: String,
    /// RFC 3339.
    pub connected_at: Option<String>,
    pub installations: Vec<Installation>,
}

impl Link {
    /// Reads the link as `fleetify_desktop::github_link` gives it.
    pub fn read(of: &Value) -> Option<Self> {
        Some(Self {
            login: text(of, "github_login")?,
            connected_at: text(of, "connected_at"),
            installations: Installation::read_all(&of["installations"]),
        })
    }

    /// When it was linked, in milliseconds since 1970.
    pub fn linked_at(&self) -> Option<i64> {
        clock::parse(self.connected_at.as_deref()?)
    }
}

/// An account or an organization whose repositories the app may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installation {
    pub id: String,
    account: Option<String>,
    pub is_organization: bool,
    /// Where its picture is.
    pub picture: Option<String>,
}

impl Installation {
    pub fn read_all(of: &Value) -> Vec<Self> {
        let all = of.as_array().into_iter().flatten();
        all.filter_map(Self::read).collect()
    }

    fn read(of: &Value) -> Option<Self> {
        let id = match &of["installation_id"] {
            Value::Number(id) => id.to_string(),
            Value::String(id) if !id.is_empty() => id.clone(),
            _ => return None,
        };
        Some(Self {
            id,
            account: text(of, "account_login"),
            is_organization: of["account_type"] == "Organization",
            picture: text(of, "account_avatar_url"),
        })
    }

    pub fn name(&self) -> &str {
        self.account.as_deref().unwrap_or("(unknown)")
    }

    pub fn badge(&self) -> &'static str {
        if self.is_organization {
            "Org"
        } else {
            "Personal"
        }
    }

    /// Where the user changes what the app may do there.
    pub fn page(&self) -> String {
        let id = &self.id;
        match &self.account {
            Some(account) if self.is_organization => {
                format!("https://github.com/organizations/{account}/settings/installations/{id}")
            }
            _ => format!("https://github.com/settings/installations/{id}"),
        }
    }
}

/// How GitHub's CLI stands on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Cli {
    /// It is being looked at.
    #[default]
    Unknown,
    Missing,
    SignedOut,
    /// Signed in, as this user.
    SignedIn(String),
}

impl Cli {
    /// Reads what `fleetify_desktop::git::has_gh_cli` found.
    pub fn read(of: &Value) -> Self {
        if of["ok"] != true {
            return Self::Missing;
        }
        let login = text(of, "ghLogin").filter(|_| of["authed"] == true);
        login.map_or(Self::SignedOut, Self::SignedIn)
    }
}

/// A sign-in that waits for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub by: Method,
    /// What the user types on GitHub's page.
    pub code: Option<String>,
    /// GitHub's page, as far as the user may have to open it themselves.
    pub page: Option<String>,
}

impl Attempt {
    pub fn new(by: Method) -> Self {
        Self {
            by,
            code: None,
            page: None,
        }
    }
}

/// The sign-in, as the user sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitHub {
    pub choice: Choice,
    /// The account that is linked, whether or not that is what the user chose.
    /// `None` until it is read.
    pub link: Option<Option<Link>>,
    pub cli: Cli,
    pub attempt: Option<Attempt>,
    /// Why the last attempt didn't work.
    pub error: Option<String>,
    /// How often the choice was changed, and the backend told of it.
    pub told: usize,
    /// How often a sign-in went through.
    pub sign_ins: usize,
}

/// Who is signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Identity<'a> {
    Oauth(&'a Link),
    /// As this user.
    Cli(&'a str),
}

impl Identity<'_> {
    pub fn login(&self) -> &str {
        match self {
            Self::Oauth(link) => &link.login,
            Self::Cli(login) => login,
        }
    }
}

impl GitHub {
    /// Whether it is known if somebody is signed in.
    pub fn is_known(&self) -> bool {
        match self.choice.method {
            Some(Method::Oauth) => self.link.is_some(),
            Some(Method::Cli) => self.cli != Cli::Unknown,
            None => true,
        }
    }

    pub fn identity(&self) -> Option<Identity<'_>> {
        match self.choice.method? {
            Method::Oauth => self.link.as_ref()?.as_ref().map(Identity::Oauth),
            Method::Cli => match &self.cli {
                Cli::SignedIn(login) => Some(Identity::Cli(login)),
                _ => None,
            },
        }
    }
}

fn text(of: &Value, field: &str) -> Option<String> {
    let text = of[field].as_str().filter(|text| !text.is_empty());
    text.map(str::to_owned)
}
