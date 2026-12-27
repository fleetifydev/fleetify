//! Signing in to Fleetify, and who is signed in as the app starts.

use fleetify_desktop::auth;
use fleetify_viewmodel::account::Account;

use crate::Link;

/// What is known of the user's sign-in as the app starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    SignedIn(Account),
    /// The sign-in server can't be reached. The sign-in that was saved is kept,
    /// and the app goes on with it.
    Unreachable,
    SignedOut,
}

/// What an app hears of the sign-in without asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInEvent {
    /// The user signed out, here or from another device, or the sign-in server
    /// took the sign-in back.
    SignedOut,
    /// The system's keychain didn't take it, so the next launch starts without.
    NotKept,
}

impl SignInEvent {
    /// The name of the events that the desktop services send for it.
    pub const NAME: &str = "fleet:auth-event";

    pub fn read(payload: &serde_json::Value) -> Option<Self> {
        match payload["kind"].as_str()? {
            "signed-out" => Some(Self::SignedOut),
            "keychain-unavailable" => Some(Self::NotKept),
            _ => None,
        }
    }
}

impl Link {
    /// Looks who is signed in. It asks the sign-in server.
    pub async fn standing(&self) -> Standing {
        let check = auth::get_state().await;
        if check.signed_out {
            self.identity_changed().await;
        }
        let state = &check.state;
        if state["signedIn"] == true {
            Standing::SignedIn(Account::read(&state["user"]))
        } else if state["transient"] == true {
            Standing::Unreachable
        } else {
            Standing::SignedOut
        }
    }

    /// Signs the user in with their browser. Done when they are back from there,
    /// which may take them minutes; `Err` says why it didn't work.
    pub async fn sign_in(&self) -> Result<Account, String> {
        auth::sign_in().await.map_err(|error| error.message)?;
        let user = auth::userinfo().await;
        // It reads the keychain, which the user shouldn't have to wait for.
        self.handle().spawn(self.identity_changed());
        user.map(|user| Account::read(&user))
            .map_err(|error| error.message)
    }

    /// Signs the user out, and takes from the backend what it has of theirs.
    pub async fn sign_out(&self) {
        auth::sign_out().await;
        self.identity_changed().await;
    }
}
