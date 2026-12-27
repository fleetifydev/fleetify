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
/// After the width in the path of an icon whose shape is filled.
const FILLED: &str = "+";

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

            pub fn named(name: &str) -> Option<Self> {
                match name {
                    $($file => Some(Self::$name),)+
                    _ => None,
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
    Activity = "activity",
    Apple = "apple",
    Archive = "archive",
    ArrowDownWideNarrow = "arrow-down-wide-narrow",
    ArrowLeft = "arrow-left",
    ArrowRight = "arrow-right",
    ArrowRightLeft = "arrow-right-left",
    ArrowUp = "arrow-up",
    ArrowUpRight = "arrow-up-right",
    AtSign = "at-sign",
    Beer = "beer",
    BookMarked = "book-bookmark",
    BookOpen = "book-open",
    Bookmark = "bookmark",
    BookmarkCheck = "bookmark-check",
    Bot = "bot",
    Box = "box",
    Braces = "braces",
    Brain = "brain",
    Bug = "bug",
    Cable = "cable",
    ChartColumn = "chart-column",
    ChartNoAxesColumn = "chart-no-axes-column",
    Check = "check",
    ChevronDown = "chevron-down",
    ChevronLeft = "chevron-left",
    ChevronRight = "chevron-right",
    ChevronUp = "chevron-up",
    ChevronsDownUp = "chevrons-down-up",
    ChevronsUpDown = "chevrons-up-down",
    Circle = "circle",
    CircleAlert = "circle-exclamation-point",
    CircleArrowDown = "circle-arrow-down",
    CircleCheck = "circle-check",
    CircleCheckBig = "circle-check-big",
    CircleDot = "circle-dot",
    CircleSlash = "circle-slash",
    CircleStop = "circle-stop",
    CircleX = "circle-x",
    Clipboard = "clipboard",
    Clock = "clock-3",
    ClockFour = "clock",
    Cloud = "cloud",
    Code = "code",
    CodeXml = "code-xml",
    Coffee = "coffee",
    Cog = "cog",
    Command = "command",
    Container = "container",
    Copy = "copy",
    CornerDownLeft = "corner-down-left",
    Cpu = "cpu",
    Crosshair = "crosshair",
    Database = "database",
    Download = "download",
    Ellipsis = "ellipsis",
    EllipsisVertical = "ellipsis-vertical",
    ExternalLink = "external-link",
    Eye = "eye",
    EyeOff = "eye-off",
    File = "file",
    FileArchive = "file-archive",
    FileBraces = "file-braces",
    FileBracesCorner = "file-braces-corner",
    FileCode = "file-code",
    FileCodeCorner = "file-code-corner",
    FileDiff = "file-diff",
    FilePen = "file-pen",
    FilePlus = "file-plus",
    FileQuestionMark = "file-question-mark",
    FileImage = "file-image",
    FileText = "file-text",
    Film = "film",
    FlaskConical = "flask-conical",
    FoldVertical = "arrows-to-axis-dashed-horizontal",
    Folder = "folder",
    FolderGit = "folder-git-2",
    FolderInput = "folder-input",
    FolderOpen = "folder-open",
    FolderPlus = "folder-plus",
    FolderSearch = "folder-search",
    FolderTree = "folder-tree",
    Funnel = "funnel",
    Gauge = "gauge",
    Gem = "gem",
    GitBranch = "git-branch",
    GitFork = "git-fork",
    GitMerge = "git-merge",
    GitPullRequest = "git-pull-request",
    GitPullRequestDraft = "git-pull-request-draft",
    Github = "github",
    Globe = "globe",
    Hammer = "hammer",
    HardDrive = "hard-drive",
    Hash = "hash",
    Help = "circle-question-mark",
    Hexagon = "hexagon",
    Hourglass = "hourglass",
    History = "rotate-ccw-clock",
    Inbox = "inbox",
    Info = "info",
    KeyRound = "key-round",
    Keyboard = "keyboard",
    Laptop = "laptop",
    Layers = "layers",
    LayoutDashboard = "layout-dashboard",
    LayoutGrid = "layout-grid",
    LayoutTemplate = "layout-template",
    Library = "library",
    Lightbulb = "lightbulb",
    Link = "link",
    LinkHorizontal = "link-horizontal",
    List = "list",
    ListChecks = "list-checks",
    ListPlus = "list-plus",
    ListTodo = "list-todo",
    LoaderCircle = "loader-circle",
    Locate = "locate",
    Lock = "lock",
    LogIn = "log-in",
    LogOut = "log-out",
    Maximize = "maximize-2",
    Minimize = "minimize-2",
    MessageCircle = "message-circle",
    MessageSquare = "message-square",
    MessageSquareText = "message-square-text",
    MessagesSquare = "messages-square",
    Mic = "mic",
    Minus = "minus",
    Monitor = "monitor",
    Moon = "moon",
    Network = "network",
    NotebookPen = "notebook-pen",
    OctagonX = "octagon-x",
    Package = "package",
    PackageOpen = "package-open",
    Palette = "palette",
    PanelLeft = "panel-left",
    PanelRight = "panel-right",
    Paperclip = "paperclip",
    Pencil = "pencil",
    PencilLine = "pencil-line",
    Picture = "image",
    Pin = "pin",
    PinOff = "pin-off",
    Play = "play",
    Plug = "plug",
    Plus = "plus",
    Power = "power",
    Radio = "radio",
    RefreshCw = "refresh-cw",
    Repeat = "repeat",
    Replace = "replace",
    RotateCcw = "rotate-ccw",
    RotateCw = "rotate-cw",
    Route = "route",
    ScanEye = "scan-eye",
    Scissors = "scissors",
    ScrollText = "scroll-text",
    Search = "search",
    SearchCode = "search-code",
    Send = "send",
    Server = "server",
    Settings = "settings",
    Settings2 = "settings-2",
    Share2 = "share-2",
    Shield = "shield",
    ShieldAlert = "shield-exclamation-point",
    Share = "share",
    ShieldCheck = "shield-check",
    Ship = "ship",
    Slash = "slash",
    Sliders = "sliders-horizontal",
    Smartphone = "smartphone",
    Sparkles = "sparkles",
    Square = "square",
    Star = "star",
    SquareTerminal = "square-terminal",
    Store = "store",
    StickyNote = "sticky-note",
    Sun = "sun",
    Terminal = "terminal",
    TextSearch = "text-search",
    Timer = "timer",
    Trash2 = "trash",
    TriangleAlert = "triangle-exclamation-point",
    Undo = "undo-2",
    Upload = "upload",
    User = "user",
    UserRound = "user-round",
    Users = "users",
    Variable = "variable",
    Volume2 = "volume-2",
    Wand = "wand-sparkles",
    Webhook = "webhook",
    Workflow = "workflow",
    Wrench = "wrench",
    X = "x",
    Zap = "zap",
}

impl Icon {
    /// The icon that a tool call has ([`fleetify_viewmodel::steps::icon`]).
    pub fn of_step(name: &str) -> Self {
        Self::named(name).unwrap_or(Self::Wrench)
    }

    /// The path [`Assets`] gives this icon at, its lines `stroke` wide on
    /// Lucide's grid of 24.
    pub fn path(self, stroke: f32) -> SharedString {
        format!("icons/{}@{stroke}.svg", self.name()).into()
    }

    /// The same with its shape filled.
    pub fn filled_path(self, stroke: f32) -> SharedString {
        format!("icons/{}@{stroke}{FILLED}.svg", self.name()).into()
    }
}

macro_rules! logos {
    ($($file:literal),+ $(,)?) => {
        /// The name of the logo of a brand, by that brand's.
        pub fn brand_logo(name: &str) -> Option<&'static str> {
            const ALL: &[&str] = &[$($file),+];
            let is_it = |file: &&&str| {
                let file = file.strip_prefix("brands/");
                file.and_then(|file| file.strip_suffix(".svg")) == Some(name)
            };
            ALL.iter().find(is_it).copied()
        }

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
    "brands/airtable.svg",
    "brands/algolia.svg",
    "brands/anthropic.svg",
    "brands/apple.svg",
    "brands/asana.svg",
    "brands/atlassian.svg",
    "brands/auth0.svg",
    "brands/bitbucket.svg",
    "brands/box.svg",
    "brands/brave.svg",
    "brands/calendly.svg",
    "brands/circleci.svg",
    "brands/clerk.svg",
    "brands/clickup.svg",
    "brands/cloudflare.svg",
    "brands/confluence.svg",
    "brands/contentful.svg",
    "brands/databricks.svg",
    "brands/datadog.svg",
    "brands/digitalocean.svg",
    "brands/discord.svg",
    "brands/docker.svg",
    "brands/dropbox.svg",
    "brands/elasticsearch.svg",
    "brands/evernote.svg",
    "brands/figma.svg",
    "brands/firebase.svg",
    "brands/framer.svg",
    "brands/git.svg",
    "brands/github.svg",
    "brands/gitlab.svg",
    "brands/gmail.svg",
    "brands/googlecalendar.svg",
    "brands/googlecloud.svg",
    "brands/googledocs.svg",
    "brands/googledrive.svg",
    "brands/googlegemini.svg",
    "brands/googlemaps.svg",
    "brands/googlesheets.svg",
    "brands/grafana.svg",
    "brands/hubspot.svg",
    "brands/huggingface.svg",
    "brands/intercom.svg",
    "brands/jenkins.svg",
    "brands/jira.svg",
    "brands/kubernetes.svg",
    "brands/langchain.svg",
    "brands/linear.svg",
    "brands/mailchimp.svg",
    "brands/miro.svg",
    "brands/mistralai.svg",
    "brands/mixpanel.svg",
    "brands/mongodb.svg",
    "brands/mysql.svg",
    "brands/neon.svg",
    "brands/netlify.svg",
    "brands/notion.svg",
    "brands/npm.svg",
    "brands/obsidian.svg",
    "brands/ollama.svg",
    "brands/pagerduty.svg",
    "brands/paypal.svg",
    "brands/perplexity.svg",
    "brands/planetscale.svg",
    "brands/postgresql.svg",
    "brands/posthog.svg",
    "brands/prisma.svg",
    "brands/prometheus.svg",
    "brands/puppeteer.svg",
    "brands/railway.svg",
    "brands/raycast.svg",
    "brands/reddit.svg",
    "brands/redis.svg",
    "brands/render.svg",
    "brands/replicate.svg",
    "brands/resend.svg",
    "brands/sanity.svg",
    "brands/sentry.svg",
    "brands/shopify.svg",
    "brands/snowflake.svg",
    "brands/spotify.svg",
    "brands/sqlite.svg",
    "brands/storybook.svg",
    "brands/stripe.svg",
    "brands/supabase.svg",
    "brands/telegram.svg",
    "brands/terraform.svg",
    "brands/todoist.svg",
    "brands/trello.svg",
    "brands/turso.svg",
    "brands/upstash.svg",
    "brands/vercel.svg",
    "brands/webflow.svg",
    "brands/whatsapp.svg",
    "brands/wordpress.svg",
    "brands/x.svg",
    "brands/youtube.svg",
    "brands/zapier.svg",
    "brands/zendesk.svg",
    "brands/zoom.svg",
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
    "drawn/fleetify.svg",
    "drawn/groq-mark.svg",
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
    "routers/notdiamond.svg",
    "routers/openrouter.svg",
    "routers/portkey.png",
    "routers/requesty.png",
    "routers/vercel.svg",
    "routers/weave.png",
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
            let (stroke, is_filled) = match stroke.strip_suffix(FILLED) {
                Some(stroke) => (stroke, true),
                None => (stroke, false),
            };
            let stroke = format!("stroke-width=\"{stroke}\"");
            let mut source = source.replacen(FILE_STROKE, &stroke, 1);
            if is_filled {
                source = source.replacen("fill=\"none\"", "fill=\"#000\"", 1);
            }
            source.into_bytes().into()
        }))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Makes the app's typeface known to GPUI, and KaTeX's for math.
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
        // What formulas are set in.
        include_bytes!("../assets/fonts/Math-AMS.ttf").into(),
        include_bytes!("../assets/fonts/Math-Caligraphic.ttf").into(),
        include_bytes!("../assets/fonts/Math-CaligraphicBold.ttf").into(),
        include_bytes!("../assets/fonts/Math-Fraktur.ttf").into(),
        include_bytes!("../assets/fonts/Math-FrakturBold.ttf").into(),
        include_bytes!("../assets/fonts/Math-Main.ttf").into(),
        include_bytes!("../assets/fonts/Math-MainBold.ttf").into(),
        include_bytes!("../assets/fonts/Math-MainBoldItalic.ttf").into(),
        include_bytes!("../assets/fonts/Math-MainItalic.ttf").into(),
        include_bytes!("../assets/fonts/Math-MathBoldItalic.ttf").into(),
        include_bytes!("../assets/fonts/Math-MathItalic.ttf").into(),
        include_bytes!("../assets/fonts/Math-SansSerif.ttf").into(),
        include_bytes!("../assets/fonts/Math-SansSerifBold.ttf").into(),
        include_bytes!("../assets/fonts/Math-SansSerifItalic.ttf").into(),
        include_bytes!("../assets/fonts/Math-Script.ttf").into(),
        include_bytes!("../assets/fonts/Math-Size1.ttf").into(),
        include_bytes!("../assets/fonts/Math-Size2.ttf").into(),
        include_bytes!("../assets/fonts/Math-Size3.ttf").into(),
        include_bytes!("../assets/fonts/Math-Size4.ttf").into(),
        include_bytes!("../assets/fonts/Math-Typewriter.ttf").into(),
    ])
}

/// The first of these fonts that is installed, or the app's own.
fn first_installed(names: impl Iterator<Item = &'static str>, cx: &App) -> SharedString {
    let installed = cx.text_system().all_font_names();
    let is_there = |name: &&str| installed.iter().any(|other| other == name);
    let found = names.into_iter().find(is_there);
    SharedString::new_static(found.unwrap_or(FAMILY))
}

/// A serif font for a chat that is read like a book, in the design's order of
/// preference; the app ships none.
pub fn serif(cx: &App) -> SharedString {
    static FOUND: OnceLock<SharedString> = OnceLock::new();
    /// What `serif` is on Windows and on most Linux systems.
    const SYSTEMS: [&str; 5] = [
        "Times New Roman",
        "Liberation Serif",
        "Noto Serif",
        "DejaVu Serif",
        "FreeSerif",
    ];
    let find = || {
        let known = typography::chat::reading::FAMILY.iter().chain(&SYSTEMS);
        first_installed(known.copied(), cx)
    };
    FOUND.get_or_init(find).clone()
}

/// The font of the system's own windows (`system-ui`).
pub fn system_ui(cx: &App) -> SharedString {
    static FOUND: OnceLock<SharedString> = OnceLock::new();
    /// Windows' own, then what the usual Linux systems come with. GPUI shows
    /// a variable font in its default weight only, so the newer ones of the
    /// desktops aren't among them.
    const SYSTEMS: [&str; 4] = ["Segoe UI", "Noto Sans", "Ubuntu", "DejaVu Sans"];
    let find = || first_installed(SYSTEMS.into_iter(), cx);
    FOUND.get_or_init(find).clone()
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
        let known = typography::family::MONO.iter().chain(&SYSTEMS);
        first_installed(known.copied(), cx)
    };
    FOUND.get_or_init(find).clone()
}
