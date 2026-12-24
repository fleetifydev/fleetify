//! The icons, agent logos and fonts the app draws with, compiled into it.
//! `scripts/native/gpui-icons.mjs` and `geist-fonts.py` write the files.

use std::borrow::Cow;
use std::sync::OnceLock;

use fleetify_tokens::typography;
use gpui::{App, AssetSource, SharedString};

/// The app's typeface. Its own name, so an installed Geist isn't used instead.
pub const FAMILY: &str = "Geist Static";

/// Lucide's stroke width, which the icon files have.
const FILE_STROKE: &str = "stroke-width=\"2\"";

macro_rules! icons {
    ($($name:ident = $file:literal),+ $(,)?) => {
        /// An icon of Lucide's.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon {
            $($name),+
        }

        impl Icon {
            fn name(self) -> &'static str {
                match self {
                    $(Self::$name => $file),+
                }
            }

            fn source(name: &str) -> Option<&'static str> {
                match name {
                    $($file => Some(include_str!(concat!("../assets/icons/", $file, ".svg"))),)+
                    _ => None,
                }
            }
        }
    };
}

icons! {
    ArrowUpRight = "arrow-up-right",
    Check = "check",
    ChevronDown = "chevron-down",
    ChevronLeft = "chevron-left",
    ChevronRight = "chevron-right",
    ChevronsUpDown = "chevrons-up-down",
    Ellipsis = "ellipsis",
    Help = "circle-question-mark",
    Library = "library",
    LogOut = "log-out",
    MessageCircle = "message-circle",
    MessageSquare = "message-square",
    Minus = "minus",
    Monitor = "monitor",
    Moon = "moon",
    Network = "network",
    PanelLeft = "panel-left",
    Pin = "pin",
    PinOff = "pin-off",
    Plus = "plus",
    Repeat = "repeat",
    Search = "search",
    Settings = "settings",
    Sliders = "sliders-horizontal",
    Square = "square",
    Store = "store",
    Sun = "sun",
    UserRound = "user-round",
    Workflow = "workflow",
    X = "x",
}

impl Icon {
    /// The path [`Assets`] gives this icon at, its lines `stroke` wide on
    /// Lucide's grid of 24.
    pub fn path(self, stroke: f32) -> SharedString {
        format!("icons/{}@{stroke}.svg", self.name()).into()
    }
}

macro_rules! logos {
    ($($file:literal),+ $(,)?) => {
        /// The file of an agent's logo, by its name.
        pub fn logo_file(file: &str) -> Option<&'static [u8]> {
            match file {
                $($file => Some(include_bytes!(concat!("../assets/logos/", $file))),)+
                _ => None,
            }
        }
    };
}

logos!(
    "antigravity.svg",
    "claude.svg",
    "cline.svg",
    "cloudflare.svg",
    "codex-dark.png",
    "codex-light.png",
    "deepseek.svg",
    "drawn/aider.svg",
    "drawn/antigravity-small.svg",
    "drawn/auto.svg",
    "drawn/copilot.svg",
    "drawn/custom.svg",
    "drawn/groq.svg",
    "drawn/hermes.svg",
    "drawn/openai.svg",
    "drawn/openrouter.svg",
    "gemini.svg",
    "goose.svg",
    "grok-dark.png",
    "grok.svg",
    "higgsfield.svg",
    "kilocode.svg",
    "kimi.svg",
    "kiro-color.svg",
    "nvidia.svg",
    "oh-my-pi-light.svg",
    "oh-my-pi.svg",
    "ollama.svg",
    "openclaw-color.svg",
    "opencode-light.svg",
    "opencode.svg",
    "perplexity.svg",
    "pi.svg",
    "qwen-color.svg",
);

/// What GPUI loads by path: the icons, at any stroke width.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let icon = path
            .strip_prefix("icons/")
            .and_then(|path| path.strip_suffix(".svg"))
            .and_then(|path| path.split_once('@'))
            .and_then(|(name, stroke)| Some((Icon::source(name)?, stroke)));
        Ok(icon.map(|(source, stroke)| {
            let stroke = format!("stroke-width=\"{stroke}\"");
            source.replacen(FILE_STROKE, &stroke, 1).into_bytes().into()
        }))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Makes the app's typeface known to GPUI.
///
/// # Errors
///
/// When the system's text renderer refuses a font.
pub fn load_fonts(cx: &App) -> anyhow::Result<()> {
    cx.text_system().add_fonts(vec![
        include_bytes!("../assets/fonts/Geist-400.ttf").into(),
        include_bytes!("../assets/fonts/Geist-500.ttf").into(),
        include_bytes!("../assets/fonts/Geist-600.ttf").into(),
        include_bytes!("../assets/fonts/Geist-700.ttf").into(),
    ])
}

/// The system's monospace, in the design's order of preference; the app ships
/// none.
pub fn mono(cx: &App) -> SharedString {
    static FOUND: OnceLock<SharedString> = OnceLock::new();
    /// What `monospace` is on Windows and on most Linux systems.
    const SYSTEMS: [&str; 5] = [
        "Consolas",
        "DejaVu Sans Mono",
        "Noto Sans Mono",
        "Liberation Mono",
        "Ubuntu Mono",
    ];
    let find = || {
        let installed = cx.text_system().all_font_names();
        let known = typography::family::MONO.iter().chain(&SYSTEMS);
        let found = known
            .copied()
            .find(|name| installed.iter().any(|other| other == name));
        SharedString::new_static(found.unwrap_or(FAMILY))
    };
    FOUND.get_or_init(find).clone()
}
