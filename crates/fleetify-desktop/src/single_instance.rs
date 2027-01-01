//! One app per Fleetify home.
//!
//! The backend marks the turns in flight as interrupted as it opens the
//! database, before it binds its port, so a second app on the same home would
//! cut off the first one's turns. An app takes the home's lock before it
//! starts the backend; one that finds it taken must not start it.
//!
//! What a second start wants is that the app shows. It says so to the one that
//! runs, through a door on the loopback interface whose number and key are in
//! the home, and ends. An app that is about to end has closed its door: then
//! the second start waits for the lock instead. That is how an app that
//! restarts itself after an update, whose new process begins before the old one
//! is gone, gets the home too.

use std::fs::{File, TryLockError};
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_core::private_fs::{self, Links};
use serde::{Deserialize, Serialize};

/// The lock's file in the home. It stays there; only the lock on it counts.
const LOCK_FILE: &str = "app.lock";
/// Where the door is of the app that holds the home, and the key to it.
const DOOR_FILE: &str = "app.door";

/// How long a second start waits for an app that ends: closing the browser of
/// the agents alone may take ten seconds.
const WAITS: Duration = Duration::from_secs(20);
const LOOKS_EVERY: Duration = Duration::from_millis(100);
/// How long one end waits for the other.
const ANSWERS_IN: Duration = Duration::from_secs(2);
/// How much a start may say, in bytes.
const LONGEST: u64 = 64 * 1024;
const OPENED: &[u8] = b"opened";

/// A home held by this process, until it is dropped or the process ends,
/// however it ends.
#[derive(Debug)]
pub struct HomeLock {
    /// Closed before the lock goes: the next one has a door of its own.
    door: Option<Door>,
    /// `None` where the home can't be locked ([`start_unlocked`]).
    #[allow(dead_code)]
    file: Option<File>,
}

/// Why a home couldn't be held.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error(
        "another Fleetify has its folder open, but doesn't answer. Quit it, then open Fleetify \
         again."
    )]
    Held,
    #[error("couldn't lock Fleetify's folder: {0}")]
    Io(#[from] io::Error),
}

/// What became of a start.
#[derive(Debug)]
pub enum Start {
    /// The home is this process's.
    First(HomeLock),
    /// Another one has it, and shows itself now. This one is to end.
    HandedOver,
}

/// Holds `home` (`fleetify_core::fleetify_home`) for this process, creating
/// it if it isn't there.
pub fn lock_home(home: &Path) -> Result<HomeLock, LockError> {
    private_fs::ensure_private_dir(home)?;
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => Ok(HomeLock {
            file: Some(file),
            door: None,
        }),
        Err(TryLockError::WouldBlock) => Err(LockError::Held),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// What this process was started with. A name that isn't Unicode is close to
/// what it was.
pub fn args() -> Vec<String> {
    let args = std::env::args_os().skip(1);
    args.map(|arg| arg.to_string_lossy().into_owned()).collect()
}

/// Holds `home` for this process, or hands `args`, what it was started with, to
/// the one that has it. It waits for one that is about to end.
///
/// # Errors
///
/// [`LockError::Held`] when another one has the home but doesn't answer, and
/// [`LockError::Io`] when the home can't be locked ([`start_unlocked`]).
pub fn start(home: &Path, args: &[String]) -> Result<Start, LockError> {
    let until = Instant::now() + WAITS;
    loop {
        match lock_home(home) {
            Ok(lock) => return Ok(Start::First(lock)),
            Err(LockError::Held) => {}
            Err(error) => return Err(error),
        }
        match knock(&home.join(DOOR_FILE), args) {
            Ok(()) => return Ok(Start::HandedOver),
            // It is still starting, or about to end.
            Err(error) => tracing::debug!(%error, "the app that runs doesn't answer"),
        }
        if Instant::now() >= until {
            return Err(LockError::Held);
        }
        std::thread::sleep(LOOKS_EVERY);
    }
}

/// As [`start`], for a home that can't be locked: one on a file system without locks,
/// say. Another app on it is found only by its door, and a start doesn't wait for one
/// that is about to end.
pub fn start_unlocked(home: &Path, args: &[String]) -> Start {
    match knock(&home.join(DOOR_FILE), args) {
        Ok(()) => Start::HandedOver,
        Err(_) => Start::First(HomeLock {
            door: None,
            file: None,
        }),
    }
}

impl HomeLock {
    /// Has `open` called with what a second start was started with, on a thread
    /// of its own, from now on until this is dropped or [`leaves`](Self::leaves).
    pub fn on_start(
        &mut self,
        home: &Path,
        open: impl Fn(Vec<String>) + Send + 'static,
    ) -> io::Result<()> {
        self.door = None;
        self.door = Some(Door::open(home.join(DOOR_FILE), open)?);
        Ok(())
    }

    /// The app is about to end. A start waits for that from now on.
    pub fn leaves(&mut self) {
        self.door = None;
    }
}

/// What is in [`DOOR_FILE`].
#[derive(Serialize, Deserialize)]
struct Address {
    port: u16,
    key: String,
    process: u32,
}

/// What a second start says.
#[derive(Serialize, Deserialize)]
struct Knock {
    key: String,
    args: Vec<String>,
}

/// Open until it is dropped.
#[derive(Debug)]
struct Door {
    file: PathBuf,
    at: SocketAddr,
    is_closed: Arc<AtomicBool>,
}

impl Door {
    fn open(file: PathBuf, open: impl Fn(Vec<String>) + Send + 'static) -> io::Result<Self> {
        // Only what runs on this computer reaches it, and only who can read the
        // home has the key.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let at = listener.local_addr()?;
        let key = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let address = Address {
            port: at.port(),
            key: key.clone(),
            process: std::process::id(),
        };
        write(&file, &serde_json::to_vec(&address)?)?;
        let is_closed = Arc::new(AtomicBool::new(false));
        let closed = is_closed.clone();
        std::thread::Builder::new()
            .name("second-start".to_owned())
            .spawn(move || {
                for visitor in listener.incoming() {
                    if closed.load(Ordering::Acquire) {
                        return;
                    }
                    let visitor = match visitor {
                        Ok(visitor) => visitor,
                        // Out of file handles, say: it would fail again at once.
                        Err(error) => {
                            tracing::warn!(%error, "a second start couldn't be let in");
                            std::thread::sleep(ANSWERS_IN);
                            continue;
                        }
                    };
                    match answer(visitor, &key) {
                        Ok(args) => open(args),
                        Err(error) => tracing::warn!(%error, "a second start wasn't understood"),
                    }
                }
            })?;
        Ok(Self {
            file,
            at,
            is_closed,
        })
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.is_closed.store(true, Ordering::Release);
        let _ = std::fs::remove_file(&self.file);
        // The thread waits for a visitor, and ends with this one.
        let _ = TcpStream::connect_timeout(&self.at, ANSWERS_IN);
    }
}

/// Lets a second start in that has the key, and returns what it says.
fn answer(mut visitor: TcpStream, key: &str) -> io::Result<Vec<String>> {
    visitor.set_read_timeout(Some(ANSWERS_IN))?;
    visitor.set_write_timeout(Some(ANSWERS_IN))?;
    let mut said = Vec::new();
    (&visitor).take(LONGEST).read_to_end(&mut said)?;
    let knock: Knock = serde_json::from_slice(&said)?;
    if knock.key != key {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another key",
        ));
    }
    visitor.write_all(OPENED)?;
    Ok(knock.args)
}

/// Says to the app whose door `file` names that it was started again.
fn knock(file: &Path, args: &[String]) -> io::Result<()> {
    let address: Address = serde_json::from_slice(&std::fs::read(file)?)?;
    let knock = serde_json::to_vec(&Knock {
        key: address.key,
        args: args.to_vec(),
    })?;
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, address.port));
    let mut door = TcpStream::connect_timeout(&at, ANSWERS_IN)?;
    door.set_read_timeout(Some(ANSWERS_IN))?;
    door.set_write_timeout(Some(ANSWERS_IN))?;
    let_it_come_forward(address.process);
    door.write_all(&knock)?;
    door.shutdown(std::net::Shutdown::Write)?;
    let mut answer = Vec::new();
    door.take(OPENED.len() as u64).read_to_end(&mut answer)?;
    if answer == OPENED {
        Ok(())
    } else {
        Err(io::Error::other("another program is behind the door"))
    }
}

/// Windows lets a program come to the front only if the one that the user
/// started last allows it.
#[cfg(windows)]
fn let_it_come_forward(process: u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    // SAFETY: it takes a number, and refuses one that is no process.
    unsafe { AllowSetForegroundWindow(process) };
}

#[cfg(not(windows))]
fn let_it_come_forward(_: u32) {}

/// Fills a file next to `file`, for the user's eyes only, and puts it in its
/// place.
fn write(file: &Path, text: &[u8]) -> io::Result<()> {
    let next = file.with_extension(format!("door.{}.tmp", std::process::id()));
    let written = private_fs::prepare_private_file(&next, Links::Skip)
        .and_then(|()| File::create(&next)?.write_all(text));
    let saved = written.and_then(|()| std::fs::rename(&next, file));
    if saved.is_err() {
        let _ = std::fs::remove_file(&next);
    }
    saved
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// A home whose lock can't be taken, as where the file system has none: a folder is
    /// in the place of its file.
    fn home_without_locks() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join(LOCK_FILE)).unwrap();
        home
    }

    #[test]
    fn a_home_that_cant_be_locked_is_told_from_one_that_is_held() {
        let home = home_without_locks();
        let start = start(home.path(), &[]);
        assert!(matches!(start, Err(LockError::Io(_))), "{start:?}");
    }

    #[test]
    fn without_a_lock_the_app_starts_and_a_second_one_still_finds_it() {
        let home = home_without_locks();
        let Start::First(mut first) = start_unlocked(home.path(), &[]) else {
            panic!("there is no other app");
        };
        let (tell, told) = mpsc::channel();
        let hears = move |args| tell.send(args).unwrap();
        first.on_start(home.path(), hears).unwrap();

        let args = ["--again".to_owned()];
        let second = start_unlocked(home.path(), &args);
        assert!(matches!(second, Start::HandedOver), "{second:?}");
        assert_eq!(told.recv_timeout(ANSWERS_IN).unwrap(), args);

        // It is gone: the next one starts.
        drop(first);
        let third = start_unlocked(home.path(), &[]);
        assert!(matches!(third, Start::First(_)), "{third:?}");
    }
}
