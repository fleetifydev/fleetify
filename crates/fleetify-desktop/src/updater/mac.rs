//! A Mac app as the releases have it for its updates: `Fleetify.app` in a
//! `.tar.gz`.

use std::ffi::OsStr;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{ensure, Context as _};
use flate2::read::GzDecoder;
use fleetify_core::process::command;

/// Puts the app in `archive` where the one of `program` is, and says which program
/// starts it. The old one is back in its place if that fails.
pub(super) fn replace(program: &Path, archive: &[u8]) -> anyhow::Result<PathBuf> {
    let app = app_of(program).context("the app is in no .app")?;
    // macOS runs an app from there that came from the internet and wasn't moved
    // since. Nothing can be put there.
    ensure!(
        !app.iter().any(|part| part == "AppTranslocation"),
        "macOS runs the app from a place of its own: it has to be moved to Applications first"
    );
    let starts = info(archive)?;
    let starts = starts.get("CFBundleExecutable");
    let starts = starts.and_then(plist::Value::as_string);
    let starts = app
        .join("Contents/MacOS")
        .join(starts.context("the app names no program")?);
    let around = app.parent().context("the app is in no folder")?;
    // Beside the app, so that it takes no more than a new name. Where the user may
    // not write, somewhere else, and an administrator has to agree.
    let (folder, is_allowed) = match hidden_folder().tempdir_in(around) {
        Ok(folder) => (folder, true),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            (super::package::own_folder()?, false)
        }
        Err(error) => return Err(error.into()),
    };
    let new = unpack(archive, folder.path())?;
    let old = folder.path().join("old");
    if !is_allowed || !swap(app, &new, &old)? {
        swap_as_administrator(app, &new, &old)?;
    }
    // Has the Finder and the Dock look at it anew.
    let touched = command("/usr/bin/touch").arg(app).status();
    if let Err(error) = touched {
        tracing::debug!(%error, "couldn't touch the new app");
    }
    Ok(starts)
}

/// `Fleetify.app`, of `Fleetify.app/Contents/MacOS/Fleetify`.
fn app_of(program: &Path) -> Option<&Path> {
    let app = program.ancestors().nth(3)?;
    let is_app = app.extension() == Some(OsStr::new("app"));
    (is_app && program.starts_with(app.join("Contents/MacOS"))).then_some(app)
}

fn hidden_folder() -> tempfile::Builder<'static, 'static> {
    let mut folder = tempfile::Builder::new();
    folder.prefix(".fleetify-update-");
    folder
}

/// The app of `archive`, whole and as it was signed.
fn unpack(archive: &[u8], folder: &Path) -> anyhow::Result<PathBuf> {
    let mut archive = tar::Archive::new(GzDecoder::new(archive));
    archive.set_preserve_permissions(true);
    archive.unpack(folder)?;
    let mut apps = Vec::new();
    for entry in folder.read_dir()? {
        apps.push(entry?.path());
    }
    let [app] = apps.as_slice() else {
        anyhow::bail!("the update holds more than an app");
    };
    let is_whole = command("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(app)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(is_whole.success(), "the new app isn't as it was signed");
    Ok(app.clone())
}

/// Puts `new` in the place of `app`, which goes to `old`. False when the user may
/// not do that.
fn swap(app: &Path, new: &Path, old: &Path) -> anyhow::Result<bool> {
    match std::fs::rename(app, old) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::PermissionDenied => return Ok(false),
        Err(error) => return Err(error).context("the app can't be moved away"),
    }
    if let Err(error) = std::fs::rename(new, app) {
        std::fs::rename(old, app).context("the old app can't be put back")?;
        return Err(error).context("the new app can't be put in place");
    }
    Ok(true)
}

/// As [`swap`], once an administrator agreed. macOS asks for that itself: Fleetify
/// sees no password.
fn swap_as_administrator(app: &Path, new: &Path, old: &Path) -> anyhow::Result<()> {
    const ASKS: &str = r#"on run argv
set theApp to quoted form of item 1 of argv
set theNew to quoted form of item 2 of argv
set theOld to quoted form of item 3 of argv
set away to "/bin/mv -f " & theApp & " " & theOld
set inPlace to "/bin/mv -f " & theNew & " " & theApp
set back to "/bin/mv -f " & theOld & " " & theApp
do shell script away & " && { " & inPlace & " || { " & back & "; exit 1; }; }" with prompt "Fleetify wants to install its update." with administrator privileges
end run"#;
    let asks = command("/usr/bin/osascript")
        .args(["-e", ASKS])
        .args([app, new, old])
        .output()?;
    let says = String::from_utf8_lossy(&asks.stderr);
    ensure!(asks.status.success(), "it wasn't put in: {}", says.trim());
    Ok(())
}

/// Far more than an app's `Info.plist` has.
const LARGEST_PLIST: u64 = 1 << 20;

/// The oldest macOS that the app in `archive` starts on, if that is newer than
/// this one, with this one: an app that needs it would be put in all the same, and
/// not open any more.
pub(super) fn newer_system(archive: &[u8]) -> anyhow::Result<Option<(System, System)>> {
    let needed = needed_system(archive)?;
    let own = own_system()?;
    Ok((needed > own).then_some((needed, own)))
}

fn needed_system(archive: &[u8]) -> anyhow::Result<System> {
    let info = info(archive)?;
    let needed = info
        .get("LSMinimumSystemVersion")
        .and_then(plist::Value::as_string);
    System::parse(needed.context("the app names no oldest macOS")?)
}

fn info(archive: &[u8]) -> anyhow::Result<plist::Dictionary> {
    let mut archive = tar::Archive::new(GzDecoder::new(archive));
    for entry in archive.entries()? {
        let entry = entry?;
        // Not one of an app or a framework inside.
        let is_it = entry.path()?.iter().skip(1).eq(["Contents", "Info.plist"]);
        if is_it {
            let mut info = Vec::new();
            entry.take(LARGEST_PLIST).read_to_end(&mut info)?;
            return Ok(plist::from_bytes(&info)?);
        }
    }
    anyhow::bail!("no app is in there")
}

fn own_system() -> anyhow::Result<System> {
    let says = command("/usr/bin/sw_vers")
        .arg("-productVersion")
        // With this it would call itself 10.16.
        .env_remove("SYSTEM_VERSION_COMPAT")
        .output()?;
    System::parse(&String::from_utf8(says.stdout)?)
}

/// A version of macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct System([u32; 3]);

impl System {
    fn parse(text: &str) -> anyhow::Result<Self> {
        let mut numbers = [0; 3];
        for (number, part) in numbers.iter_mut().zip(text.trim().split('.')) {
            let read = part.parse();
            *number = read.with_context(|| format!("no version of macOS: {text}"))?;
        }
        Ok(Self(numbers))
    }
}

/// As Apple writes it: 14, 13.7 and 13.7.1.
impl std::fmt::Display for System {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            [major, 0, 0] => write!(f, "{major}"),
            [major, minor, 0] => write!(f, "{major}.{minor}"),
            [major, minor, patch] => write!(f, "{major}.{minor}.{patch}"),
        }
    }
}
