//! The part of the source's menu for servers (`chat/remote-ssh-panel.tsx`,
//! `chat/remote-folder-listing.tsx`): a folder on one is picked, for the agent
//! to run there or to use the server's tools.

use fleetify_client::protocol::{
    EntryKind, Server, ServerFolder, ServerMode, ServerPlace, ServerState, ToAttach,
};
use fleetify_host::server_folders::ServerFolders;
use fleetify_viewmodel::draft::{Draft, Source};
use fleetify_viewmodel::remote::folders::{above, inside, trail, Browsing, Crumb, Doing};
use fleetify_viewmodel::remote::{destination, retry_note, run, standing};
use fleetify_viewmodel::settings::providers::{Standing, Tone};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Div, ElementId, FontWeight, Hsla, MouseButton,
    SharedString, Stateful, Task, Window,
};

use super::parts::{quiet, words, TEXT};
use super::source::WIDTH;
use super::{Picked, Setup};
use crate::assets::{mono, Icon};
use crate::settings::parts::{line, strong_line};
use crate::settings::providers::kit::pill;
use crate::settings::remote::kit::{error_color, inline_choice};
use crate::settings::remote::wrapping_pill;
use crate::settings::Tab;
use crate::theme::{hsla, Palette};
use crate::ui::button::{is_ringed, own_focus, pressable};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// What a folder can be picked for.
const MODES: [(ServerMode, &str); 2] = [
    (ServerMode::Run, "Run on server"),
    (ServerMode::Attach, "Attach to this session"),
];
const MANAGE: &str = "Manage servers…";
const SMALL: f32 = 11.0;

pub(super) struct RemotePart {
    folders: ServerFolders,
    /// What of a server shows. Without it, the servers do.
    now: Option<Browsing>,
    /// What the user picks a folder for, and on which server they said so: each
    /// has its own usual one.
    mode: Option<(String, ServerMode)>,
    _follows: Task<()>,
}

impl RemotePart {
    pub fn new(folders: ServerFolders, cx: &mut Context<Setup>) -> Self {
        let mut changes = folders.watch();
        let follows = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let now = changes.borrow_and_update().clone();
                let shown = this.update(cx, |this: &mut Setup, cx| {
                    this.remote.now = now;
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        });
        Self {
            folders,
            now: None,
            mode: None,
            _follows: follows,
        }
    }
}

impl Setup {
    /// Begins with the list of servers, if the menu shows them.
    pub(super) fn read_servers(&mut self, cx: &mut Context<Self>) {
        self.remote.folders.leave();
        self.remote.now = None;
        self.remote.mode = None;
        if self.tab == Source::Remote {
            self.state.read(cx).remote.read(cx).read();
        }
    }

    fn look_into(&mut self, server: &str, at: ServerPlace) {
        self.remote.folders.open(server, at);
    }

    fn manage_servers(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        self.state
            .update(cx, |state, cx| state.open_settings(Tab::Remote, cx));
    }

    /// Takes the folder `path` of `server` for the session.
    fn pick_on_server(
        &mut self,
        server: &Server,
        path: &str,
        mode: ServerMode,
        cx: &mut Context<Self>,
    ) {
        self.close(cx);
        match mode {
            ServerMode::Run => {
                self.drop_check(cx);
                self.set(|draft| draft.run_on(server, path), cx);
                self.settle();
            }
            ServerMode::Attach if let Some(moving) = &mut self.moving => {
                moving.picked = Some(Picked::Tools(ToAttach {
                    connection_id: server.id.clone(),
                    workdir: Some(path.to_owned()),
                }));
            }
            ServerMode::Attach => self.set(|draft| draft.attach(&server.id, Some(path)), cx),
        }
    }

    pub(super) fn remote_tab(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let remote = self.state.read(cx).remote.clone();
        let known = remote.read(cx).known();
        let browsed = self.remote.now.as_ref();
        let server = browsed.and_then(|now| known.get(&now.server)).cloned();
        if let (Some(now), Some(server)) = (browsed.cloned(), server) {
            return self.on_server(&now, &server, palette, window, cx);
        }
        let all = known.all().to_vec();
        if !all.is_empty() {
            return self.servers(&all, palette, window, cx);
        }
        if known.is_listed() {
            return self.no_servers(palette, window, cx);
        }
        let Some(why) = remote.read(cx).error() else {
            return note(palette.dim()).child(said("Loading servers…"));
        };
        let retry = note_button("Retry", palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.read_servers(cx)));
        note(error_color(palette))
            .child(said(format!("Couldn't load your servers: {why}")))
            .child(retry)
    }

    fn no_servers(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ABOUT: &str = "Add a server over SSH in Settings to browse its folders here.";
        let button = quiet("manage", MANAGE, true, window, cx)
            .mt(px(2.0))
            .py(px(5.0))
            .px(px(11.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(strong_line(palette))
            .bg(palette.srf())
            .child(words(MANAGE, SMALL, FontWeight::SEMIBOLD, palette.high()))
            .on_click(cx.listener(|this, _, _, cx| this.manage_servers(cx)));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .py(px(20.0))
            .px(px(14.0))
            .child(words(
                "No saved servers yet.",
                12.0,
                FontWeight::SEMIBOLD,
                palette.high(),
            ))
            .child(
                div()
                    .text_size(px(SMALL))
                    .text_color(palette.dim())
                    .text_center()
                    .child(paragraph(ABOUT).within(px(240.0))),
            )
            .child(button)
    }

    fn servers(
        &self,
        all: &[Server],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows: Vec<_> = all
            .iter()
            .map(|server| self.server_row(server, palette, window, cx))
            .collect();
        let manage = pressed("manage", MANAGE, 5.0, palette, window, cx)
            .w_full()
            .gap(px(9.0))
            .py(px(6.0))
            .px(px(9.0))
            .child(mark(Icon::Settings, 11.0, palette.dim()))
            .child(words(MANAGE, 12.0, FontWeight::NORMAL, palette.high()))
            .on_click(cx.listener(|this, _, _, cx| this.manage_servers(cx)));
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .p(px(4.0))
                    .children(rows),
            )
            .child(
                div()
                    .p(px(4.0))
                    .border_t_1()
                    .border_color(line(palette))
                    .child(manage),
            )
    }

    fn server_row(
        &self,
        server: &Server,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let name = server.setup.name.clone();
        let title = div()
            .flex()
            .items_baseline()
            .gap(px(7.0))
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(name.clone())),
            )
            .child(
                words(
                    destination(&server.setup),
                    10.5,
                    FontWeight::NORMAL,
                    palette.dim(),
                )
                // GPUI puts it a pixel lower.
                .relative()
                .top(px(-1.0)),
            );
        let retry = retry_note(&server.state)
            .map(|note| words(note, 10.5, FontWeight::NORMAL, palette.dim()));
        let id = server.id.clone();
        pressed(id.clone(), name, 5.0, palette, window, cx)
            .w_full()
            .gap(px(9.0))
            .py(px(6.0))
            .px(px(9.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(title)
                    .child(pill_of(&standing(&server.state), palette))
                    .children(retry),
            )
            .child(mark(Icon::ChevronRight, 11.0, palette.ghost()))
            .on_click(cx.listener(move |this, _, _, _| this.look_into(&id, ServerPlace::Usual)))
    }

    /// The folders of `server`, with what one is picked for under them.
    fn on_server(
        &self,
        now: &Browsing,
        server: &Server,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let retry = retry_note(&server.state).filter(|_| now.doing == Doing::Nothing);
        let folder = now.folder.as_ref();
        let listing = folder.map(|folder| self.folder(folder, server, palette, window, cx));
        div()
            .flex()
            .flex_col()
            .child(self.server_head(server, palette, window, cx))
            .children(retry.map(|says| note(palette.dim()).child(said(says))))
            .children(self.under_way(now, server, palette, window, cx))
            .children(listing)
            .child(self.server_foot(now, server, palette, window, cx))
    }

    fn server_head(
        &self,
        server: &Server,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const BACK: &str = "Back to servers";
        let back = pressed("back", BACK, 4.0, palette, window, cx)
            .flex_none()
            .p(px(3.0))
            .child(mark(Icon::ArrowLeft, 12.0, palette.dim()))
            .on_click(cx.listener(|this, _, _, _| this.remote.folders.leave()));
        let mut standing = standing(&server.state);
        if standing.tone == Tone::Bad {
            // Its reason is said below.
            standing.text = "Couldn't connect".into();
        }
        let name = server.setup.name.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(7.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(line(palette))
            .child(titled(back, BACK))
            .child(words(name, 12.5, FontWeight::SEMIBOLD, palette.high()).flex_1())
            .child(pill(&standing, palette))
    }

    /// What is under way on the server, or failed.
    fn under_way(
        &self,
        now: &Browsing,
        server: &Server,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if let ServerState::NeedsYou { prompt_id } = &server.state {
            let prompt = prompt_id.clone();
            let sign_in = note_button("Sign in", palette, window, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    let remote = this.state.read(cx).remote.clone();
                    remote.update(cx, |remote, cx| remote.open_prompt(&prompt, cx));
                },
            ));
            let key = mark(Icon::KeyRound, 11.0, palette.dim());
            let waits = note(palette.dim())
                .child(key)
                .child(said("Waiting for you to sign in…"))
                .child(sign_in);
            return Some(waits);
        }
        let says = match &now.doing {
            Doing::Nothing => return None,
            Doing::Connecting => "Connecting…",
            Doing::Reading => "Loading…",
            Doing::Failed { at, why } => {
                let (id, at) = (server.id.clone(), at.clone());
                let retry = note_button("Retry", palette, window, cx)
                    .on_click(cx.listener(move |this, _, _, _| this.look_into(&id, at.clone())));
                // Without a folder to stay on, the way out is back.
                let back = now.folder.is_none().then(|| {
                    note_button("Back to servers", palette, window, cx)
                        .on_click(cx.listener(|this, _, _, _| this.remote.folders.leave()))
                });
                let failed = note(error_color(palette))
                    .child(said(why.clone()))
                    .child(retry)
                    .children(back);
                return Some(failed);
            }
        };
        let busy = note(palette.dim())
            .child(loader(11.0, palette.dim()))
            .child(said(says));
        Some(busy)
    }

    fn folder(
        &self,
        folder: &ServerFolder,
        server: &Server,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let home = server.probe.as_ref().map(|probe| &*probe.home);
        let trail = trail(folder, home.filter(|home| !home.is_empty()));
        let last = trail.len() - 1;
        let mut crumbs = Vec::new();
        for (nth, crumb) in trail.into_iter().enumerate() {
            if nth > 0 {
                crumbs.push(mark(Icon::ChevronRight, 9.0, palette.ghost()).into_any_element());
            }
            crumbs.push(self.crumb(nth, crumb, nth == last, &server.id, palette, window, cx));
        }
        let crumbs = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.0))
            .py(px(6.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(line(palette))
            .font_family(mono(cx))
            .text_size(px(SMALL))
            .children(crumbs);

        let up = above(folder).map(|at| {
            self.entry(
                "..",
                Some((at, palette.dim())),
                &server.id,
                palette,
                window,
                cx,
            )
        });
        let entries: Vec<_> = folder
            .entries
            .iter()
            .map(|entry| {
                let opens = entry.kind == EntryKind::Folder;
                let opens = opens.then(|| (inside(folder, &entry.name), palette.high()));
                self.entry(&entry.name, opens, &server.id, palette, window, cx)
            })
            .collect();
        let empty = entries.is_empty().then(|| {
            div().py(px(10.0)).px(px(12.0)).child(words(
                "This folder is empty.",
                SMALL,
                FontWeight::NORMAL,
                palette.dim(),
            ))
        });
        // Each folder starts at its top.
        let list = div()
            .id(SharedString::from(format!("folder {}", folder.path)))
            .max_h(px(220.0))
            .overflow_y_scroll()
            .p(px(4.0))
            .children(up)
            .children(entries)
            .children(empty);
        div().child(crumbs).child(list)
    }

    #[allow(clippy::too_many_arguments)]
    fn crumb(
        &self,
        nth: usize,
        crumb: Crumb,
        is_last: bool,
        server: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = ElementId::NamedInteger("crumb".into(), nth as u64);
        let color = if is_last {
            palette.high()
        } else {
            palette.dim()
        };
        let server = server.to_owned();
        let button = pressed(id, crumb.name.clone(), 3.0, palette, window, cx)
            .py(px(1.0))
            .px(px(4.0))
            .text_color(color)
            .child(label(crumb.name))
            .on_click(cx.listener(move |this, _, _, _| this.look_into(&server, crumb.at.clone())));
        match crumb.title {
            Some(title) => titled(button, title).into_any_element(),
            None => button.into_any_element(),
        }
    }

    /// Something in a folder. What can be opened says where, and the colour of
    /// its icon.
    fn entry(
        &self,
        name: &str,
        opens: Option<(ServerPlace, Hsla)>,
        server: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = |row: Stateful<Div>| row.w_full().gap(px(8.0)).py(px(5.0)).px(px(9.0));
        let name = name.to_owned();
        let Some((at, color)) = opens else {
            let id = ElementId::Name(format!("file {name}").into());
            return row(div().id(id))
                .flex()
                .items_center()
                .child(mark(Icon::FileText, 11.0, palette.dim()).opacity(0.5))
                .child(words(name, TEXT, FontWeight::NORMAL, palette.dim()).flex_1())
                .into_any_element();
        };
        let id = ElementId::Name(format!("folder {name}").into());
        let is_up = name == "..";
        let server = server.to_owned();
        let shown = row(pressed(id, name.clone(), 4.0, palette, window, cx))
            .child(mark(Icon::Folder, 11.0, color))
            .child(words(name, TEXT, FontWeight::NORMAL, palette.high()).flex_1())
            .on_click(cx.listener(move |this, _, _, _| this.look_into(&server, at.clone())));
        if is_up {
            titled(shown, "Up one folder").into_any_element()
        } else {
            shown.into_any_element()
        }
    }

    /// What the folder is picked for, and the button that picks it.
    fn server_foot(
        &self,
        now: &Browsing,
        server: &Server,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let said = self.remote.mode.as_ref().filter(|(id, _)| *id == server.id);
        let mode = said.map_or(server.setup.default_mode, |(_, mode)| *mode);
        let refusal = self.refusal(mode, cx);
        let path = now.picks().filter(|_| refusal.is_none()).map(str::to_owned);
        let says = match mode {
            ServerMode::Run => "Run in this folder",
            ServerMode::Attach => "Attach this folder",
        };
        let this = cx.weak_entity();
        let id = server.id.clone();
        let modes = inline_choice(
            "This session",
            &MODES,
            mode,
            window,
            cx,
            move |mode, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.remote.mode = Some((id.clone(), mode));
                    cx.notify();
                });
            },
        );
        let can_pick = path.is_some();
        let picked = server.clone();
        let button = lit("pick", says, 4.0, can_pick, palette, window, cx)
            .py(px(4.0))
            .px(px(12.0))
            .rounded(px(4.0))
            .bg(palette.high())
            .text_size(px(TEXT))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(palette.theme.color.surface.card))
            .when(!can_pick, |button| button.opacity(0.4))
            .child(label(says))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(path) = &path {
                    this.pick_on_server(&picked, path, mode, cx);
                }
            }));
        let button = match refusal {
            Some(why) => titled(button, why).into_any_element(),
            None => button.into_any_element(),
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .py(px(7.0))
            .px(px(10.0))
            .border_t_1()
            .border_color(line(palette))
            .child(modes)
            .child(div().flex().ml_auto().child(button))
    }

    /// Why the session can't have a folder for that, if it can't.
    fn refusal(&self, mode: ServerMode, cx: &App) -> Option<String> {
        let session = self.draft.as_ref().map(Draft::session)?;
        let lineup = self.state.read(cx).lineup();
        match mode {
            ServerMode::Run => run::no_run(&session.tool, lineup),
            ServerMode::Attach => run::no_tools(&session.tool, &session.exec_mode, lineup),
        }
    }
}

/// How a connection stands: a reason takes the lines it needs.
fn pill_of(standing: &Standing, palette: Palette) -> Div {
    if standing.tone == Tone::Bad {
        wrapping_pill(standing, palette)
    } else {
        div().flex().child(pill(standing, palette))
    }
}

fn mark(which: Icon, size: f32, color: Hsla) -> Div {
    div()
        .flex()
        .flex_none()
        .text_color(color)
        .child(icon(which, size))
}

/// Something to press with a ring of the menu's own for the keyboard. The
/// pointer fills it.
fn pressed(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    radius: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let hover = window.with_id(id.clone(), |window| Hover::of("hover", window, cx));
    let is_on = hover.is_on(cx);
    lit(id, name, radius, true, palette, window, cx)
        .rounded(px(radius))
        .when(is_on, |button| button.bg(palette.srf()))
        .on_hover(hover.listen())
}

/// The same without what the pointer does.
fn lit(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    radius: f32,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let focus = window.with_id(id.clone(), |window| {
        own_focus("focus", window, cx).tab_stop(is_enabled)
    });
    let ring = is_ringed(&focus, window, cx).then(|| {
        div()
            .absolute()
            .inset_0()
            .rounded(px(radius))
            .border_2()
            .border_color(palette.fg(0.55))
    });
    pressable(id, name)
        .track_focus(&focus)
        .relative()
        .when(!is_enabled, |button| button.cursor_default())
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .children(ring)
}

/// A line of status, with what can be done about it.
fn note(color: Hsla) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .py(px(12.0))
        .px(px(14.0))
        .text_size(px(TEXT))
        .text_color(color)
}

fn said(text: impl Into<SharedString>) -> Div {
    div().max_w(px(WIDTH - 28.0)).child(paragraph(text))
}

fn note_button(
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    lit(name, name, 5.0, true, palette, window, cx)
        .py(px(2.0))
        .px(px(9.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(strong_line(palette))
        .bg(palette.srf())
        .text_size(px(SMALL))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(name))
}
