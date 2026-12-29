//! A Mac app as the releases have it for its updates: `Fleetify.app` in a
//! `.tar.gz`.

use std::io::Read as _;

use anyhow::Context as _;
use flate2::read::GzDecoder;
use fleetify_core::process::command;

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
