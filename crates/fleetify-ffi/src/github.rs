//! Signing in to GitHub, for Fleetify and the agents
//! (`integrations/github-connect-dialog.tsx`). A sign-in goes on when the dialog
//! closes: it is the whole app's.

use fleetify_host::github::GitHubSetup;
use fleetify_host::mcp_servers::McpStore;
use fleetify_viewmodel::github::{
    Attempt, Cli, GitHub as Known, Identity, Installation, Link, Method,
};
use tokio::runtime::Handle;
use tokio::sync::{watch, Mutex, Notify};

use crate::Core;

/// How the user signs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum GitHubMethod {
    /// Fleetify's own app on GitHub, in the browser.
    Oauth,
    /// GitHub's CLI on this computer.
    Cli,
}

impl From<GitHubMethod> for Method {
    fn from(method: GitHubMethod) -> Self {
        match method {
            GitHubMethod::Oauth => Self::Oauth,
            GitHubMethod::Cli => Self::Cli,
        }
    }
}

impl From<Method> for GitHubMethod {
    fn from(method: Method) -> Self {
        match method {
            Method::Oauth => Self::Oauth,
            Method::Cli => Self::Cli,
        }
    }
}

/// An account or an organization whose repositories Fleetify may use.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GitHubOrganization {
    pub id: String,
    pub name: String,
    pub is_organization: bool,
    pub badge: String,
    /// Where its picture is.
    pub picture: Option<String>,
    /// Where the user changes what Fleetify may do there.
    pub page: String,
}

impl From<&Installation> for GitHubOrganization {
    fn from(of: &Installation) -> Self {
        Self {
            id: of.id.clone(),
            name: of.name().to_owned(),
            is_organization: of.is_organization,
            badge: of.badge().to_owned(),
            picture: of.picture.clone(),
            page: of.page(),
        }
    }
}

/// Who is signed in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum GitHubIdentity {
    Oauth {
        login: String,
        /// When the account was linked, in milliseconds since 1970.
        since: Option<i64>,
        organizations: Vec<GitHubOrganization>,
    },
    Cli {
        login: String,
    },
}

impl GitHubIdentity {
    fn of(identity: Identity) -> Self {
        match identity {
            Identity::Oauth(link) => Self::Oauth {
                login: link.login.clone(),
                since: Link::linked_at(link),
                organizations: link.installations.iter().map(Into::into).collect(),
            },
            Identity::Cli(login) => Self::Cli {
                login: login.to_owned(),
            },
        }
    }
}

/// How GitHub's CLI stands on this computer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum GitHubCli {
    /// It is being looked at.
    Unknown,
    Missing,
    SignedOut,
    SignedIn {
        login: String,
    },
}

/// A sign-in that waits for the user.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GitHubAttempt {
    pub by: GitHubMethod,
    /// What the user types on GitHub's page.
    pub code: Option<String>,
    /// GitHub's page, as far as the user may have to open it themselves.
    pub page: Option<String>,
}

impl From<&Attempt> for GitHubAttempt {
    fn from(attempt: &Attempt) -> Self {
        Self {
            by: attempt.by.into(),
            code: attempt.code.clone(),
            page: attempt.page.clone(),
        }
    }
}

/// The sign-in, as the user sees it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GitHubLook {
    /// It is known whether somebody is signed in.
    pub is_known: bool,
    /// It isn't paused.
    pub is_on: bool,
    pub identity: Option<GitHubIdentity>,
    pub cli: GitHubCli,
    pub attempt: Option<GitHubAttempt>,
    /// Why the last attempt didn't work.
    pub error: Option<String>,
}

impl From<&Known> for GitHubLook {
    fn from(now: &Known) -> Self {
        Self {
            is_known: now.is_known(),
            is_on: now.choice.is_on,
            identity: now.identity().map(GitHubIdentity::of),
            cli: match &now.cli {
                Cli::Unknown => GitHubCli::Unknown,
                Cli::Missing => GitHubCli::Missing,
                Cli::SignedOut => GitHubCli::SignedOut,
                Cli::SignedIn(login) => GitHubCli::SignedIn {
                    login: login.clone(),
                },
            },
            attempt: now.attempt.as_ref().map(Into::into),
            error: now.error.clone(),
        }
    }
}

/// See the module's words.
#[derive(uniffi::Object)]
pub struct GitHubSignIn {
    setup: GitHubSetup,
    mcp: McpStore,
    runtime: Handle,
    /// Held by whoever waits for the next change.
    changes: Mutex<watch::Receiver<Known>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    /// Looks who is signed in, and how GitHub's CLI stands.
    pub fn github(&self) -> GitHubSignIn {
        self.github.look();
        GitHubSignIn {
            changes: Mutex::new(self.github.shown()),
            setup: self.github.clone(),
            mcp: self.mcp.clone(),
            runtime: self.link.handle().clone(),
            closed: Notify::new(),
        }
    }
}

#[uniffi::export]
impl GitHubSignIn {
    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.closed.notify_one();
    }

    pub fn look(&self) -> GitHubLook {
        (&*self.setup.shown().borrow()).into()
    }

    /// Signs the user in. The CLI needs nothing more where it already is.
    pub fn connect(&self, by: GitHubMethod) {
        self.setup.connect(by.into());
    }

    /// Has the user install Fleetify's app on one more organization.
    pub fn add_organization(&self) {
        self.setup.add_organization();
    }

    /// Stops the sign-in that waits.
    pub fn cancel(&self) {
        self.setup.cancel();
    }

    /// Stops using the sign-in. The CLI itself stays signed in.
    pub fn disconnect(&self) {
        self.setup.disconnect();
    }

    /// Pauses GitHub, or goes on with it.
    pub fn turn(&self, on: bool) {
        self.setup.switch(on);
    }

    /// Looks at the MCP `server` that uses the sign-in, once the user is done
    /// with it.
    pub fn look_at(&self, server: String) {
        let (setup, mcp) = (self.setup.clone(), self.mcp.clone());
        self.runtime.spawn(async move {
            // It answers for the sign-in that the backend knows of.
            setup.tell().await;
            // It says itself what went wrong.
            let _ = mcp.probe(&server).await;
        });
    }
}
