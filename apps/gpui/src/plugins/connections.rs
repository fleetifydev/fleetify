//! The sign-ins of the plugins' MCP servers (`detail/PluginConnections.tsx`).

use fleetify_host::mcp_servers;
use fleetify_host::plugin_sign_ins::{list_error, PluginSignIns};
use fleetify_viewmodel::plugins::{Connection, RowSignIn, SignInRow, SignIns, Wanted};
use fleetify_viewmodel::settings::providers::{Standing, Tone as Mood};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, Context, Div, Entity, FontWeight, Hsla,
    SharedString, Stateful, Task, Window,
};
use tokio::runtime::Handle;
use tokio::sync::watch;

use super::kit::{button, ground, surface, words, Skin};
use crate::github;
use crate::settings::parts::{line, small_text, RED};
use crate::settings::providers::kit::pill;
use crate::state::{open_page, AppState};
use crate::theme::{palette, Palette};
use crate::ui::tooltip::titled;

/// The sign-ins, for as long as the page shows.
pub struct Connections {
    sign_ins: PluginSignIns,
    changes: watch::Receiver<SignIns>,
    servers: watch::Receiver<mcp_servers::Known>,
    /// How they were when they last changed.
    now: SignIns,
    known: mcp_servers::Known,
    _follows: Task<()>,
}

impl Connections {
    pub fn new(mcp: mcp_servers::McpStore, runtime: Handle, cx: &mut Context<Self>) -> Self {
        let servers = mcp.watch();
        let sign_ins = PluginSignIns::new(mcp, runtime);
        let changes = sign_ins.watch();
        let (mut changed, mut listed) = (changes.clone(), servers.clone());
        let follows = cx.spawn(async move |this, cx| loop {
            let is_there = tokio::select! {
                changed = changed.changed() => changed.is_ok(),
                listed = listed.changed() => listed.is_ok(),
            };
            if !is_there || this.update(cx, Self::catch_up).is_err() {
                return;
            }
        });
        let known = servers.borrow().clone();
        Self {
            sign_ins,
            changes,
            servers,
            now: SignIns::default(),
            known,
            _follows: follows,
        }
    }

    /// Shows how they are now. What is changed here shows at once.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        self.now.clone_from(&self.changes.borrow());
        self.known.clone_from(&self.servers.borrow());
        cx.notify();
    }

    /// Lists the servers again.
    fn retry(&mut self, cx: &mut Context<Self>) {
        self.sign_ins.retry();
        self.catch_up(cx);
    }

    /// Has these servers looked at.
    pub fn look(&mut self, servers: &[String], wanted: Wanted, cx: &mut Context<Self>) {
        self.sign_ins.look(servers, wanted);
        self.catch_up(cx);
    }

    fn rows(&self, servers: &[String]) -> Vec<SignInRow> {
        self.now.rows(&self.known.servers, servers)
    }

    /// Has the user sign in to a server in the browser, and waits for it.
    fn sign_in(&mut self, name: &str, cx: &mut Context<Self>) {
        let page = self.sign_ins.sign_in(name);
        self.catch_up(cx);
        let name = name.to_owned();
        cx.spawn(async move |this, cx| {
            let Ok(Some(page)) = page.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.sign_ins.opened(&name, open_page(&page, cx));
                this.catch_up(cx);
            });
        })
        .detach();
    }

    fn cancel(&mut self, name: &str, cx: &mut Context<Self>) {
        self.sign_ins.cancel(name);
        self.catch_up(cx);
    }

    fn sign_out(&mut self, name: &str, cx: &mut Context<Self>) {
        self.sign_ins.sign_out(name);
        self.catch_up(cx);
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
    if let Some(why) = list_error(&this.known).map(str::to_owned) {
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
    let rows = this.rows(servers);
    let errors = rows.iter().filter_map(|row| this.now.errors.get(&row.name));
    let errors: Vec<String> = errors.cloned().collect();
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
    row: &SignInRow,
    has_many: bool,
    state: &Entity<AppState>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let name = &row.name;
    let is_busy = row.is_busy;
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
    if row.is_waiting {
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
    let error = list_error(&this.known);
    let of_row = this.now.of_row(&this.known.servers, servers, error)?;
    let skin = Skin::still(palette.high(), None, Some(line(palette)), 5.0);
    let mut show = |text: &'static str, title: SharedString, cx: &mut App| {
        let button = button(text, skin, true, window, cx).px(px(9.0)).py(px(3.0));
        words(titled(button, title), text, 11.0, FontWeight::SEMIBOLD)
    };
    match of_row {
        RowSignIn::Waiting => Some(waits("Waiting…", palette).into_any_element()),
        RowSignIn::Unknown(why) => {
            let connections = connections.clone();
            let title = format!("Couldn't check its connections: {why}");
            let retry = show("Retry", title.into(), cx).on_click(move |_, _, cx| {
                cx.stop_propagation();
                connections.update(cx, Connections::retry);
            });
            Some(retry.into_any_element())
        }
        RowSignIn::Connect {
            server,
            is_github,
            error,
        } => {
            let title = error.unwrap_or_else(|| format!("Connect {server}"));
            let connect = show("Connect", title.into(), cx);
            if is_github {
                let connect = connect.on_click(connect_github(state, &server));
                return Some(connect.into_any_element());
            }
            let connections = connections.clone();
            let connect = connect.on_click(move |_, _, cx| {
                cx.stop_propagation();
                connections.update(cx, |this, cx| this.sign_in(&server, cx));
            });
            Some(connect.into_any_element())
        }
    }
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
