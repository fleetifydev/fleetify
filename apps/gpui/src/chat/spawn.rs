//! The card on which Fleet asks where a new agent is to work
//! (`chat/spawn-form-card.tsx`).

use std::time::Duration;

use fleetify_client::protocol::{ServerPlace, SpawnForm};
use fleetify_host::server_folders::ServerFolders;
use fleetify_host::spawn_cards::SpawnCard;
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::spawn::{Approval, Asks, Look, Place};
use gpui::{
    div, prelude::*, px, relative, rgb, Animation, AnimationExt as _, App, Context, Div, Entity,
    FontWeight, Hsla, MouseButton, PathPromptOptions, SharedString, Stateful, Task, Window,
};

use super::composer::setup::parts::TEXT;
use super::server_folders::{lit, note, note_button, said, FolderList, SMALL};
use crate::assets::mono;
use crate::settings::parts::line;
use crate::settings::providers::kit::redrawn_by;
use crate::settings::remote::kit::error_color;
use crate::settings::Tab;
use crate::state::AppState;
use crate::theme::{curve, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::rich::{rich, Look as Style, Wrap};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const COMES: Duration = Duration::from_millis(180);
const RED: u32 = 0xe0_70_6a;
/// What a folder's field has around it until one is picked.
const PURPLE: u32 = 0x7c_6a_f7;
const MANAGE: &str = "Manage servers…";

pub struct Spawning {
    state: Entity<AppState>,
    card: SpawnCard,
    /// The folders of the server that the agent goes to.
    folders: ServerFolders,
    width: f32,
    /// All of the task that is to be approved shows.
    shows_all: bool,
    _redrawn: [Task<()>; 2],
}

/// The card's colours. In the dark theme they are its own.
struct Ink {
    /// Of a field that nothing is in yet.
    hint: Hsla,
    /// Of the words, from faint to strong.
    faint: Hsla,
    dim: Hsla,
    med: Hsla,
    high: Hsla,
    field: Hsla,
    edge: Hsla,
    /// Of the button that makes the agent, on and off.
    button: (Hsla, Hsla),
    off: (Hsla, Hsla),
}

impl Ink {
    fn of(palette: Palette) -> Self {
        let own = |color: u32| Hsla::from(rgb(color));
        if palette.dark {
            return Self {
                hint: own(0x7a_7a_7a),
                faint: own(0x6a_6a_6a),
                dim: own(0xa8_a8_a8),
                med: own(0xc4_c4_c4),
                high: own(0xec_ec_ec),
                field: own(0x0e_0e_0e),
                edge: gpui::white().opacity(0.1),
                button: (own(0xf5_f5_f5), own(0x0a_0a_0a)),
                off: (gpui::white().opacity(0.15), own(0x77_77_77)),
            };
        }
        let card = hsla(palette.theme.color.surface.card);
        Self {
            hint: palette.dim(),
            faint: palette.dim(),
            dim: palette.dim(),
            med: palette.med(),
            high: palette.high(),
            field: card,
            edge: line(palette),
            button: (palette.high(), card),
            off: (palette.fg(0.15), palette.dim()),
        }
    }
}

impl Spawning {
    pub fn new(
        state: Entity<AppState>,
        message: &str,
        form: &SpawnForm,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = state.read(cx);
        let card = now.spawns.open(message, form);
        let folders = now.remote.read(cx).folders();
        let remote = now.remote.clone();
        cx.observe(&remote, |this, _, cx| {
            this.look_into(cx);
            cx.notify();
        })
        .detach();
        let mut changes = card.watch();
        let follows = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let shown = this.update(cx, |this, cx| {
                    this.look_into(cx);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        });
        let this = Self {
            _redrawn: [follows, redrawn_by(folders.watch(), cx)],
            state,
            card,
            folders,
            width: 0.0,
            shows_all: false,
        };
        this.look_into(cx);
        this
    }

    pub fn set_width(&mut self, width: f32) {
        self.width = width;
    }

    fn look(&self, cx: &App) -> Look {
        let known = self.state.read(cx).remote.read(cx).known();
        self.card.watch().borrow().look(known)
    }

    /// The agent that it is about, and whether it is being made. None once the user
    /// called it off.
    pub fn agent(&self, cx: &App) -> Option<(Option<String>, bool)> {
        match self.look(cx) {
            Look::Gone => None,
            Look::Made { tool, session, .. } => {
                let state = self.state.read(cx);
                let session = session.and_then(|id| state.session(&id));
                Some((session.map(|session| session.tool.clone()).or(tool), false))
            }
            Look::Asks { asks } => Some((asks.tool, asks.is_busy)),
        }
    }

    /// Reads the usual folder of the server that the agent is to run on.
    fn look_into(&self, cx: &App) {
        let Look::Asks { asks } = self.look(cx) else {
            return;
        };
        if let Place::OnServer {
            id,
            is_known: true,
            folder: None,
        } = asks.place
        {
            let is_there = |now: &fleetify_viewmodel::remote::folders::Browsing| now.server == id;
            if !self.folders.watch().borrow().as_ref().is_some_and(is_there) {
                self.folders.open(&id, ServerPlace::Usual);
            }
        }
    }

    fn pick_here(&self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        let card = self.card.clone();
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            if let Some(folder) = paths.first().map(|path| path.display().to_string()) {
                card.change(|card| card.pick_folder(Some(folder)));
            }
        })
        .detach();
    }

    fn manage(&self, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.open_settings(Tab::Remote, cx));
    }

    fn made(
        &self,
        name: String,
        place: String,
        session: Option<String>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let style = |color: Hsla| Style {
            color: Some(color),
            ..Style::default()
        };
        let name = (
            name.into(),
            Style {
                weight: Some(FontWeight::MEDIUM),
                ..style(palette.high())
            },
        );
        let says = rich(vec![
            ("Created agent ".into(), style(palette.med())),
            name,
            (place.into(), style(palette.dim())),
        ]);
        let open = session.map(|session| {
            pressable("open", "Open")
                .text_color(palette.med())
                .font_weight(FontWeight::MEDIUM)
                .border_b_1()
                .border_color(palette.med())
                .line_height(relative(1.2))
                .hover(|open| open.text_color(palette.high()))
                .child(label("Open"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let state = this.state.clone();
                    state.update(cx, |state, cx| state.open_session(&session, cx));
                }))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(7.0))
            .text_size(px(sizes::S12_5))
            .line_height(relative(1.5))
            .child(div().min_w_0().child(says))
            .children(open)
    }

    fn asks(
        &self,
        asks: Asks,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ink = &Ink::of(palette);
        let red = Hsla::from(rgb(RED));
        let mono = mono(cx);
        let title = div()
            .font_family(mono.clone())
            .text_size(px(sizes::S10))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink.dim)
            .child(label(asks.title.to_uppercase()).spacing(0.12));
        let is_refused = asks.approval.is_some();
        let style = |color: Hsla| Style {
            color: Some(color),
            ..Style::default()
        };
        let mode = Style {
            family: Some(mono),
            ..style(if is_refused { red } else { ink.med })
        };
        let mut about = vec![
            (asks.before.into(), style(ink.med)),
            (asks.mode.into(), mode),
            (asks.after.into(), style(ink.med)),
        ];
        about.extend(
            asks.task
                .map(|task| (format!(" — {task}").into(), style(ink.faint))),
        );
        let about = div()
            .text_size(px(sizes::S12))
            .line_height(relative(1.5))
            .child(rich(about));
        let approval = asks
            .approval
            .map(|approval| self.approval(&approval, ink, palette, cx));
        let place = self.place(&asks.place, ink, palette, window, cx);
        let folders = asks.folders.into_iter().map(|folder| {
            let card = self.card.clone();
            chip(folder.path.clone(), folder.name, palette).on_click(move |_, _, _| {
                let path = folder.path.clone();
                card.change(|card| card.pick_folder(Some(path)));
            })
        });
        let folders: Vec<_> = folders.collect();
        let folders = (!folders.is_empty()).then(|| chips().children(folders));
        let error = asks.error.map(|error| {
            div()
                .text_size(px(sizes::S11_5))
                .text_color(red)
                .child(paragraph(error))
        });
        let button = |name: SharedString| {
            pressable(name.clone(), name.clone())
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .text_size(px(sizes::S12))
                .child(label(name))
        };
        let card = self.card.clone();
        let cancel = button("Cancel".into())
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink.dim)
            .on_click(move |_, _, _| card.change(|card| card.call_off()));
        let (fill, words) = if asks.can_create { ink.button } else { ink.off };
        let card = self.card.clone();
        let create = button(asks.create.into())
            .border_1()
            .border_color(ink.button.0)
            .bg(fill)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(words)
            .when(!asks.can_create, |create| create.cursor_default())
            .when(asks.can_create, |create| {
                create.on_click(move |_, _, _| card.create())
            });
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(palette.fg(0.1))
            .bg(hsla(palette.theme.color.surface.sidebar))
            // A press in here selects nothing of the chat.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(title)
            .child(about)
            .children(approval)
            .child(place)
            .children(folders)
            .children(error)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.0))
                    .child(cancel)
                    .child(create),
            )
    }

    /// All that a press on the button approves.
    fn approval(
        &self,
        approval: &Approval,
        ink: &Ink,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        const SHORT: f32 = 168.0;
        const LONG: f32 = 480.0;
        let mono = mono(cx);
        let facts = approval.facts.iter();
        let facts = facts.map(|fact| div().child(paragraph(fact.clone())));
        let facts = div()
            .font_family(mono.clone())
            .text_size(px(sizes::S11_5))
            .line_height(relative(1.6))
            .text_color(ink.dim)
            .children(facts);
        let most = if approval.is_long && !self.shows_all {
            SHORT
        } else {
            LONG
        };
        let task = (!approval.task.is_empty()).then(|| {
            let style = Style {
                color: Some(palette.med()),
                ..Style::default()
            };
            let text = rich(vec![(approval.task.clone().into(), style)]).wrap(Wrap::Letters);
            div()
                .id("task")
                .w_full()
                .max_h(px(most))
                .overflow_y_scroll()
                .px(px(11.0))
                .py(px(8.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(line(palette))
                .bg(palette.fg(0.04))
                .font_family(mono)
                .text_size(px(sizes::S11_5))
                .line_height(relative(1.55))
                .child(text)
        });
        let all = approval.is_long.then(|| {
            let says = if self.shows_all {
                "Show less".to_owned()
            } else {
                format!("Show all · {} lines", approval.lines)
            };
            let says = SharedString::from(says);
            let button = pressable("all", says.clone())
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(5.0))
                .text_size(px(sizes::S11))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.dim())
                .child(label(says))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shows_all = !this.shows_all;
                    cx.notify();
                }));
            div().flex().child(button)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(facts)
            .child(
                div()
                    .text_size(px(sizes::S11))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink.dim)
                    .child(label("First task")),
            )
            .children(task)
            .children(all)
    }

    fn place(
        &self,
        place: &Place,
        ink: &Ink,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        match place {
            Place::Servers { servers } if servers.is_empty() => {
                let manage = chip("manage", MANAGE, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.manage(cx)));
                chips()
                    .gap(px(8.0))
                    .items_center()
                    .text_size(px(sizes::S12))
                    .text_color(ink.med)
                    .child(label("You have no saved servers."))
                    .child(manage)
            }
            Place::Servers { servers } => {
                let servers = servers.iter().map(|server| {
                    let (card, name) = (self.card.clone(), server.name.clone());
                    let pick = chip(server.name.clone(), server.name.clone(), palette)
                        .on_click(move |_, _, _| card.pick_server(&name));
                    match &server.stands {
                        Some(stands) => titled(pick, stands.clone()).into_any_element(),
                        None => pick.into_any_element(),
                    }
                });
                chips().children(servers.collect::<Vec<_>>())
            }
            Place::OnServer {
                folder: Some(folder),
                ..
            } => {
                let card = self.card.clone();
                let field = field(folder.clone(), ink.high, ink.edge, ink);
                let another =
                    field.on_click(move |_, _, _| card.change(|card| card.pick_folder(None)));
                div().child(another)
            }
            Place::OnServer { id, .. } => {
                let list = self.on_server(id, palette, window, cx);
                div()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(ink.edge)
                    .overflow_hidden()
                    .child(list)
            }
            Place::Here { folder } => {
                let (says, color, edge) = match folder {
                    Some(folder) => (folder.clone(), ink.high, ink.edge),
                    None => {
                        let purple = Hsla::from(rgb(PURPLE));
                        ("Pick a folder…".to_owned(), ink.hint, purple)
                    }
                };
                let field = field(says, color, edge, ink);
                div().child(field.on_click(cx.listener(|this, _, _, cx| this.pick_here(cx))))
            }
        }
    }

    /// The folders of the server `id`, and the button that takes the one that shows.
    fn on_server(
        &self,
        id: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const PICK: &str = "Use this folder";
        let remote = self.state.read(cx).remote.clone();
        let width = self.width - 28.0;
        let server = remote.read(cx).known().get(id).cloned();
        let now = self.folders.watch().borrow().clone();
        let Some((server, now)) = server.zip(now) else {
            if remote.read(cx).known().is_listed() {
                let manage = note_button(MANAGE, palette, window, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.manage(cx)));
                return note(palette.dim())
                    .child(said("That server isn't saved any more.", width))
                    .child(manage);
            }
            let Some(why) = remote.read(cx).error() else {
                return note(palette.dim()).child(said("Loading servers…", width));
            };
            let again = note_button("Retry", palette, window, cx)
                .on_click(move |_, _, cx| remote.read(cx).read());
            return note(error_color(palette))
                .child(said(format!("Couldn't load your servers: {why}"), width))
                .child(again);
        };
        let list = FolderList {
            folders: &self.folders,
            state: &self.state,
            now: &now,
            server: &server,
            has_others: false,
            width,
            palette,
        };
        let path = now.picks().map(str::to_owned);
        let can_pick = path.is_some();
        let card = self.card.clone();
        let pick = lit("pick", PICK, 4.0, can_pick, palette, window, cx)
            .py(px(4.0))
            .px(px(12.0))
            .rounded(px(4.0))
            .bg(palette.high())
            .text_size(px(TEXT))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(palette.theme.color.surface.card))
            .when(!can_pick, |pick| pick.opacity(0.4))
            .child(label(PICK))
            .on_click(move |_, _, _| {
                if let Some(path) = path.clone() {
                    card.change(|card| card.pick_server_folder(path));
                }
            });
        list.show(window, cx).child(
            div()
                .flex()
                .justify_end()
                .py(px(7.0))
                .px(px(10.0))
                .border_t_1()
                .border_color(line(palette))
                .child(pick),
        )
    }
}

impl Render for Spawning {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        match self.look(cx) {
            Look::Gone => div().into_any_element(),
            Look::Made {
                name,
                place,
                session,
                ..
            } => self
                .made(name, place, session, palette, cx)
                .into_any_element(),
            Look::Asks { asks } => {
                let card = self.asks(*asks, palette, window, cx);
                if cx.reduce_motion() {
                    return card.into_any_element();
                }
                let comes = Animation::new(COMES).with_easing(curve(easing::ARRIVE));
                card.relative()
                    .with_animation("comes", comes, |card, time| {
                        card.opacity(time).top(px(6.0 * (1.0 - time)))
                    })
                    .into_any_element()
            }
        }
    }
}

fn chips() -> Div {
    div().flex().flex_wrap().gap(px(6.0))
}

/// Something that can be picked, a server or a folder.
fn chip(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    let name = name.into();
    pressable(id.into(), name.clone())
        .px(px(7.0))
        .py(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
        .text_size(px(SMALL))
        .text_color(palette.med())
        .child(label(name))
}

/// A field that shows a folder. A press picks another.
fn field(says: String, color: Hsla, edge: Hsla, ink: &Ink) -> Stateful<Div> {
    let says = SharedString::from(says);
    pressable("folder", says.clone())
        .w_full()
        .h(px(30.0))
        .px(px(8.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(edge)
        .bg(ink.field)
        .text_size(px(sizes::S12_5))
        .text_color(color)
        .child(label(says).cut())
}
