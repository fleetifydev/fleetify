//! An agent's sign-in, which runs out of sight: where it is at, and what its
//! output asks of the user (`stores/cli-login-store.ts`,
//! `lib/cli-login-output.ts`).

use std::sync::LazyLock;

use regex::Regex;
use url::Url;

use crate::js;

/// The account that is an agent's own login on this computer.
pub const SYSTEM: &str = "system";

/// Whose sign-in it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SignInKey {
    pub agent: String,
    /// `None` for the agent's own login.
    pub account: Option<String>,
}

impl SignInKey {
    pub fn new(agent: &str, account: Option<&str>) -> Self {
        Self {
            agent: agent.to_owned(),
            account: account.filter(|id| *id != SYSTEM).map(str::to_owned),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Starting,
    /// For the user, in the browser.
    Waiting,
    /// The agent is asked whether it is signed in now.
    Checking,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignIn {
    pub phase: Phase,
    /// What the agent asks of the user.
    pub asked: Asked,
    /// Whether the code it asked for was sent.
    pub code_sent: bool,
    pub error: Option<String>,
}

impl SignIn {
    pub fn is_running(&self) -> bool {
        matches!(
            self.phase,
            Phase::Starting | Phase::Waiting | Phase::Checking
        )
    }
}

/// What the output of a sign-in says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The page to sign in on. Never the agent's own on this computer.
    pub url: Option<String>,
    /// A code to confirm there.
    pub code: Option<String>,
    /// Whether it waits for a code that the page shows.
    pub wants_code: bool,
    pub signed_in_as: Option<String>,
}

macro_rules! patterns {
    ($($name:ident = $pattern:literal;)*) => {$(
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("a valid pattern"));
    )*};
}

patterns! {
    ESCAPES = r"\x1B(?:[@-Z\\-_]|\[[0-?]*[ -/]*[@-~]|\][^\x07\x1B]*(?:\x07|\x1B\\))";
    ADDRESS = r#"(?i)https?://[^\s"'<>]+"#;
    // A plain `code=` has to have the shape of a code to confirm: an OAuth
    // callback has a `code=` too.
    CODE_IN_ADDRESS =
        r"(?i)[?&](?:user_code=([A-Za-z0-9-]+)|code=([A-Z0-9]{4}-[A-Z0-9]{4})(?:[&#]|$))";
    CODE_ASKED_FOR = r"(?i)enter (?:the )?code:?\s+([A-Za-z0-9][A-Za-z0-9-]{3,})";
    CODE_ALONE = r"(?-u:\b)([A-Z0-9]{4}-[A-Z0-9]{4})(?-u:\b)";
    WANTS_CODE = r"(?i)paste (?:the |your )?(?:authorization |auth )?code";
    // Up to its end: what is on the same line after it was printed later.
    PROMPT = r"(?i)^.*?paste (?:the |your )?(?:authorization |auth )?code[^>:]*[>:]\s*";
    SIGNED_IN_AS = r"(?i)signed in (?:successfully )?as\s+(\S+)";
    SAYS_NOTHING = r"(?i)^(?:waiting for|https?://)";
}

/// The most of a line that an error shows.
const LINE: usize = 160;

fn is_on_this_computer(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else {
        return true;
    };
    let host = url.host_str().unwrap_or_default();
    matches!(host, "localhost" | "0.0.0.0" | "[::1]") || host.starts_with("127.")
}

fn without_stop(text: &str) -> String {
    text.trim_end_matches(['.', ',']).to_owned()
}

impl Asked {
    /// Reads everything a sign-in has printed so far.
    pub fn read(output: &str) -> Self {
        // A terminal ends lines with escapes too: with nothing in their place
        // an address would run into the next word.
        let text = ESCAPES.replace_all(output, " ");
        let mut addresses = ADDRESS.find_iter(&text).map(|found| {
            let cut = [')', ']', '.', ',', ';', '\'', '"'];
            found.as_str().trim_end_matches(cut)
        });
        let url = addresses.find(|address| !is_on_this_computer(address));
        // Not in the addresses: what secures an OAuth sign-in can look like a
        // code.
        let prose = ADDRESS.replace_all(&text, " ");
        let in_url = url.and_then(|url| CODE_IN_ADDRESS.captures(url));
        let code = in_url
            .as_ref()
            .and_then(|found| found.get(1).or(found.get(2)))
            .or_else(|| CODE_ASKED_FOR.captures(&prose)?.get(1))
            .or_else(|| CODE_ALONE.captures(&prose)?.get(1));
        let signed_in_as = SIGNED_IN_AS.captures(&text).and_then(|found| found.get(1));
        Self {
            url: url.map(str::to_owned),
            code: code.map(|code| without_stop(code.as_str())),
            wants_code: WANTS_CODE.is_match(&text),
            signed_in_as: signed_in_as.map(|name| without_stop(name.as_str())),
        }
    }
}

/// The last thing a sign-in printed that says something.
fn last_words(output: &str) -> Option<String> {
    let text = ESCAPES.replace_all(output, " ");
    let lines = text.split(['\r', '\n']).rev();
    let mut lines = lines.map(|line| js::trim(&PROMPT.replace(line, "")).to_owned());
    let line = lines.find(|line| {
        !line.is_empty() && !WANTS_CODE.is_match(line) && !SAYS_NOTHING.is_match(line)
    })?;
    Some(if js::len(&line) > LINE {
        format!("{}…", js::head(&line, LINE - 3))
    } else {
        line
    })
}

/// Why a sign-in that ended with `exit_code` signed nobody in, `None`
/// for one that went without a trace.
pub fn failure(output: &str, exit_code: Option<i64>) -> String {
    match (exit_code, last_words(output)) {
        (Some(0), _) => "The sign-in finished, but the agent still isn't signed in.".to_owned(),
        (_, Some(words)) => format!("The sign-in stopped: {words}"),
        (None, None) => "The sign-in stopped.".to_owned(),
        (Some(code), None) => format!("The sign-in exited with code {code}."),
    }
}
