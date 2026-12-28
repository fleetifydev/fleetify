//! The terminals of a session (`workspace/panes/terminal-view.tsx`).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use fleetify_desktop::system;
use fleetify_host::terminal::{Job, Purpose};
use fleetify_viewmodel::workspace::shells::{works, Shells, Works, SIZES, USUAL_SIZE};
use fleetify_viewmodel::workspace::View;
use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Bounds, Context, DismissEvent, Div, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, MouseDownEvent, Pixels, Role, SharedString,
    Subscription, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::head_button;
use crate::assets::Icon;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::terminal::TerminalView;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::field::{field, show};
use crate::ui::icon::icon;
use crate::ui::menu::{coming_in, float, page, row, separator, Kind};
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

pub struct Terminals {
    state: Entity<AppState>,
    session: String,
    shells: Shells,
    /// The terminals by their IDs, each from when it is first shown.
    views: HashMap<u32, Entity<TerminalView>>,
    letters: f32,
    renaming: Option<Renaming>,
    options_at: Rc<Cell<Bounds<Pixels>>>,
    menu: Option<Entity<OptionsMenu>>,
    /// One is to get the keyboard.
    calls: bool,
}

struct Renaming {
    shell: u32,
    field: Entity<InputState>,
    _done: Subscription,
}

/// What the menu of the terminals does.
#[derive(Clone, Copy)]
enum Act {
    New,
    Show(u32),
    Rename,
    Clear,
    SelectAll,
    CopyAll,
    Letters(u8),
    Restart,
    Reveal,
    Close,
}

impl Terminals {
    pub fn new(state: Entity<AppState>, session: &str, cx: &mut Context<Self>) -> Self {
        let letters = state.read(cx).remembered.get().terminal_size();
        Self {
            state,
            session: session.to_owned(),
            shells: Shells::default(),
            views: HashMap::new(),
            letters: f32::from(letters),
            renaming: None,
            options_at: Rc::default(),
            menu: None,
            calls: false,
        }
    }

    /// What a terminal of the session is opened for. None once the session or
    /// its server is gone.
    fn purpose(&self, cx: &App) -> Option<Purpose> {
        let state = self.state.read(cx);
        Some(match works(state.session(&self.session)?) {
            Works::Here(folder) => Purpose::Shell {
                folder,
                shell: None,
            },
            Works::On(id) => {
                let server = state.remote.read(cx).known().get(&id)?;
                Purpose::Server {
                    name: server.setup.name.clone(),
                    id,
                    job: Job::Shell,
                }
            }
        })
    }

    fn front(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        let id = self.shells.front();
        if !self.views.contains_key(&id) {
            let purpose = self.purpose(cx)?;
            let own = self.state.read(cx);
            let (runtime, letters) = (own.runtime.clone(), self.letters);
            let servers = own.browser.servers.clone();
            let view = cx.new(|cx| {
                let view = TerminalView::new(purpose, runtime, window, cx);
                view.restarting(letters).telling(servers)
            });
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            self.views.insert(id, view);
        }
        self.views.get(&id).cloned()
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.views.get(&self.shells.front()).cloned();
        self.calls = true;
        match act {
            Act::New => {
                self.shells.add();
            }
            Act::Show(id) => self.shells.show(id),
            Act::Rename => {
                self.calls = false;
                self.rename(self.shells.front(), window, cx);
            }
            Act::Clear => {
                if let Some(front) = front {
                    front.update(cx, |front, _| front.clear());
                }
            }
            Act::SelectAll => {
                if let Some(front) = front {
                    front.update(cx, |front, _| front.select_all());
                }
            }
            Act::CopyAll => {
                if let Some(front) = front {
                    front.update(cx, |front, cx| front.copy_all(cx));
                }
            }
            Act::Letters(size) => {
                self.letters = f32::from(size);
                for view in self.views.values() {
                    view.update(cx, |view, cx| view.set_letters(f32::from(size), cx));
                }
                let kept = (size != USUAL_SIZE).then_some(size);
                self.state
                    .read(cx)
                    .remembered
                    .update(|state| state.terminal_size = kept);
            }
            Act::Restart => self.restart(cx),
            Act::Reveal => {
                let Some(Purpose::Shell {
                    folder: Some(folder),
                    ..
                }) = self.purpose(cx)
                else {
                    return;
                };
                let runtime = &self.state.read(cx).runtime;
                drop(runtime.spawn(async move { system::show_item_in_folder(folder).await }));
            }
            Act::Close => self.close(self.shells.front(), cx),
        }
        cx.notify();
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        if let Some(front) = self.views.get(&self.shells.front()) {
            front.update(cx, |front, cx| front.restart(cx));
        }
        self.calls = true;
        cx.notify();
    }

    /// Closes a terminal, which ends its program. The last one takes the view
    /// along.
    fn close(&mut self, id: u32, cx: &mut Context<Self>) {
        self.views.remove(&id);
        if self.shells.close(id) {
            self.shells = Shells::default();
            self.state.update(cx, |state, cx| {
                state.change_workspace(|workspace| workspace.close_view(View::Terminal), cx);
            });
        }
        self.calls = true;
        cx.notify();
    }

    fn rename(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.shells.all().iter().find(|shell| shell.id == id) else {
            return;
        };
        let name = shell.name.clone();
        let field = field("", window, cx);
        field.update(cx, |field, cx| {
            field.set_value(name, window, cx);
            field.select_all(window, cx);
        });
        field.read(cx).focus_handle(cx).focus(window, cx);
        let done = cx.subscribe_in(&field, window, |this, _, event, _, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.keep_name(cx);
                this.calls = true;
            }
            // The keyboard went elsewhere, and stays there.
            InputEvent::Blur => this.keep_name(cx),
            InputEvent::Change | InputEvent::Focus => {}
        });
        self.renaming = Some(Renaming {
            shell: id,
            field,
            _done: done,
        });
        cx.notify();
    }

    fn keep_name(&mut self, cx: &mut Context<Self>) {
        if let Some(renaming) = self.renaming.take() {
            let name = renaming.field.read(cx).value().to_string();
            self.shells.rename(renaming.shell, &name);
            cx.notify();
        }
    }

    /// The button of the menu, which stands in the workspace's bar.
    pub fn options(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let at = self.options_at.clone();
        let place = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
            .absolute()
            .inset_0();
        let is_open = self.menu.is_some();
        head_button("Terminal options", Icon::Ellipsis, 16.0, is_open, palette)
            .relative()
            .child(place)
            .on_click(cx.listener(|this, _, window, cx| this.turn_menu(window, cx)))
    }

    fn turn_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let this = cx.entity();
        let has_folder = matches!(
            self.purpose(cx),
            Some(Purpose::Shell {
                folder: Some(_),
                ..
            })
        );
        let menu = cx.new(|cx| OptionsMenu {
            of: cx.weak_entity(),
            terminals: this,
            shells: self.shells.clone(),
            letters: self.letters as u8,
            has_folder,
            is_sizes: false,
            at: self.options_at.clone(),
            focus: cx.focus_handle(),
        });
        cx.subscribe(&menu, |this, closed, _: &DismissEvent, cx| {
            this.menu.take_if(|menu| *menu == closed);
            cx.notify();
        })
        .detach();
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        self.menu = Some(menu);
        cx.notify();
    }

    /// The terminals as chips, once there are several.
    fn strip(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if self.shells.all().len() < 2 && self.renaming.is_none() {
            return None;
        }
        let mut chips = Vec::new();
        for shell in self.shells.all() {
            chips.push(self.chip(shell.id, &shell.name, palette, window, cx));
        }
        let more = pressable("New terminal", "New terminal")
            .flex_none()
            .justify_center()
            .size(px(26.0))
            .rounded(px(7.0))
            .text_color(palette.dim())
            .hover(|more| more.bg(palette.fg(0.085)).text_color(palette.high()))
            .child(icon(Icon::Plus, 13.0))
            .on_click(cx.listener(|this, _, window, cx| this.act(Act::New, window, cx)));
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .h(px(38.0))
                .px(px(10.0))
                .border_b_1()
                .border_color(hsla(palette.theme.color.border.subtle))
                .children(chips)
                .child(titled(more, "New terminal")),
        )
    }

    fn chip(
        &self,
        id: u32,
        name: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(renaming) = self.renaming.as_ref().filter(|now| now.shell == id) {
            return div()
                .flex()
                .items_center()
                .w(px(140.0))
                .h(px(22.0))
                .px(px(6.0))
                .rounded(px(5.0))
                .border_1()
                .border_color(hsla(palette.theme.color.border.strong))
                .text_size(px(13.0))
                .text_color(palette.high())
                .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                    this.renaming = None;
                    this.calls = true;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(show(&renaming.field, palette, cx)),
                )
                .into_any_element();
        }
        let is_front = self.shells.front() == id;
        let view = self.views.get(&id);
        let has_ended = view.is_some_and(|view| view.read(cx).has_ended());
        window.with_id(("shell", u64::from(id)), |window| {
            let hover = Hover::of("hover", window, cx);
            let is_lit = is_front || hover.is_on(cx);
            let dot = if has_ended {
                palette.ghost()
            } else {
                gpui::rgb(0x005f_bf7a).into()
            };
            let cross = is_lit.then(|| {
                pressable("Close terminal", "Close terminal")
                    .flex_none()
                    .text_color(palette.dim())
                    .hover(|cross| cross.text_color(palette.high()))
                    .child(icon(Icon::X, 11.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close(id, cx);
                    }))
            });
            pressable(("shell", u64::from(id)), name.to_owned())
                .role(Role::Tab)
                .min_w_0()
                .max_w(px(200.0))
                .gap(px(7.0))
                .h(px(26.0))
                .px(px(9.0))
                .rounded(px(7.0))
                .text_size(px(13.0))
                .text_color(if is_lit {
                    palette.high()
                } else {
                    palette.dim()
                })
                .when(is_front, |chip| chip.bg(palette.fg(0.085)))
                .on_hover(hover.listen())
                .child(div().flex_none().size(px(6.0)).rounded_full().bg(dot))
                .child(div().min_w_0().child(label(name.to_owned()).cut()))
                .children(cross)
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        this.act(Act::Show(id), window, cx);
                        if event.click_count() == 2 {
                            this.act(Act::Rename, window, cx);
                        }
                    }),
                )
                .into_any_element()
        })
    }
}

impl Render for Terminals {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let strip = self.strip(palette, window, cx);
        let front = self.front(window, cx);
        if std::mem::take(&mut self.calls) && self.renaming.is_none() {
            if let Some(front) = &front {
                let focus = front.focus_handle(cx);
                // It isn't there before this frame.
                window.on_next_frame(move |window, cx| focus.focus(window, cx));
            }
        }
        let has_ended = front.as_ref().is_some_and(|view| view.read(cx).has_ended());
        let again = has_ended.then(|| {
            let again = pressable("Restart terminal", "Restart terminal")
                .gap(px(7.0))
                .h(px(30.0))
                .px(px(12.0))
                .rounded_full()
                .bg(hsla(palette.theme.color.surface.float))
                .shadow(palette.shadows(palette.theme.shadow.float_ring))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(icon(Icon::RotateCw, 13.0))
                .child(label("Restart terminal"))
                .on_click(cx.listener(|this, _, _, cx| this.restart(cx)));
            div()
                .absolute()
                .bottom(px(18.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(again)
        });
        div().flex().flex_col().size_full().children(strip).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .children(front)
                .children(again),
        )
    }
}

/// What can be done with the terminals.
pub struct OptionsMenu {
    of: gpui::WeakEntity<Self>,
    terminals: Entity<Terminals>,
    shells: Shells,
    letters: u8,
    /// Its folder is on this computer.
    has_folder: bool,
    /// It shows the sizes of letters.
    is_sizes: bool,
    at: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for OptionsMenu {}

impl Focusable for OptionsMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl OptionsMenu {
    /// Closes the menu and does what was picked.
    fn does(&self, act: Act) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let (menu, terminals) = (self.of.clone(), self.terminals.clone());
        move |_, window, cx| {
            let _ = menu.update(cx, |_, cx| cx.emit(DismissEvent));
            // After the menu gave the keyboard back.
            let terminals = terminals.clone();
            window.defer(cx, move |window, cx| {
                terminals.update(cx, |terminals, cx| terminals.act(act, window, cx));
            });
        }
    }

    fn sizes(&self, cx: &mut Context<Self>) -> Div {
        let back = row(Kind::Words, "Font size")
            .back()
            .on_press(cx.listener(|this, _, _, cx| {
                this.is_sizes = false;
                cx.notify();
            }));
        let sizes = SIZES.map(|size| {
            let usual = if size == USUAL_SIZE { " (default)" } else { "" };
            row(Kind::Words, format!("{size} pt{usual}"))
                .ticked(size == self.letters)
                .on_press(self.does(Act::Letters(size)))
        });
        div().flex().flex_col().child(back).children(sizes)
    }

    fn main(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let shells = self.shells.all();
        let rows = shells.iter().map(|shell| {
            row(Kind::Words, SharedString::from(shell.name.clone()))
                .ticked(shell.id == self.shells.front())
                .on_press(self.does(Act::Show(shell.id)))
        });
        let line = || separator(Kind::Words, palette);
        let plain = |name: &'static str, act| row(Kind::Words, name).on_press(self.does(act));
        let close = if shells.len() > 1 {
            "Close terminal"
        } else {
            "Close"
        };
        div()
            .flex()
            .flex_col()
            .child(plain("New terminal", Act::New))
            .child(line())
            .children(rows)
            .child(line())
            .child(plain("Rename terminal", Act::Rename))
            .child(plain("Clear", Act::Clear))
            .child(plain("Select all", Act::SelectAll))
            .child(plain("Copy all output", Act::CopyAll))
            .child(line())
            .child(
                row(Kind::Words, "Font size")
                    .note(format!("{} pt", self.letters))
                    .more()
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.is_sizes = true;
                        cx.notify();
                    })),
            )
            .child(plain("Restart terminal", Act::Restart))
            .children(
                self.has_folder
                    .then(|| plain("Show folder in the file manager", Act::Reveal)),
            )
            .child(line())
            .child(
                row(Kind::Words, close)
                    .danger()
                    .on_press(self.does(Act::Close)),
            )
    }
}

impl Render for OptionsMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const WIDTH: f32 = 250.0;
        let palette = palette(window, cx);
        let content = if self.is_sizes {
            page("sizes", self.sizes(cx)).into_any_element()
        } else {
            self.main(palette, cx).into_any_element()
        };
        let button = self.at.get();
        let own = self.at.clone();
        let menu = float("terminal options", palette)
            .role(Role::Menu)
            .track_focus(&self.focus)
            .top(button.bottom() + px(4.0))
            .left(button.right() - px(WIDTH))
            .w(px(WIDTH))
            .p(px(5.0))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !own.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                if this.is_sizes {
                    this.is_sizes = false;
                    cx.notify();
                } else {
                    cx.emit(DismissEvent);
                }
            }))
            .child(content);
        coming_in("terminal options coming", menu)
    }
}
