//! What this app was installed from, and how a newer one of that kind gets in
//! its place.
//!
//! The package says so itself, in the file [`MARK`] beside the program. A build
//! that no package put there has none. So it never updates, and never opens the
//! folders of the installed app by itself.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{ensure, Context as _};
use fleetify_core::process::command;

/// Holds the kind of the package: `deb`, `rpm`, `appimage` or `nsis`, and `app`
/// on macOS (`scripts/native/package.mjs`).
const MARK: &str = "package-format";

/// What the package says it is, if this app came from one.
fn mark() -> Option<String> {
    let program = std::env::current_exe().ok()?;
    // Nothing but programs belongs beside one in a Mac app.
    let mark = if cfg!(target_os = "macos") {
        program.parent()?.with_file_name("Resources").join(MARK)
    } else {
        program.with_file_name(MARK)
    };
    std::fs::read_to_string(mark).ok()
}

/// Whether this app was installed, and isn't a build of one's own.
pub fn is_installed() -> bool {
    mark().is_some()
}

/// What the app starts as it ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Next {
    program: PathBuf,
    args: Vec<OsString>,
    /// Started when that doesn't: the app as it still is.
    otherwise: Option<PathBuf>,
}

impl Next {
    pub fn new(program: PathBuf, args: Vec<OsString>) -> Self {
        Self {
            program,
            args,
            otherwise: None,
        }
    }

    /// Has `app` start when this can't be started, so that the user isn't left
    /// without one.
    pub fn or_else(mut self, app: PathBuf) -> Self {
        self.otherwise = Some(app);
        self
    }

    /// Starts it. A new Fleetify waits for this process to end
    /// ([`crate::single_instance`]).
    pub fn start(self) {
        let Err(error) = command(&self.program).args(&self.args).spawn() else {
            return;
        };
        tracing::error!(%error, "couldn't start the new version");
        let Some(app) = self.otherwise else {
            return;
        };
        if let Err(error) = command(app).args(own_args()).spawn() {
            tracing::error!(%error, "couldn't start the app again");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Deb,
    Rpm,
    AppImage,
    Nsis,
    /// A Mac app, whatever it was put in place from.
    App,
}

/// The package this app came from.
#[derive(Debug, Clone)]
pub struct Package {
    kind: Kind,
    /// What starts the app: the program, or the AppImage around it. As it was
    /// at the start, since a program that was replaced has no path any more.
    program: PathBuf,
}

impl Package {
    /// `None` for one that wasn't installed.
    pub(super) fn of_this_app() -> Option<Self> {
        let program = std::env::current_exe().ok()?;
        let kind = match mark()?.trim() {
            "deb" if cfg!(target_os = "linux") => Kind::Deb,
            "rpm" if cfg!(target_os = "linux") => Kind::Rpm,
            "appimage" if cfg!(target_os = "linux") => Kind::AppImage,
            "nsis" if cfg!(windows) => Kind::Nsis,
            "app" if cfg!(target_os = "macos") => Kind::App,
            other => {
                tracing::warn!(kind = other, "no updates: an unknown kind of package");
                return None;
            }
        };
        let program = match kind {
            // Its runtime says where it is. Unpacked, it can't be replaced.
            Kind::AppImage => PathBuf::from(std::env::var_os("APPIMAGE")?),
            _ => program,
        };
        Some(Self { kind, program })
    }

    /// As the releases call it.
    pub(super) fn name(&self) -> &'static str {
        match self.kind {
            Kind::Deb => "deb",
            Kind::Rpm => "rpm",
            Kind::AppImage => "appimage",
            Kind::Nsis => "nsis",
            Kind::App => "app",
        }
    }

    /// The system, as the releases call it.
    pub(super) fn system(&self) -> &'static str {
        match self.kind {
            Kind::Deb | Kind::Rpm | Kind::AppImage => "linux",
            Kind::Nsis => "windows",
            Kind::App => "darwin",
        }
    }

    /// Whether the releases also have it without its kind.
    pub(super) fn is_plain(&self) -> bool {
        matches!(self.kind, Kind::AppImage | Kind::Nsis | Kind::App)
    }

    /// Puts `file`, the package of `version`, in this one's place.
    pub(super) fn install(&self, version: &str, file: &[u8]) -> anyhow::Result<Next> {
        ensure!(self.kind.is_of(file), "the update is no {}", self.name());
        match self.kind {
            Kind::Deb => with_manager(DEB_MANAGERS, "update.deb", file)?,
            Kind::Rpm => with_manager(RPM_MANAGERS, "update.rpm", file)?,
            Kind::AppImage => replace(&self.program, file)?,
            Kind::Nsis => {
                let next = installer(version, file)?;
                return Ok(next.or_else(self.program.clone()));
            }
            Kind::App => {
                #[cfg(target_os = "macos")]
                return Ok(Next::new(
                    super::mac::replace(&self.program, file)?,
                    own_args(),
                ));
                #[cfg(not(target_os = "macos"))]
                anyhow::bail!("this is no Mac");
            }
        }
        Ok(Next::new(self.program.clone(), own_args()))
    }
}

impl Kind {
    /// Whether `file` begins as such a package does.
    fn is_of(self, file: &[u8]) -> bool {
        match self {
            Self::Deb => file.starts_with(b"!<arch>\ndebian-binary"),
            Self::Rpm => file.starts_with(&[0xed, 0xab, 0xee, 0xdb]),
            Self::AppImage => file.starts_with(b"\x7fELF") && file.get(8..11) == Some(b"AI\x02"),
            Self::Nsis => file.starts_with(b"MZ"),
            // A gzip file.
            Self::App => file.starts_with(&[0x1f, 0x8b]),
        }
    }
}

fn own_args() -> Vec<OsString> {
    std::env::args_os().skip(1).collect()
}

/// A new folder that only the user gets into: nobody else may change what is in
/// there before it is put in, with more rights than theirs.
pub(super) fn own_folder() -> std::io::Result<tempfile::TempDir> {
    let mut folder = tempfile::Builder::new();
    folder.prefix("fleetify-update-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        folder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    folder.tempdir()
}

/// What puts a package in, the first that is there. The last of each brings no
/// other package that the new version needs: `dpkg` would even leave it half
/// installed then. The others are what `scripts/release/install.sh` takes, and
/// they change nothing if something is missing.
const DEB_MANAGERS: &[Manager] = &[&["apt-get", "install", "--yes"], &["dpkg", "-i"]];
const RPM_MANAGERS: &[Manager] = &[
    &["dnf", "install", "--assumeyes"],
    &[
        "zypper",
        "--non-interactive",
        "install",
        "--allow-unsigned-rpm",
    ],
    &["rpm", "-U"],
];

/// Puts `file`, a `.deb` or an `.rpm`, in with a package manager that brings what
/// it needs besides. For the Tauri app, whose updater runs `dpkg -i` or `rpm -U`:
/// the native app that takes its place needs libraries that it doesn't.
///
/// `None` where that updater has to do it as before: for another kind of file, where
/// there is no such manager or it can't do it, and where `pkexec` can't ask for the
/// password, since that updater has a window of its own for it.
pub fn install_with_manager(file: &[u8]) -> Option<anyhow::Result<()>> {
    let is_deb = Kind::Deb.is_of(file);
    let (managers, name) = if is_deb {
        (DEB_MANAGERS, "update.deb")
    } else if Kind::Rpm.is_of(file) {
        (RPM_MANAGERS, "update.rpm")
    } else {
        return None;
    };
    let (_, managers) = managers.split_last()?;
    let manager = first_there(managers)?;
    if which::which("pkexec").is_err() {
        return None;
    }
    let staged = match Staged::new(name, file) {
        Ok(staged) => staged,
        Err(error) => return Some(Err(error)),
    };
    // It puts nothing in while any other package lacks something, which is nothing
    // to `dpkg`. Asked first, since `dpkg` must not come after a download that
    // failed: it would leave the app half installed.
    if is_deb && !staged.would_go_in(manager) {
        return None;
    }
    match staged.put_in(manager) {
        Err(Failed { code, .. }) if code == Some(NOT_AUTHORIZED) => None,
        // `rpm -U` changes nothing where something is missing.
        Err(Failed { code, .. }) if !is_deb && code != Some(CLOSED) => None,
        done => Some(done.map_err(Into::into)),
    }
}

/// What `pkexec` ends with when it couldn't get the right to run the manager:
/// nothing on this desktop asks for the password, or it was wrong (pkexec(1)).
const NOT_AUTHORIZED: i32 = 127;
/// And when the user closed the question.
const CLOSED: i32 = 126;

/// The manager put nothing in.
#[derive(Debug, thiserror::Error)]
#[error("{manager} ended with {}", .code.map_or("no code".to_owned(), |code| code.to_string()))]
struct Failed {
    manager: &'static str,
    /// What `pkexec` ended with, or the manager under it.
    code: Option<i32>,
}

type Manager = &'static [&'static str];

fn first_there(managers: &'static [Manager]) -> Option<Manager> {
    let is_there = |manager: &&Manager| which::which(manager[0]).is_ok();
    managers.iter().find(is_there).copied()
}

/// A package on its way in, in a folder that is gone with this.
struct Staged {
    _folder: tempfile::TempDir,
    package: PathBuf,
}

impl Staged {
    fn new(name: &str, file: &[u8]) -> anyhow::Result<Self> {
        let folder = own_folder()?;
        let package = folder.path().join(name);
        std::fs::write(&package, file)?;
        Ok(Self {
            _folder: folder,
            package,
        })
    }

    /// Whether `apt-get` would put it in, which it says without changing anything.
    fn would_go_in(&self, apt_get: Manager) -> bool {
        let mut asks = command(apt_get[0]);
        asks.args(&apt_get[1..])
            .arg("--simulate")
            .arg(&self.package);
        asks.stdout(Stdio::null()).stderr(Stdio::null());
        asks.status().is_ok_and(|ended| ended.success())
    }

    /// Has `manager` put it in. The system asks the user for that; Fleetify itself
    /// never takes a password.
    fn put_in(&self, manager: Manager) -> Result<(), Failed> {
        let mut asks = command("pkexec");
        let ended = asks.args(manager).arg(&self.package).status();
        let code = ended.ok().and_then(|ended| ended.code());
        if code == Some(0) {
            return Ok(());
        }
        let manager = manager[0];
        Err(Failed { manager, code })
    }
}

/// Has the system's package manager put `file` in.
fn with_manager(managers: &'static [Manager], name: &str, file: &[u8]) -> anyhow::Result<()> {
    let manager = first_there(managers).context("the system has no package manager for it")?;
    Staged::new(name, file)?.put_in(manager)?;
    Ok(())
}

/// Puts `file` where the AppImage `app` is, in one step: who starts it meanwhile
/// gets the old one or the new one.
fn replace(app: &Path, file: &[u8]) -> anyhow::Result<()> {
    // It may be a link, which stays.
    let app = app.canonicalize()?;
    let folder = app.parent().context("the AppImage is in no folder")?;
    let next = tempfile::Builder::new()
        .prefix(".fleetify-update-")
        .tempfile_in(folder)?;
    std::fs::write(next.path(), file)?;
    next.as_file()
        .set_permissions(app.metadata()?.permissions())?;
    next.as_file().sync_all()?;
    next.persist(&app)?;
    Ok(())
}

/// The installer has to wait until the app is gone, so it starts last. It shows
/// how far it is, asks nothing, and starts the new version.
fn installer(version: &str, file: &[u8]) -> anyhow::Result<Next> {
    let folder = own_folder()?;
    let installer = folder.path().join(format!("Fleetify_{version}_setup.exe"));
    std::fs::write(&installer, file)?;
    // It runs from there after this process.
    let _ = folder.keep();
    let args = ["/P", "/UPDATE", "/R"];
    Ok(Next::new(installer, args.map(OsString::from).to_vec()))
}
