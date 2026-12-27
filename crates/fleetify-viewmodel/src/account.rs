//! Who is signed in, and what the sign-in screen says
//! (`onboarding/welcome-screen.tsx`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Who is signed in, as the app shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub id: Option<String>,
    /// What the account itself has.
    pub own_name: Option<String>,
    pub email: Option<String>,
}

impl Account {
    /// Reads what the sign-in server says of a user.
    pub fn read(user: &Value) -> Self {
        let text = |key: &str| user[key].as_str().map(str::to_owned);
        Self {
            id: text("sub").or_else(|| text("id")),
            own_name: text("name"),
            email: text("email"),
        }
    }

    pub fn name(&self) -> &str {
        match (&self.own_name, &self.email) {
            (Some(name), _) => name,
            (None, Some(email)) => email.split('@').next().unwrap_or(email),
            (None, None) => "User",
        }
    }

    /// The first letters of the name's first two words.
    pub fn initials(&self) -> String {
        let words = self.name().split_whitespace();
        let letters: String = words
            .filter_map(|word| word.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect();
        if letters.is_empty() {
            "U".to_owned()
        } else {
            letters
        }
    }

    /// What the account's own page calls the user.
    pub fn full_name(&self) -> &str {
        let name = self.own_name.as_deref().or(self.email.as_deref());
        name.unwrap_or("Anonymous")
    }

    /// The letters that stand for the user on that page: of the account's own
    /// name, or the first of the address.
    pub fn full_initials(&self) -> String {
        let words = self.own_name.as_deref().unwrap_or_default();
        let letters: String = words
            .split_whitespace()
            .take(2)
            .filter_map(|word| word.chars().next())
            .collect();
        let letters = if letters.is_empty() {
            let email = self.email.as_deref().unwrap_or_default();
            email.chars().next().unwrap_or('?').to_string()
        } else {
            letters
        };
        letters.to_uppercase()
    }

    /// The start and the end of its ID, if it has one.
    pub fn short_id(&self) -> Option<String> {
        let id = self.id.as_deref().filter(|id| !id.is_empty())?;
        let letters: Vec<char> = id.chars().collect();
        let start: String = letters.iter().take(8).collect();
        let end: String = letters
            .iter()
            .skip(letters.len().saturating_sub(4))
            .collect();
        Some(format!("{start}…{end}"))
    }
}

pub const PROMISE: &str = "Think it. Your fleet builds it.";
pub const WHAT_IT_DOES: &str =
    "Run every agent side by side. See every move, track every dollar, stay in control.";
pub const SIGN_IN: &str = "Sign in with Fleetify";
/// What the button says until the user is back from the browser.
pub const SIGNING_IN: &str = "Opening browser…";

/// Some of the agents it works with, under "Works with" and before "& more".
pub const WORKS_WITH: [&str; 4] = ["claude-code", "codex-cli", "ollama", "kimi-code"];

/// What signing in accepts: text, and the pages that some of it leads to.
pub const ACCEPTS: [(&str, Option<&str>); 5] = [
    ("By signing in, you agree to the ", None),
    ("Terms of Service", Some("https://fleetify.dev/legal/terms")),
    (" and acknowledge the ", None),
    ("Privacy Policy", Some("https://fleetify.dev/legal/privacy")),
    (".", None),
];

/// What is said when the system didn't keep the sign-in.
pub const NOT_KEPT: &str = "Fleetify couldn't save your sign-in to the system keychain, so you'll \
     need to sign in again next time. On Linux, install or unlock GNOME Keyring or KWallet to \
     stay signed in.";
