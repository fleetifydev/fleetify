//! The server that a session runs on, in the chat's head
//! (`remote/run-indicator.tsx`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_host::terminal::Job;
use fleetify_viewmodel::remote::session::{acts, sentence, server_of, Act, NO_OWN_TOOLS};
use fleetify_viewmodel::remote::{standing, Deed};
use gpui::{
    canvas, div, prelude::*, px, relative, App, Bounds, Context, DismissEvent, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    Pixels, Role, Window,
};

use super::composer::servers::dot;
use crate::assets::Icon;
use crate::settings::Tab;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::terminal;
use crate::theme::{cast, hsla, palette};
use crate::ui::button::{faded, is_ringed, pressable};
use crate::ui::icon::icon;
use crate::ui::menu::go_round;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const FADES: Duration = Duration::from_millis(120);
const WIDTH: f32 = 240.0;

pub struct ServerChip {
    state: Entity<AppState>,
    session: String,
    at: Rc<Cell<Bounds<Pixels>>>,
    menu: Option<Entity<ChipMenu>>,
}

impl ServerChip {
    pub fn new(state: Entity<AppState>, session: &str, cx: &mut Context<Self>) -> Self {
        let remote = state.read(cx).remote.clone();
        cx.observe(&remote, |_, _, cx| cx.notify()).detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            session: session.to_owned(),
            at: Rc::default(),
            menu: None,
        }
    }

    fn turn_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let state = self.state.read(cx);
        let Some(session) = state.session(&self.session) else {
            return;
        };
        let Some(server) = server_of(session, state.remote.read(cx).known()) else {
            return;
        };
        let (rows, overlays) = (acts(server), state.overlays.clone());
        let server = (server.id.clone(), server.setup.name.clone());
        let (state, at) = (self.state.clone(), self.at.clone());
        let menu = cx.new(|cx| ChipMenu {
            rows: rows
                .into_iter()
                .map(|(name, act)| (name, act, cx.focus_handle().tab_stop(true)))
                .collect(),
            state,
            server,
            at,
        });
        cx.subscribe(&menu, |this, closed, _: &DismissEvent, cx| {
            this.menu.take_if(|menu| *menu == closed);
            cx.notify();
        })
        .detach();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        self.menu = Some(menu);
        cx.notify();
    }
}

impl Render for ServerChip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let state = self.state.read(cx);
        let session = state.session(&self.session);
        let server = session.and_then(|session| server_of(session, state.remote.read(cx).known()));
        let Some(server) = server else {
            return div().into_any_element();
        };
        let (name, says) = (server.setup.name.clone(), sentence(server));
        let tone = standing(&server.state).tone;
        let hover = Hover::of("hover", window, cx);
        let is_lit = self.menu.is_some() || hover.is_on(cx);
        let text = if is_lit { palette.med() } else { palette.low() };
        let text = faded("text", text, FADES, window, cx);
        let fill = palette.fg(if is_lit { 0.06 } else { 0.0 });
        let fill = faded("fill", fill, FADES, window, cx);
        let at = self.at.clone();
        let place = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
            .absolute()
            .inset_0();
        let chip = pressable("server", name.clone())
            .relative()
            .flex_none()
            .gap(px(6.0))
            .h(px(22.0))
            .max_w(px(220.0))
            .px(px(8.0))
            .rounded(px(5.0))
            .bg(fill)
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(text)
            .on_hover(hover.listen())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(place)
            .child(dot(tone, palette))
            .child(div().min_w_0().child(label(name).cut()))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.ghost())
                    .child(icon(Icon::ChevronDown, 11.0)),
            )
            .on_click(cx.listener(|this, _, window, cx| this.turn_menu(window, cx)));
        titled(chip, says).into_any_element()
    }
}

/// What can be done about the server.
pub struct ChipMenu {
    rows: Vec<(String, Act, FocusHandle)>,
    state: Entity<AppState>,
    /// Its ID and its name.
    server: (String, String),
    /// Where the chip is.
    at: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<DismissEvent> for ChipMenu {}

impl Focusable for ChipMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.rows[0].2.clone()
    }
}

impl ChipMenu {
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<_> = self.rows.iter().map(|(_, _, row)| row.clone()).collect();
        if go_round(&rows, event, window, cx) {
            cx.notify();
        }
    }

    fn run(&self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
        let (state, server) = (self.state.clone(), self.server.clone());
        // After the menu gave the keyboard back.
        window.defer(cx, move |window, cx| {
            let remote = state.read(cx).remote.clone();
            match act {
                // How it goes comes as the connection's state.
                Act::Connect => drop(remote.read(cx).run(Deed::Connect, &server.0)),
                Act::Ask { question } => {
                    remote.update(cx, |remote, cx| remote.open_prompt(&question, cx));
                }
                Act::Terminal => {
                    terminal::open(&state, server, Job::Shell, window, cx);
                }
                Act::Settings => {
                    state.update(cx, |state, cx| state.open_settings(Tab::Remote, cx));
                }
            }
        });
    }
}

impl Render for ChipMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let line = hsla(palette.theme.color.border.subtle);
        let at = self.at.get();
        let mut rows = Vec::with_capacity(self.rows.len());
        for (nth, (name, act, focus)) in self.rows.iter().enumerate() {
            let act = act.clone();
            let row = pressable(("act", nth), name.clone())
                .role(Role::MenuItem)
                .track_focus(focus)
                .w_full()
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(4.0))
                .text_size(px(12.5))
                .text_color(palette.med())
                .when(is_ringed(focus, window, cx), |row| row.bg(palette.fg(0.06)))
                .hover(|row| row.bg(palette.fg(0.06)))
                .child(div().min_w_0().child(label(name.clone()).cut()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run(act.clone(), window, cx);
                }));
            rows.push(row);
        }
        let note = div()
            .mt(px(3.0))
            .pt(px(6.0))
            .px(px(9.0))
            .pb(px(5.0))
            .border_t_1()
            .border_color(line)
            .text_size(px(11.0))
            .line_height(relative(1.45))
            .text_color(palette.dim())
            .child(paragraph(NO_OWN_TOOLS).within(px(WIDTH - 2.0 * (1.0 + 3.0 + 9.0))));
        let chip = self.at.clone();
        div()
            .id("server menu")
            .role(Role::Menu)
            .occlude()
            .absolute()
            .top(at.bottom() + px(6.0))
            .left(at.right() - px(WIDTH))
            .w(px(WIDTH))
            .p(px(3.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(line)
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![cast(
                gpui::black().opacity(0.42),
                [0.0, 8.0],
                28.0,
                0.0,
            )])
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // The chip closes it itself.
                if !chip.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(rows)
            .child(note)
    }
}
