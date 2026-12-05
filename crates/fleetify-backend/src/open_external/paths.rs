//! Which local paths may be opened or revealed, and opening one.

use super::*;

/// Why a path isn't opened or revealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathRefused {
    /// A Windows network (`\\server\share`, `\\?\UNC\…`) or device (`\\.\…`)
    /// path: looking at one signs in to the host.
    NetworkOrDevice,
    /// Not an absolute path.
    Relative,
    /// It can't be resolved: it doesn't exist, or can't be read (why).
    Unresolvable(String),
    /// Opened from the UI, it is neither a folder nor a file with one of the
    /// [`DOCUMENT_EXTENSIONS`].
    NotDocumentOrFolder,
    /// Under WSL, a character PowerShell acts on.
    UnsafeCharacter(char),
    /// On macOS, an app bundle or another package, which `open` launches.
    Package,
}

impl fmt::Display for PathRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NetworkOrDevice => write!(f, "it is a network or device path"),
            Self::Relative => write!(f, "it isn't an absolute path"),
            Self::Unresolvable(error) => write!(f, "it can't be resolved ({error})"),
            Self::NotDocumentOrFolder => write!(f, "it is neither a folder nor a document"),
            Self::UnsafeCharacter(c) => {
                write!(f, "it holds a character that isn't allowed here: {c:?}")
            }
            Self::Package => write!(f, "it is an application or another package"),
        }
    }
}

impl std::error::Error for PathRefused {}

impl From<PathRefused> for io::Error {
    fn from(refused: PathRefused) -> Self {
        let kind = match refused {
            PathRefused::Unresolvable(_) => io::ErrorKind::NotFound,
            _ => io::ErrorKind::InvalidInput,
        };
        io::Error::new(kind, format!("this path can't be opened: {refused}"))
    }
}

/// Why opening a path from the UI failed.
#[derive(Debug)]
pub enum OpenPathError {
    /// The path was refused, so nothing was launched.
    Refused(PathRefused),
    /// The system couldn't open it.
    Launch(io::Error),
}

impl fmt::Display for OpenPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refused) => write!(f, "this path can't be opened: {refused}"),
            Self::Launch(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for OpenPathError {}

/// Opens a file or folder the app chose itself (the logs folder, its own
/// config file) with the system's default handler. `path` must be absolute:
/// a relative one would be resolved against the working directory.
pub fn open_path(path: &Path) -> io::Result<()> {
    let target = checked_path(path, Check::AppChosen, PathRules::current(), &SystemFs)?;
    launch(target.as_os_str())
}

/// Opens a folder, or a file with one of the [`DOCUMENT_EXTENSIONS`], that
/// the UI asks for (`shell_open_path`), with the system's default handler.
pub fn open_ui_path(path: &Path) -> Result<(), OpenPathError> {
    let target = checked_path(path, Check::FromUi, PathRules::current(), &SystemFs)
        .map_err(OpenPathError::Refused)?;
    launch(target.as_os_str()).map_err(OpenPathError::Launch)
}

/// The path of an existing item to show, selected, in the file manager
/// (`shell_show_item_in_folder`). Nothing is launched: a fallback that opens
/// its folder goes through [`open_path`]. The whole path is resolved and
/// checked, but what comes back is the item itself in its resolved folder:
/// a symlink is selected, not its target. An unusual name (on Windows, one
/// that reads as a drive path) falls back to the resolved path.
pub fn path_to_reveal(path: &Path) -> Result<PathBuf, PathRefused> {
    checked_path(path, Check::Reveal, PathRules::current(), &SystemFs)
}

/// Extensions of the files the UI may open (`shell_open_path`), compared
/// case-insensitively: the documents and config files the Library lists
/// (`.md` and Cursor's `.mdc` rules, `.toml`, `.json`, `.yaml`, OpenCode's
/// `.ts` plugin hooks) and a few plain-text kinds. Nothing Windows runs:
/// ShellExecute starts executables, scripts and shortcuts.
pub const DOCUMENT_EXTENSIONS: [&str; 11] = [
    "md", "markdown", "mdc", "txt", "json", "jsonc", "yaml", "yml", "toml", "log", "ts",
];

/// Extensions of the macOS packages `/usr/bin/open` launches instead of
/// showing (application bundles, plug-ins, installers), compared
/// case-insensitively.
pub const MACOS_PACKAGE_EXTENSIONS: [&str; 16] = [
    "app",
    "appex",
    "bundle",
    "framework",
    "plugin",
    "prefpane",
    "kext",
    "pkg",
    "mpkg",
    "xpc",
    "qlgenerator",
    "mdimporter",
    "saver",
    "service",
    "action",
    "workflow",
];

/// Whether `path`, read as a Windows path, is a network path
/// (`\\server\share…`, `//server/share…`, `\\?\UNC\…`) or a device path
/// (`\\.\…`, any other `\\?\` path, an NT `\??\` path). That is any path
/// starting with two separators, except a verbatim local disk path
/// (`\\?\C:\…`). On Windows, looking at such a path, even to check that it
/// exists, can sign in to its host over SMB and hand it the user's NTLM
/// hash; Explorer and ShellExecute connect the same way. A string helper, so
/// it is tested on every platform; the checks apply it on Windows.
pub fn is_windows_network_or_device_path(path: &str) -> bool {
    let separator = |b: &u8| matches!(b, b'\\' | b'/');
    match path.as_bytes() {
        [first, b'?', b'?', fourth, ..] if separator(first) && separator(fourth) => true,
        [first, second, ..] if separator(first) && separator(second) => {
            !is_verbatim_disk_path(path)
        }
        _ => false,
    }
}

/// Whether `path` is a verbatim local disk path: `\\?\`, a drive letter and
/// `:`, then nothing or `\`.
fn is_verbatim_disk_path(path: &str) -> bool {
    path.strip_prefix(r"\\?\")
        .is_some_and(|rest| match rest.as_bytes() {
            [drive, b':'] => drive.is_ascii_alphabetic(),
            [drive, b':', b'\\', ..] => drive.is_ascii_alphabetic(),
            _ => false,
        })
}

/// Whether `path`'s last component names a package: lowercased, it ends in
/// `.` and one of the [`MACOS_PACKAGE_EXTENSIONS`], so a folder named just
/// `.app` counts too (`Path::extension` sees no extension in a dot name).
/// On macOS, `open` would launch it.
pub fn is_macos_package(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let name = name.to_string_lossy().to_lowercase();
    MACOS_PACKAGE_EXTENSIONS.iter().any(|extension| {
        name.strip_suffix(extension)
            .is_some_and(|stem| stem.ends_with('.'))
    })
}

/// Whether a path is refused because the app runs under WSL (`is_wsl`):
/// `open::that` hands it to `wslview` there, which resolves it and pastes it
/// into PowerShell's `Start "<path>"`. A path holding a character that would
/// end that string or act inside it ([`powershell_character`]) is refused.
/// The checks apply it to the resolved path, which is what wslview pastes.
pub fn refused_under_wsl(path: &Path, is_wsl: bool) -> bool {
    is_wsl && powershell_character(path).is_some()
}

/// The first character of `path` that PowerShell acts on inside a
/// double-quoted string: a double quote, or a typographic quote it reads as
/// one (U+201C, U+201D, U+201E), a backtick, a `$` (`$(…)` runs, `$env:X`
/// expands), or a control character.
fn powershell_character(path: &Path) -> Option<char> {
    path.to_string_lossy().chars().find(|c| {
        matches!(c, '"' | '\u{201C}' | '\u{201D}' | '\u{201E}' | '`' | '$') || c.is_control()
    })
}

/// Whether `path` names a file with one of the [`DOCUMENT_EXTENSIONS`].
fn has_document_extension(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            DOCUMENT_EXTENSIONS
                .iter()
                .any(|document| document.eq_ignore_ascii_case(extension))
        })
}

/// What a path is checked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Check {
    /// A file or folder the app chose itself ([`open_path`]).
    AppChosen,
    /// A folder or document the UI asks for ([`open_ui_path`]).
    FromUi,
    /// An item to show in the file manager ([`path_to_reveal`]).
    Reveal,
}

/// The platform rules a path is checked against.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PathRules {
    /// Windows: network and device paths are refused.
    pub(super) windows: bool,
    /// macOS: packages are refused.
    pub(super) macos: bool,
    /// WSL: characters PowerShell acts on are refused.
    pub(super) wsl: bool,
}

impl PathRules {
    /// The rules of the platform the app runs on.
    fn current() -> Self {
        Self {
            windows: cfg!(windows),
            macos: cfg!(target_os = "macos"),
            wsl: running_under_wsl(),
        }
    }
}

/// What a resolved path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Folder,
    File,
    Other,
}

/// The filesystem as the checks use it, so tests can see which calls run.
pub(super) trait PathFs {
    /// `path` with its symlinks and `..` resolved: on Windows without the
    /// `\\?\` prefix, which the shell doesn't take.
    fn resolve(&self, path: &Path) -> io::Result<PathBuf>;
    /// What the resolved `path` is.
    fn kind(&self, path: &Path) -> io::Result<Kind>;
}

/// The real filesystem.
pub(super) struct SystemFs;

impl PathFs for SystemFs {
    fn resolve(&self, path: &Path) -> io::Result<PathBuf> {
        fleetify_core::canonicalize_no_verbatim(path)
    }

    fn kind(&self, path: &Path) -> io::Result<Kind> {
        let metadata = std::fs::metadata(path)?;
        Ok(if metadata.is_dir() {
            Kind::Folder
        } else if metadata.is_file() {
            Kind::File
        } else {
            Kind::Other
        })
    }
}

/// The path to open (or reveal) for `path`, or why it isn't opened:
///
/// 1. On Windows, a network or device path is refused as given, before
///    anything touches the filesystem: resolving it would already sign in to
///    its host. It must also be absolute.
/// 2. It is resolved: symlinks and `..` (`fs.resolve`).
/// 3. What it resolved to is checked, so a symlink is judged by where it
///    leads: for a path from the UI, a folder or a document extension; for
///    anything launched, the macOS package and WSL rules. (The resolved path
///    isn't checked for a network path: a mapped network drive resolves to
///    its share, and resolving has already made any connection.)
/// 4. The resolved path is returned: it is what gets opened, never `path`.
///    An item to reveal is returned as itself, in its resolved folder
///    (`fs.resolve(parent)` joined with its name), so the file manager
///    selects what was clicked: a symlink, not where it leads. A root, a
///    path ending in `..`, or a name that isn't one plain component on its
///    own ([`is_plain_name`]) is revealed as resolved: the path checked.
pub(super) fn checked_path(
    path: &Path,
    check: Check,
    rules: PathRules,
    fs: &impl PathFs,
) -> Result<PathBuf, PathRefused> {
    if rules.windows && is_windows_network_or_device_path(&path.to_string_lossy()) {
        return Err(PathRefused::NetworkOrDevice);
    }
    if !path.is_absolute() {
        return Err(PathRefused::Relative);
    }
    let unresolvable = |error: io::Error| PathRefused::Unresolvable(error.to_string());
    let resolved = fs.resolve(path).map_err(unresolvable)?;
    if check == Check::FromUi {
        match fs.kind(&resolved) {
            Ok(Kind::Folder) => {}
            Ok(Kind::File) if has_document_extension(&resolved) => {}
            _ => return Err(PathRefused::NotDocumentOrFolder),
        }
    }
    // Revealing selects the item in the file manager and launches nothing;
    // a fallback that opens its folder goes through `open_path`.
    if check == Check::Reveal {
        return match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) if is_plain_name(name) => fs
                .resolve(parent)
                .map(|folder| folder.join(name))
                .map_err(unresolvable),
            _ => Ok(resolved),
        };
    }
    if rules.macos && is_macos_package(&resolved) {
        return Err(PathRefused::Package);
    }
    if rules.wsl {
        if let Some(c) = powershell_character(&resolved) {
            return Err(PathRefused::UnsafeCharacter(c));
        }
    }
    Ok(resolved)
}

/// Whether `name`, on its own, is one plain path component, which `join`
/// appends to a folder. On Windows a name that starts with a drive letter
/// and `:` (`Z::$DATA` names the default stream of a file `Z`) reads as a
/// path on that drive, and `join` would put it in the folder's place.
pub(super) fn is_plain_name(name: &OsStr) -> bool {
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    )
}
