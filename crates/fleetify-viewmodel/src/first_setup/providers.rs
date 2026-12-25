//! The agents and providers that the set-up offers, and how they stand on this
//! computer.

use std::collections::{HashMap, HashSet};

use fleetify_client::protocol::{FoundProviders, ScannedAgent};

/// How a provider is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// A program to install and sign in to.
    Program,
    /// The one that runs models on this computer.
    Ollama,
    /// A package of Python's, and then a key.
    Package,
    /// A key.
    Key,
    /// A key, which may be in the environment under this name already.
    KeyIn(&'static str),
}

/// What the set-up offers.
#[derive(Debug, PartialEq, Eq)]
pub struct Offered {
    pub id: &'static str,
    pub name: &'static str,
    /// Whose logo it has.
    pub logo: &'static str,
    pub about: &'static str,
    pub way: Way,
}

impl Offered {
    /// Whether it is listed with the programs, and not with the keys.
    pub fn is_program(&self) -> bool {
        matches!(self.way, Way::Program | Way::Ollama)
    }

    /// What the button says that opens the field for its key.
    pub fn key_action(&self) -> &'static str {
        if self.wants_account() {
            "Set up"
        } else {
            "Add key"
        }
    }

    /// Whether its key goes with the ID of an account.
    pub fn wants_account(&self) -> bool {
        self.id == "cloudflare-workers-ai"
    }

    /// The page to get a key at.
    pub fn key_page(&self) -> Option<&'static str> {
        Some(match self.id {
            "openai" => "https://platform.openai.com/api-keys",
            "anthropic" => "https://console.anthropic.com/settings/keys",
            "gemini-api" | "antigravity-sdk" => "https://aistudio.google.com/apikey",
            "deepseek" => "https://platform.deepseek.com/api_keys",
            "grok" => "https://console.x.ai/",
            "kimi-api" => "https://platform.moonshot.ai/console/api-keys",
            "perplexity" => "https://www.perplexity.ai/account/api/keys",
            "nvidia-nim" => "https://build.nvidia.com/",
            "openrouter" => "https://openrouter.ai/keys",
            "ollama-cloud" => "https://ollama.com/settings/keys",
            "cloudflare-workers-ai" => "https://dash.cloudflare.com/?to=/:account/ai/workers-ai",
            _ => return None,
        })
    }

    /// The words that lead there.
    pub fn key_page_says(&self) -> String {
        if self.wants_account() {
            "Create a Workers AI API token".to_owned()
        } else {
            format!("Get your {} API key", self.name)
        }
    }

    /// What its field says while it is empty.
    pub fn key_hint(&self) -> String {
        if self.wants_account() {
            "API token".to_owned()
        } else {
            format!("Paste your {} API key", self.name)
        }
    }
}

const fn program(id: &'static str, name: &'static str, about: &'static str) -> Offered {
    Offered {
        id,
        name,
        logo: id,
        about,
        way: Way::Program,
    }
}

const fn key(id: &'static str, name: &'static str, logo: &'static str) -> Offered {
    Offered {
        id,
        name,
        logo,
        about: "API key",
        way: Way::Key,
    }
}

/// All of them, as they are listed.
pub static OFFERED: [Offered; 29] = [
    program("claude-code", "Claude Code", "Anthropic CLI"),
    program("codex-cli", "Codex CLI", "OpenAI CLI"),
    program("kimi-code", "Kimi Code", "Moonshot CLI"),
    program(
        "antigravity-cli",
        "Antigravity CLI",
        "Google's terminal agent (OAuth)",
    ),
    program("opencode", "OpenCode", "CLI agent"),
    Offered {
        logo: "grok",
        ..program("grok-build", "Grok Build", "CLI agent")
    },
    program("github-copilot", "GitHub Copilot", "CLI agent"),
    program("hermes-agent", "Hermes Agent", "CLI agent (multi-provider)"),
    program("kilo-cli", "Kilo CLI", "CLI agent (free models)"),
    program("cline-cli", "Cline", "CLI agent"),
    program("qwen-code", "Qwen Code", "Qwen CLI"),
    program("goose", "Goose", "CLI agent (multi-provider)"),
    program("kiro-cli", "Kiro CLI", "AWS CLI agent"),
    program("oh-my-pi", "oh-my-pi", "CLI agent (multi-provider)"),
    program("pi-agent", "Pi", "CLI agent (multi-provider)"),
    program("openclaw", "OpenClaw", "Personal AI agent (Gateway)"),
    Offered {
        about: "Python SDK + Gemini key",
        way: Way::Package,
        ..key("antigravity-sdk", "Antigravity SDK", "antigravity-cli")
    },
    Offered {
        way: Way::Ollama,
        ..program("ollama", "Ollama", "Local models")
    },
    Offered {
        about: "API key (ollama.com)",
        ..key("ollama-cloud", "Ollama Cloud", "ollama")
    },
    Offered {
        way: Way::KeyIn("openai"),
        ..key("openai", "OpenAI", "openai")
    },
    Offered {
        about: "API key (Claude API)",
        ..key("anthropic", "Anthropic", "claude-code")
    },
    Offered {
        about: "API key (Gemini API)",
        way: Way::KeyIn("gemini"),
        ..key("gemini-api", "Gemini", "gemini-api")
    },
    key("deepseek", "DeepSeek", "deepseek"),
    key("grok", "Grok (xAI)", "grok"),
    key("kimi-api", "Kimi (Moonshot)", "kimi-code"),
    key("perplexity", "Perplexity", "perplexity"),
    key("nvidia-nim", "NVIDIA NIM", "nvidia-nim"),
    Offered {
        about: "API key — 100s of models",
        ..key("openrouter", "OpenRouter", "openrouter")
    },
    Offered {
        about: "API key + account id",
        ..key(
            "cloudflare-workers-ai",
            "Cloudflare Workers AI",
            "cloudflare-workers-ai",
        )
    },
];

/// The one with the ID `id`.
pub fn offered(id: &str) -> Option<&'static Offered> {
    OFFERED.iter().find(|one| one.id == id)
}

/// What there is on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// By their IDs.
    pub agents: HashMap<String, ScannedAgent>,
    pub others: FoundProviders,
}

impl Found {
    /// Whether the program `of` is on this computer.
    pub fn has(&self, of: &Offered) -> bool {
        match of.way {
            Way::Program | Way::Package => {
                self.agents.get(of.id).is_some_and(|agent| agent.installed)
            }
            Way::Ollama => self.others.ollama.installed || self.others.ollama.running,
            Way::Key | Way::KeyIn(_) => false,
        }
    }

    /// Whether it can be used as it is.
    fn is_ready(&self, of: &Offered) -> bool {
        match of.way {
            Way::Program | Way::Package => {
                let agent = self.agents.get(of.id);
                agent.is_some_and(|agent| agent.installed && agent.authenticated)
            }
            Way::Ollama => self.others.ollama.running,
            Way::KeyIn(name) => self.others.has_key(name),
            Way::Key => false,
        }
    }
}

/// The mark before how a provider stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mark {
    /// It is its turn soon.
    #[default]
    Pending,
    Running,
    Good,
    /// There is something left to do.
    Open,
    Bad,
}

/// How a provider stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stand {
    pub mark: Mark,
    pub says: String,
}

impl Stand {
    pub fn new(mark: Mark, says: impl Into<String>) -> Self {
        let says = says.into();
        Self { mark, says }
    }

    pub fn ready() -> Self {
        Self::new(Mark::Good, "Ready")
    }

    pub fn running(says: &str) -> Self {
        Self::new(Mark::Running, says)
    }

    /// As `found` has it: `None` where the backend couldn't be asked.
    pub fn of(of: &Offered, found: Option<&Found>) -> Self {
        let Some(found) = found else {
            return Self::new(Mark::Bad, "Scan unreachable");
        };
        match of.way {
            Way::Program | Way::Package if found.is_ready(of) => Self::ready(),
            Way::Program | Way::Package if found.has(of) => Self::new(Mark::Open, "Sign-in needed"),
            Way::Program | Way::Package => Self::new(Mark::Bad, "Not installed"),
            Way::Ollama if !found.is_ready(of) => Self::new(Mark::Bad, "Not running"),
            Way::Ollama => Self::new(
                Mark::Good,
                match found.others.ollama.models.len() {
                    0 => "Ready · no models".to_owned(),
                    1 => "Ready · 1 model".to_owned(),
                    many => format!("Ready · {many} models"),
                },
            ),
            Way::KeyIn(_) if found.is_ready(of) => Self::new(Mark::Good, "Key found"),
            Way::KeyIn(_) | Way::Key => Self::new(Mark::Open, "Add key in Settings"),
        }
    }
}

/// Whether `of` can be used: as it was found, or since it was set up here.
pub fn is_ready(of: &Offered, found: Option<&Found>, set_up: &HashSet<&'static str>) -> bool {
    set_up.contains(of.id) || found.is_some_and(|found| found.is_ready(of))
}

/// "A", "A and B", "A, B, and C"
pub fn human_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [one, other] => format!("{one} and {other}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    }
}

fn names(of: &[&'static Offered]) -> String {
    let bold: Vec<_> = of.iter().map(|one| format!("**{}**", one.name)).collect();
    human_list(&bold)
}

/// What the set-up says once it has looked at all that the user picked.
pub fn readout(
    picked: &[&'static Offered],
    found: Option<&Found>,
    set_up: &HashSet<&'static str>,
) -> String {
    if found.is_none() {
        return "Couldn't reach the backend to verify — but you can finish setup any time from \
                **Settings → Providers**."
            .to_owned();
    }
    let mut ready = Vec::new();
    // By what they lack, in the order that it first comes up.
    let mut lacking: Vec<(String, Vec<&'static Offered>)> = Vec::new();
    for &one in picked {
        let stand = Stand::of(one, found);
        if is_ready(one, found, set_up) {
            ready.push(one);
        } else if let Some((_, same)) = lacking.iter_mut().find(|(says, _)| *says == stand.says) {
            same.push(one);
        } else {
            lacking.push((stand.says, vec![one]));
        }
    }
    if lacking.is_empty() {
        return match picked {
            [one] => format!(
                "**{}** is good to go — installed, signed in, and reachable.",
                one.name
            ),
            _ => format!("All set — {} are ready.", names(&ready)),
        };
    }
    let lines: Vec<_> = lacking
        .iter()
        .map(|(says, of)| format!("- {} {}.", names(of), lacks(says, of.len() > 1)))
        .collect();
    let lines = lines.join("\n");
    if ready.is_empty() {
        return format!(
            "Looks like a couple of things still need a touch:\n\n{lines}\n\nYou can finish setup \
             from **Settings → Providers** any time."
        );
    }
    let be = if ready.len() == 1 { "is" } else { "are" };
    format!(
        "{} {be} ready. A couple still need attention:\n\n{lines}\n\nYou can finish those from \
         **Settings → Providers** whenever.",
        names(&ready)
    )
}

/// What is said of the providers that stand as `says`.
fn lacks(says: &str, are_many: bool) -> String {
    let (be, need) = if are_many {
        ("are", "need")
    } else {
        ("is", "needs")
    };
    match says {
        "Not installed" => format!("{be} not installed"),
        "Not running" => format!("{be} not running"),
        "Sign-in needed" => format!("still {need} to sign in"),
        "Add key in Settings" => format!("{need} a key in Settings"),
        _ => format!("{be} not ready ({})", says.to_lowercase()),
    }
}
