//! The sign-ins of the plugins' MCP servers (`detail/PluginConnections.tsx`).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use fleetify_client::protocol::{McpProbe, McpServer, McpStatus};
use fleetify_viewmodel::plugins::{is_offered, is_remote, uses_github, Connection};
use fleetify_viewmodel::settings::providers::{Standing, Tone as Mood};
use gpui::{
    div, prelude::*, px, AnyElement, App, AsyncApp, ClickEvent, Context, Div, Entity, FontWeight,
    Hsla, SharedString, Stateful, Task, WeakEntity, Window,
};

use super::kit::{button, ground, surface, words, Skin};
use crate::github;
use crate::mcp::McpStore;
use crate::settings::parts::{line, small_text, RED};
use crate::settings::providers::kit::pill;
use crate::state::{open_page, AppState};
use crate::theme::{palette, Palette};
use crate::ui::tooltip::titled;

/// How often a server is looked at while the user signs in to it, and for how
/// long.
const LOOKS: Duration = Duration::from_secs(2);
const LONGEST: Duration = Duration::from_secs(5 * 60);

/// Which of its servers a part of the page wants to have looked at.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    All,
    /// Those that nobody has looked at since the backend started.
    Unknown,
}

/// The sign-ins, for as long as the page shows.
pub struct Connections {
    mcp: Entity<McpStore>,
    /// How each server stood when it was last known: that shows until it is
    /// known again.
    settled: HashMap<String, McpProbe>,
    /// The servers to look at once they are listed.
    wanted: HashMap<String, Wanted>,
    /// The servers that the user signs in to in the browser.
    signing: HashMap<String, Task<()>>,
    busy: HashSet<String>,
    errors: HashMap<String, SharedString>,
}

/// A server that a plugin's page shows.
struct Row {
    name: String,
    is_github: bool,
    connection: Connection,
    /// What was wrong with it.
    why: Option<SharedString>,
}

impl Connections {
    pub fn new(mcp: Entity<McpStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&mcp, |this, _, cx| this.follow(cx)).detach();
        let mut this = Self {
            mcp,
            settled: HashMap::new(),
            wanted: HashMap::new(),
            signing: HashMap::new(),
            busy: HashSet::new(),
            errors: HashMap::new(),
        };
        this.retry(cx);
        this
    }

    /// Lists the servers again.
    fn retry(&mut self, cx: &mut Context<Self>) {
        self.mcp.update(cx, McpStore::read);
    }

    /// Has these servers looked at.
    pub fn look(&mut self, servers: &[String], wanted: Wanted, cx: &mut Context<Self>) {
        for name in servers {
            let known = self.wanted.entry(name.clone()).or_insert(wanted);
            if wanted == Wanted::All {
                *known = wanted;
            }
        }
        self.follow(cx);
    }

    /// Takes note of how the servers stand now, and has those looked at that
    /// are listed by now.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let store = self.mcp.read(cx);
        let mut looked_at = Vec::new();
        for server in store.known().all() {
            let is_settled = Connection::of(&server.status) != Connection::Checking;
            if is_settled {
                self.settled
                    .insert(server.name.clone(), server.status.clone());
            }
            // One that is being looked at already needs no more.
            if server.status.status == McpStatus::Checking {
                continue;
            }
            let wanted = self.wanted.remove(&server.name);
            let is_wanted = wanted.is_some_and(|wanted| wanted == Wanted::All || !is_settled);
            if is_wanted && is_remote(server) {
                looked_at.push(server.name.clone());
            }
        }
        self.mcp.update(cx, |store, cx| {
            for name in looked_at {
                // It goes on by itself.
                drop(store.probe(&name, cx));
            }
        });
        cx.notify();
    }

    fn standing<'a>(&'a self, server: &'a McpServer) -> &'a McpProbe {
        if Connection::of(&server.status) == Connection::Checking {
            self.settled.get(&server.name).unwrap_or(&server.status)
        } else {
            &server.status
        }
    }

    /// Those of the `servers` that are somewhere else.
    fn rows(&self, servers: &[String], cx: &App) -> Vec<Row> {
        let known = self.mcp.read(cx).known();
        let servers = known
            .all()
            .iter()
            .filter(|server| servers.contains(&server.name) && is_remote(server));
        let row = |server: &McpServer| {
            let probe = self.standing(server);
            let connection = Connection::of(probe);
            (
                is_offered(server, connection),
                Row {
                    name: server.name.clone(),
                    is_github: uses_github(server),
                    connection,
                    why: probe.error.clone().map(Into::into),
                },
            )
        };
        let rows = servers.map(row).filter(|(is_offered, _)| *is_offered);
        rows.map(|(_, row)| row).collect()
    }

    /// Why nothing is known of any server.
    fn list_error(&self, cx: &App) -> Option<SharedString> {
        let store = self.mcp.read(cx);
        store
            .error()
            .filter(|_| !store.known().is_listed() && !store.is_reading())
    }

    /// Has the user sign in to a server in the browser, and waits for it.
    fn sign_in(&mut self, name: &str, cx: &mut Context<Self>) {
        const NO_PAGE: &str = "The server names no page that can be opened.";
        if self.signing.contains_key(name) || !self.busy.insert(name.to_owned()) {
            return;
        }
        self.errors.remove(name);
        let page = self.mcp.read(cx).sign_in(name);
        let of = name.to_owned();
        let signing = cx.spawn(async move |this, cx| {
            let page = page.await;
            let opened = this.update(cx, |this, cx| {
                this.busy.remove(&of);
                let opened = page.and_then(|page| {
                    let is_open = open_page(&page, cx);
                    is_open.then_some(()).ok_or_else(|| NO_PAGE.to_owned())
                });
                let is_open = opened.is_ok();
                if let Err(why) = opened {
                    this.errors.insert(of.clone(), why.into());
                } else {
                    // What was found out about its sign-in is saved with it.
                    this.mcp.update(cx, McpStore::read_quietly);
                }
                cx.notify();
                is_open
            });
            if opened.unwrap_or(false) {
                Self::wait_for(&this, &of, cx).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.signing.remove(&of);
                cx.notify();
            });
        });
        self.signing.insert(name.to_owned(), signing);
        cx.notify();
    }

    /// Looks at a server until the user is signed in to it.
    async fn wait_for(this: &WeakEntity<Self>, name: &str, cx: &mut AsyncApp) {
        let started = Instant::now();
        while started.elapsed() < LONGEST {
            cx.background_executor().timer(LOOKS).await;
            let looked = this.update(cx, |this, cx| {
                this.mcp.update(cx, |store, cx| store.probe(name, cx))
            });
            let Ok(looked) = looked else { return };
            looked.await;
            let is_over = this.update(cx, |this, cx| {
                let store = this.mcp.read(cx);
                let server = store.known().get(name);
                let is_over = server
                    .is_none_or(|server| Connection::of(&server.status) == Connection::Connected);
                if is_over {
                    // Its settings may have changed with the sign-in.
                    this.mcp.update(cx, McpStore::read_quietly);
                }
                is_over
            });
            if is_over.unwrap_or(true) {
                return;
            }
        }
    }

    fn cancel(&mut self, name: &str, cx: &mut Context<Self>) {
        self.signing.remove(name);
        cx.notify();
    }

    fn sign_out(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.busy.insert(name.to_owned()) {
            return;
        }
        self.errors.remove(name);
        let answer = self.mcp.read(cx).sign_out(name);
        let name = name.to_owned();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let looked = this.update(cx, |this, cx| {
                if let Err(why) = answer {
                    this.errors.insert(name.clone(), why.into());
                    return None;
                }
                Some(this.mcp.update(cx, |store, cx| store.probe(&name, cx)))
            });
            if let Ok(Some(looked)) = looked {
                looked.await;
            }
            let _ = this.update(cx, |this, cx| {
                this.busy.remove(&name);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// What connects a plugin's servers, for its page: a line for each.
pub fn controls(
    connections: &Entity<Connections>,
    servers: &[String],
    state: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    const WIDEST_ERROR: f32 = 260.0;
    let palette = palette(window, cx);
    let this = connections.read(cx);
    if let Some(why) = this.list_error(cx) {
        let says = pill(
            &Standing::new(Mood::Bad, "Couldn't check its connections"),
            palette,
        );
        let connections = connections.clone();
        let retry = quiet_button("Retry", true, palette, window, cx)
            .on_click(move |_, _, cx| connections.update(cx, Connections::retry));
        return vec![titled(line_of().id("connections"), why)
            .child(says)
            .child(retry)
            .into_any_element()];
    }
    let rows = this.rows(servers, cx);
    let errors = rows.iter().filter_map(|row| this.errors.get(&row.name));
    let errors: Vec<SharedString> = errors.cloned().collect();
    let has_many = rows.len() > 1;
    let mut shown: Vec<AnyElement> = Vec::new();
    for row in rows {
        let id = SharedString::from(row.name.clone());
        let part = window.with_id(id.clone(), |window| {
            control(connections, &row, has_many, state, palette, window, cx)
        });
        shown.push(div().id(id).child(part).into_any_element());
    }
    shown.extend(errors.into_iter().map(|why| {
        small_text(why, gpui::rgb(RED).into())
            .max_w(px(WIDEST_ERROR))
            .text_size(px(11.5))
            .text_right()
            .into_any_element()
    }));
    shown
}

fn line_of() -> Div {
    div().flex().items_center().gap(px(8.0))
}

/// How a server stands, and what the user can do about it.
fn control(
    connections: &Entity<Connections>,
    row: &Row,
    has_many: bool,
    state: &Entity<AppState>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let name = &row.name;
    let this = connections.read(cx);
    let (is_signing, is_busy) = (this.signing.contains_key(name), this.busy.contains(name));
    let says = |tone: Mood, one: &str, of_many: String| {
        let text = if has_many { of_many } else { one.to_owned() };
        pill(&Standing::new(tone, text), palette)
    };
    let then = |act: fn(&mut Connections, &str, &mut Context<Connections>)| {
        let (connections, name) = (connections.clone(), name.clone());
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            connections.update(cx, |this, cx| act(this, &name, cx));
        }
    };
    let connect = if has_many {
        format!("Connect {name}")
    } else {
        "Connect".to_owned()
    };
    let standing = match row.connection {
        Connection::Connected => Some(says(Mood::Good, "Connected", format!("{name} connected"))),
        Connection::Unreachable => Some(says(
            Mood::Bad,
            "Unreachable",
            format!("{name}: unreachable"),
        )),
        Connection::Checking | Connection::SignedOut => None,
    };
    if row.is_github {
        let does = if row.connection == Connection::SignedOut {
            primary(&connect, true, palette, window, cx)
        } else {
            quiet_button("Manage", true, palette, window, cx)
        };
        return line_of()
            .children(standing)
            .child(does.on_click(connect_github(state, name)))
            .into_any_element();
    }
    if is_signing && !is_busy {
        let cancel = quiet_button("Cancel", true, palette, window, cx);
        return line_of()
            .child(waits("Waiting for the sign-in", palette))
            .child(cancel.on_click(then(Connections::cancel)))
            .into_any_element();
    }
    if row.connection == Connection::SignedOut {
        return primary(&connect, !is_busy, palette, window, cx)
            .when(!is_busy, |button| {
                button.on_click(then(Connections::sign_in))
            })
            .into_any_element();
    }
    let Some(standing) = standing else {
        let checks = Standing::new(Mood::Pending, "Checking…");
        return pill(&checks, palette).into_any_element();
    };
    let leave = quiet_button("Disconnect", !is_busy, palette, window, cx)
        .when(!is_busy, |button| {
            button.on_click(then(Connections::sign_out))
        });
    let line = line_of().id("server").child(standing).child(leave);
    let why = row.why.clone();
    let why = why.filter(|_| row.connection == Connection::Unreachable);
    match why {
        Some(why) => titled(line, why),
        None => line,
    }
    .into_any_element()
}

/// Has the user sign in to GitHub, and looks at the `server` that uses it once
/// they are done.
fn connect_github(
    state: &Entity<AppState>,
    server: &str,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    let (state, server) = (state.clone(), server.to_owned());
    move |_, window, cx| {
        cx.stop_propagation();
        let (at, server) = (state.clone(), server.clone());
        let closed = move |cx: &mut App| look_at_github(&at, server.clone(), cx);
        github::open(&state, closed, window, cx);
    }
}

fn look_at_github(state: &Entity<AppState>, server: String, cx: &mut App) {
    let state = state.read(cx);
    let (github, mcp) = (state.github.clone(), state.mcp.clone());
    // It answers for the sign-in that the backend knows of.
    let told = state.runtime.spawn(async move { github.tell().await });
    cx.spawn(async move |cx| {
        let _ = told.await;
        mcp.update(cx, |mcp, cx| mcp.probe(&server, cx)).await;
    })
    .detach();
}

/// Says that the user is at it, in the browser.
fn waits(text: &str, palette: Palette) -> Div {
    let waits = Standing {
        is_busy: true,
        ..Standing::new(Mood::Pending, text)
    };
    pill(&waits, palette)
}

/// What connects a plugin's servers, in its row: only where one needs it.
pub fn row_button(
    connections: &Entity<Connections>,
    servers: &[String],
    state: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let palette = palette(window, cx);
    let this = connections.read(cx);
    let is_at_it = |name: &String| this.signing.contains_key(name) && !this.busy.contains(name);
    if servers.iter().any(is_at_it) {
        return Some(waits("Waiting…", palette).into_any_element());
    }
    let skin = Skin::still(palette.high(), None, Some(line(palette)), 5.0);
    let mut show = |text: &'static str, title: SharedString, cx: &mut App| {
        let button = button(text, skin, true, window, cx).px(px(9.0)).py(px(3.0));
        words(titled(button, title), text, 11.0, FontWeight::SEMIBOLD)
    };
    if let Some(why) = this.list_error(cx).filter(|_| !servers.is_empty()) {
        let connections = connections.clone();
        let title = format!("Couldn't check its connections: {why}");
        let retry = show("Retry", title.into(), cx).on_click(move |_, _, cx| {
            cx.stop_propagation();
            connections.update(cx, Connections::retry);
        });
        return Some(retry.into_any_element());
    }
    let rows = this.rows(servers, cx);
    let mut rows = rows.into_iter();
    let first = rows.find(|row| row.connection == Connection::SignedOut)?;
    let name = first.name;
    let error = this.errors.get(&name).cloned();
    let title = error.unwrap_or_else(|| format!("Connect {name}").into());
    let connect = show("Connect", title, cx);
    if first.is_github {
        let connect = connect.on_click(connect_github(state, &name));
        return Some(connect.into_any_element());
    }
    let connections = connections.clone();
    let connect = connect.on_click(move |_, _, cx| {
        cx.stop_propagation();
        connections.update(cx, |this, cx| this.sign_in(&name, cx));
    });
    Some(connect.into_any_element())
}

/// The button that a plugin's page has the user press first.
pub fn primary(
    text: &str,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let text = SharedString::from(text.to_owned());
    let seen = if is_enabled { 1.0 } else { 0.5 };
    let blend = |color: Hsla| surface(palette).blend(color.opacity(seen));
    let skin = Skin::still(
        blend(palette.high()),
        Some(blend(ground(palette))),
        None,
        7.0,
    );
    let button = button(text.clone(), skin, is_enabled, window, cx)
        .py(px(6.0))
        .px(px(16.0));
    words(button, text, 12.5, FontWeight::SEMIBOLD)
}

/// The other ones there.
pub fn quiet_button(
    text: &'static str,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let button = quiet_frame(text, is_enabled, palette, window, cx);
    words(button, text, 12.0, FontWeight::MEDIUM)
}

/// The same without its words.
pub fn quiet_frame(
    name: &'static str,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let skin = Skin::still(palette.low(), None, Some(line(palette)), 7.0);
    button(name, skin, is_enabled, window, cx)
        .gap(px(5.0))
        .py(px(6.0))
        .px(px(12.0))
}
