//! A terminal: a program, and the screen that it writes to
//! (`workspace/xterm-shell.tsx`, `remote/remote-terminal-dialog.tsx`).

use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use fleetify_content::terminal::{Colors, Held, Place, Press, Screen, Size};
use fleetify_desktop::events::EventSink;
use fleetify_desktop::pty;
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::sleep;

use crate::browser::KnownServers;
use crate::servers;

/// How long a size has to stay before the program hears of it: each makes a
/// shell write its prompt anew.
const SETTLES: Duration = Duration::from_millis(80);

/// What a program starts with at least, whatever it is told.
const LEAST: Size = Size {
    columns: 40,
    rows: 8,
};

const RESTARTS: &str = " Restart it from the terminal’s menu.";

/// What a terminal is opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    /// The user's shell, in a folder of this computer's.
    Shell {
        folder: Option<String>,
        /// Another shell than the user's own.
        shell: Option<String>,
    },
    /// Something on a server of the user's.
    Server { id: String, name: String, job: Job },
}

/// What a terminal on a server is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// The user's shell there.
    Shell,
    /// An agent's sign-in.
    SignIn(Agent),
    /// An agent's install.
    Install(Agent),
}

/// The agent, and its name for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub name: String,
}

impl Job {
    /// What the terminal is called.
    pub fn title(&self, server: &str) -> String {
        match self {
            Self::Shell => format!("Terminal on {server}"),
            Self::SignIn(agent) => format!("Sign in to {} on {server}", agent.name),
            Self::Install(agent) => format!("Install {} on {server}", agent.name),
        }
    }

    /// Its name and its agent for the backend.
    fn asked(self) -> (&'static str, Option<String>) {
        match self {
            Self::Shell => ("shell", None),
            Self::SignIn(agent) => ("sign_in", Some(agent.id)),
            Self::Install(agent) => ("install", Some(agent.id)),
        }
    }
}

/// What a terminal is at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Standing {
    #[default]
    Starting,
    Running,
    /// The program ended, with this code if it said one. Or it couldn't start.
    Ended(Option<i64>),
}

/// A terminal. Its program ends with the last of its clones.
#[derive(Clone)]
pub struct Terminal {
    own: Arc<Own>,
}

struct Own {
    state: Mutex<State>,
    /// Counts what changed on the screen.
    changed: watch::Sender<u64>,
    /// What the program is to read, after what it is known by.
    written: mpsc::Sender<(String, String)>,
    runtime: Handle,
    /// What is said once the program ended.
    after: &'static str,
    /// Hears of the dev servers that are started here, in a folder.
    servers: OnceLock<(KnownServers, String)>,
}

struct State {
    screen: Screen,
    standing: Standing,
    /// What the program is known by.
    pty: Option<String>,
    /// The size that the program knows.
    told: Size,
    tells: Option<AbortHandle>,
}

impl Drop for Own {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        if let Some(tells) = state.tells.take() {
            tells.abort();
        }
        if let Some(pty) = state.pty.take() {
            let _ = pty::kill(&pty);
        }
    }
}

/// Hears what the program writes, and that it ended.
struct Hears(Weak<Own>);

impl EventSink for Hears {
    fn emit(&self, event: &str, payload: Value) {
        let Some(own) = self.0.upgrade() else { return };
        if event.starts_with("pty:data:") {
            let text = payload["data"].as_str().unwrap_or_default();
            let answer = own.state().screen.write(text.as_bytes());
            if let Some((servers, folder)) = own.servers.get() {
                servers.hear(folder, text);
            }
            if let Some(pty) = payload["id"].as_str() {
                own.write(pty, answer);
            }
        } else if event.starts_with("pty:exit:") {
            let code = payload["exitCode"].as_i64();
            let with = code.filter(|code| *code != 0);
            let with = with.map_or_else(String::new, |code| format!(" with code {code}"));
            let after = own.after;
            own.end(code, &format!("\x1b[2mProcess exited{with}.{after}"));
        }
        own.tell();
    }
}

impl Own {
    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two calls, whoever panicked with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, pty: &str, bytes: Vec<u8>) {
        if let Some(text) = String::from_utf8(bytes)
            .ok()
            .filter(|text| !text.is_empty())
        {
            let _ = self.written.send((pty.to_owned(), text));
        }
    }

    fn tell(&self) {
        self.changed.send_modify(|changed| *changed += 1);
    }

    /// The program is gone, which the screen `says` on a line of its own.
    fn end(&self, code: Option<i64>, says: &str) {
        let mut state = self.state();
        state.standing = Standing::Ended(code);
        state.pty = None;
        state
            .screen
            .write(format!("\r\n{says}\x1b[0m\r\n").as_bytes());
    }
}

impl Terminal {
    /// Opens a terminal of this size. `colors` are what a program is told that
    /// asks for them. One that `restarts` has a menu to do so.
    pub fn open(
        purpose: Purpose,
        size: Size,
        colors: Colors,
        restarts: bool,
        runtime: Handle,
    ) -> Self {
        let screen = Screen::new(size, colors);
        let told = screen.size();
        let own = Arc::new(Own {
            state: Mutex::new(State {
                screen,
                standing: Standing::Starting,
                pty: None,
                told,
                tells: None,
            }),
            changed: watch::Sender::new(0),
            written: writer(),
            runtime: runtime.clone(),
            after: if restarts { RESTARTS } else { "" },
            servers: OnceLock::new(),
        });
        let hears = Arc::new(Hears(Arc::downgrade(&own)));
        let opened = Arc::downgrade(&own);
        runtime.spawn(async move {
            let started = start(hears, purpose, told).await;
            let Some(own) = opened.upgrade() else {
                // Nobody waited for it.
                if let Ok(pty) = started {
                    let _ = pty::kill(&pty);
                }
                return;
            };
            match started {
                Ok(pty) => {
                    let mut state = own.state();
                    // It can have ended by now.
                    if state.standing == Standing::Starting {
                        state.standing = Standing::Running;
                        state.pty = Some(pty.clone());
                    }
                    let now = state.screen.size();
                    drop(state);
                    // It started with some room at least.
                    let is_small = now.columns < LEAST.columns || now.rows < LEAST.rows;
                    if now != told || is_small {
                        own.tell_size(&pty, now);
                    }
                }
                Err(why) => {
                    let mut state = own.state();
                    state.standing = Standing::Ended(None);
                    state
                        .screen
                        .write(format!("\x1b[31m{why}\x1b[0m\r\n").as_bytes());
                }
            }
            own.tell();
        });
        Self { own }
    }

    /// Lets `servers` hear of the dev servers that the user starts here. The
    /// terminal works in `folder`.
    pub fn tells(&self, servers: &KnownServers, folder: &str) {
        let heard = (servers.clone(), folder.to_owned());
        // It was told before.
        let _ = self.own.servers.set(heard);
    }

    /// Counts what changed on the screen.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.own.changed.subscribe()
    }

    pub fn standing(&self) -> Standing {
        self.own.state().standing
    }

    /// Looks at the screen.
    pub fn look<Seen>(&self, look: impl FnOnce(&Screen) -> Seen) -> Seen {
        look(&self.own.state().screen)
    }

    /// Changes what shows of the screen, or what is selected on it.
    pub fn change<Done>(&self, change: impl FnOnce(&mut Screen) -> Done) -> Done {
        let done = change(&mut self.own.state().screen);
        self.own.tell();
        done
    }

    /// Hands to the program what `made` makes of the screen, if it makes
    /// anything. Whether it did.
    pub fn send(&self, made: impl FnOnce(&Screen) -> Option<Vec<u8>>) -> bool {
        let (pty, bytes) = {
            let state = self.own.state();
            (state.pty.clone(), made(&state.screen))
        };
        let Some(bytes) = bytes else { return false };
        if let Some(pty) = pty {
            self.own.write(&pty, bytes);
        }
        true
    }

    /// Hands to the program what the user typed, which is seen at the screen's
    /// end.
    pub fn type_in(&self, made: impl FnOnce(&Screen) -> Option<Vec<u8>>) -> bool {
        let is_typed = self.send(made);
        if is_typed {
            self.change(|screen| {
                screen.select_none();
                screen.scroll_to_end();
            });
        }
        is_typed
    }

    /// The wheel turned by `lines` at `place`, up where that is positive. A
    /// program that has the mouse, or the whole screen, hears of it, unless
    /// `is_users`. Whether the screen scrolled instead.
    pub fn wheel(&self, lines: i32, place: Place, held: Held, is_users: bool) -> bool {
        if lines == 0 {
            return false;
        }
        if !is_users && self.look(Screen::takes_mouse) {
            let turned = Press::Wheel { up: lines > 0 };
            self.send(|screen| {
                let once = screen.mouse(turned, place, held)?;
                Some(once.repeat(lines.unsigned_abs() as usize))
            });
            return false;
        }
        if self.send(|screen| screen.wheel_keys(lines)) {
            return false;
        }
        self.change(|screen| screen.scroll(lines));
        true
    }

    /// Ends the program.
    pub fn end(&self) {
        let pty = self.own.state().pty.take();
        if let Some(pty) = pty {
            let _ = pty::kill(&pty);
        }
    }

    /// Gives it another size. The program hears of it once it stays.
    pub fn resize(&self, size: Size) {
        let mut state = self.own.state();
        if !state.screen.resize(size) {
            return;
        }
        if let Some(tells) = state.tells.take() {
            tells.abort();
        }
        let own = Arc::downgrade(&self.own);
        let tells = self.own.runtime.spawn(async move {
            sleep(SETTLES).await;
            let Some(own) = own.upgrade() else { return };
            let (pty, now, told) = {
                let state = own.state();
                (state.pty.clone(), state.screen.size(), state.told)
            };
            if let Some(pty) = pty.filter(|_| now != told) {
                own.tell_size(&pty, now);
            }
        });
        state.tells = Some(tells.abort_handle());
        drop(state);
        self.own.tell();
    }
}

impl Own {
    fn tell_size(&self, pty: &str, size: Size) {
        self.state().told = size;
        let _ = pty::resize(pty, size.columns as u16, size.rows as u16);
    }
}

/// Hands to programs what they are to read, one after the other, on a thread of
/// its own: that waits for as long as a program doesn't read. It ends with the
/// sender.
fn writer() -> mpsc::Sender<(String, String)> {
    let (written, comes) = mpsc::channel::<(String, String)>();
    thread::spawn(move || {
        for (pty, text) in comes {
            // One that is gone reads nothing more.
            let _ = pty::write(&pty, &text);
        }
    });
    written
}

/// Starts the program, whose output goes to `hears`. Returns what it is known
/// by, or what the user is told.
async fn start(hears: Arc<Hears>, purpose: Purpose, size: Size) -> Result<String, String> {
    let (columns, rows) = (Some(size.columns as u16), Some(size.rows as u16));
    match purpose {
        Purpose::Shell { folder, shell } => pty::spawn(hears, shell, folder, None, columns, rows)
            .map_err(|why| format!("The terminal couldn't start: {why}")),
        Purpose::Server { id, name, job } => {
            let (purpose, agent) = job.asked();
            let opened =
                servers::open_terminal(hears, id, purpose.to_owned(), agent, columns, rows);
            let opened = opened.await;
            opened.map_err(|why| format!("Fleetify couldn't open a terminal on {name}: {why}"))
        }
    }
}
