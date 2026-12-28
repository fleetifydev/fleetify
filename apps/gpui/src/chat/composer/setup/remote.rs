//! The part of the source's menu for servers (`chat/remote-ssh-panel.tsx`,
//! `chat/remote-folder-listing.tsx`): a folder on one is picked, for the agent
//! to run there or to use the server's tools.

use fleetify_client::protocol::{Server, ServerMode, ServerPlace, ToAttach};
use fleetify_host::server_folders::ServerFolders;
use fleetify_viewmodel::draft::{Draft, Source};
use fleetify_viewmodel::remote::folders::Browsing;
use fleetify_viewmodel::remote::{destination, retry_note, run, standing};
use gpui::{div, prelude::*, px, App, Context, Div, FontWeight, IntoElement, Task, Window};

use super::parts::{quiet, words, TEXT};
use super::source::WIDTH;
use super::{Picked, Setup};
use crate::assets::Icon;
use crate::chat::server_folders::{
    lit, mark, note, note_button, pill_of, pressed, said, FolderList, SMALL,
};
use crate::settings::parts::{line, strong_line};
use crate::settings::remote::kit::{error_color, inline_choice};
use crate::settings::Tab;
use crate::theme::{hsla, Palette};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// What a folder can be picked for.
const MODES: [(ServerMode, &str); 2] = [
    (ServerMode::Run, "Run on server"),
    (ServerMode::Attach, "Attach to this session"),
];
const MANAGE: &str = "Manage servers…";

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
            return note(palette.dim()).child(said("Loading servers…", WIDTH));
        };
        let retry = note_button("Retry", palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.read_servers(cx)));
        note(error_color(palette))
            .child(said(format!("Couldn't load your servers: {why}"), WIDTH))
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
        let list = FolderList {
            folders: &self.remote.folders,
            state: &self.state,
            now,
            server,
            has_others: true,
            width: WIDTH,
            palette,
        };
        list.show(window, cx)
            .child(self.server_foot(now, server, palette, window, cx))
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
