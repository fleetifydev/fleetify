//! Where the account is signed in, and what can be done about it
//! (`settings/account/devices-card.tsx`).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use chrono::Local;
use fleetify_desktop::account_devices;
use fleetify_viewmodel::settings::devices::{self, Action, Browser, Desktop};
use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, App, Bounds, Context, DismissEvent, Div,
    Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, Pixels, SharedString,
    Subscription, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use serde_json::Value;

use super::parts::{button, filled, line, quiet, small, strong_line, Tones, GREEN, RED};
use crate::assets::Icon;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, palette, Palette};
use crate::ui::button::{is_ringed, own_ring, pressable, ringed};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::rich::{rich, Look};
use crate::ui::text::{label, paragraph};

const REFRESH: Duration = Duration::from_secs(30);
/// The height of the line that says how many sessions are open.
const LINE: f32 = 20.13;
/// What a row's text always has beside the question at the row's end, in a
/// window that isn't very narrow.
const ROOM: f32 = 260.0;
/// The most letters a name has.
const LONGEST: usize = 64;

/// One thing the account is signed in on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Which {
    Desktop(String),
    Browser(String),
    /// All of them.
    All,
}

/// What the user asked for.
#[derive(Clone)]
enum Deed {
    Rename(String),
    SignOut,
    Remove,
}

#[derive(Default)]
enum Mode {
    #[default]
    View,
    Rename(Entity<InputState>, #[allow(dead_code)] Subscription),
    /// Asks whether to go on.
    Confirm(Deed),
}

/// What a row is at.
#[derive(Default)]
struct RowState {
    mode: Mode,
    is_busy: bool,
    error: Option<SharedString>,
    /// Whether the user opened or closed the list of its sessions.
    is_open: Option<bool>,
    /// Where the button for its menu is.
    menu_at: Rc<Cell<Bounds<Pixels>>>,
}

pub struct Devices {
    state: Entity<AppState>,
    /// Whose they are.
    account: Option<String>,
    shown: Option<devices::Devices>,
    has_failed: bool,
    rows: HashMap<Which, RowState>,
    menu: Option<(Which, Entity<ActionsMenu>)>,
    refreshing: Task<()>,
}

impl Devices {
    pub fn new(state: Entity<AppState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, state, cx| {
            let now = state.read(cx).account.id.clone();
            if now != this.account {
                this.account = now;
                // What shows is of the account that was left.
                this.shown = None;
                this.has_failed = false;
                this.rows.clear();
                this.refreshing = this.refresh(cx);
                cx.notify();
            }
        })
        .detach();
        let mut page = Self {
            account: state.read(cx).account.id.clone(),
            state,
            shown: None,
            has_failed: false,
            rows: HashMap::new(),
            menu: None,
            refreshing: Task::ready(()),
        };
        page.refreshing = page.refresh(cx);
        page
    }

    /// Lists them now, and again every while.
    fn refresh(&self, cx: &mut Context<Self>) -> Task<()> {
        let runtime = self.state.read(cx).runtime.clone();
        cx.spawn(async move |this, cx| loop {
            let answer = runtime.spawn(account_devices::list()).await;
            let told = this.update(cx, |this, cx| this.listed(&answer.unwrap_or_default(), cx));
            if told.is_err() {
                return;
            }
            cx.background_executor().timer(REFRESH).await;
        })
    }

    fn listed(&mut self, answer: &Value, cx: &mut Context<Self>) {
        match devices::read(answer, Local::now().timestamp_millis()) {
            Ok(devices) => {
                self.has_failed = false;
                for desktop in &devices.desktops {
                    self.settle(desktop);
                }
                self.shown = Some(devices);
            }
            // What was read before stays.
            Err(_) => self.has_failed = true,
        }
        cx.notify();
    }

    /// Takes a question back that has lost its point.
    fn settle(&mut self, desktop: &Desktop) {
        let which = Which::Desktop(desktop.id.clone());
        let Some(row) = self.rows.get_mut(&which) else {
            return;
        };
        let asks_to_remove = matches!(row.mode, Mode::Confirm(Deed::Remove));
        if asks_to_remove && !desktop.actions().contains(&Action::Remove) {
            row.mode = Mode::View;
        }
    }

    fn row(&mut self, which: &Which) -> &mut RowState {
        self.rows.entry(which.clone()).or_default()
    }

    fn turn(&mut self, which: &Which, mode: Mode, cx: &mut Context<Self>) {
        self.row(which).mode = mode;
        cx.notify();
    }

    /// Does what the user asked for, and lists anew.
    fn run(&mut self, which: Which, deed: Deed, cx: &mut Context<Self>) {
        let row = self.row(&which);
        if row.is_busy {
            return;
        }
        row.is_busy = true;
        row.error = None;
        let runtime = self.state.read(cx).runtime.clone();
        let asked = runtime.spawn({
            let which = which.clone();
            async move {
                match (which, deed) {
                    (Which::Desktop(id), Deed::Rename(name)) => {
                        account_devices::rename(&id, &name).await
                    }
                    (Which::Desktop(id), Deed::SignOut) => {
                        account_devices::sign_out_device(&id).await
                    }
                    (Which::Desktop(id), Deed::Remove) => account_devices::hide(&id).await,
                    (Which::Browser(id), _) => account_devices::sign_out_browser(&id).await,
                    (Which::All, _) => account_devices::sign_out_all().await,
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let answer = asked.await.unwrap_or_default();
            let done = devices::accepted(&answer);
            let told = this.update(cx, |this, cx| {
                let row = this.row(&which);
                row.is_busy = false;
                match &done {
                    Ok(()) => row.mode = Mode::View,
                    Err(code) => row.error = Some(devices::failure(code).into()),
                }
                if which == Which::All && done.is_ok() {
                    this.state.update(cx, AppState::ask_who_is_signed_in);
                }
                cx.notify();
            });
            if told.is_err() {
                return;
            }
            let answer = runtime.spawn(account_devices::list()).await;
            let _ = this.update(cx, |this, cx| this.listed(&answer.unwrap_or_default(), cx));
        })
        .detach();
        cx.notify();
    }

    /// Lets the user type another name.
    fn start_rename(&mut self, desktop: &Desktop, window: &mut Window, cx: &mut Context<Self>) {
        let name = field::field(desktop.label.clone(), window, cx);
        name.update(cx, |field, cx| {
            field.set_value(desktop.name.clone().unwrap_or_default(), window, cx);
            field.focus(window, cx);
        });
        let which = Which::Desktop(desktop.id.clone());
        let typed = cx.subscribe_in(&name, window, {
            let which = which.clone();
            move |this, field, event, window, cx| match event {
                InputEvent::Change => {
                    let value = field.read(cx).value();
                    if let Some((end, _)) = value.char_indices().nth(LONGEST) {
                        let cut = value[..end].to_owned();
                        field.update(cx, |field, cx| field.set_value(cut, window, cx));
                    }
                }
                InputEvent::PressEnter { .. } => this.rename(&which, cx),
                _ => {}
            }
        });
        self.turn(&which, Mode::Rename(name, typed), cx);
    }

    fn rename(&mut self, which: &Which, cx: &mut Context<Self>) {
        let Mode::Rename(field, _) = &self.row(which).mode else {
            return;
        };
        let name = field.read(cx).value().trim().to_owned();
        let known = self.shown.iter().flat_map(|devices| &devices.desktops);
        let is_same = known.into_iter().any(|desktop| {
            *which == Which::Desktop(desktop.id.clone()) && desktop.name.as_deref() == Some(&*name)
        });
        if name.is_empty() || is_same {
            return self.turn(which, Mode::View, cx);
        }
        self.run(which.clone(), Deed::Rename(name), cx);
    }

    fn open_menu(
        &mut self,
        which: &Which,
        items: Vec<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, menu)) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let button = self.row(which).menu_at.get();
        let menu = cx.new(|cx| ActionsMenu::new(items, button, cx));
        cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.menu = None;
            cx.notify();
        })
        .detach();
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        self.menu = Some((which.clone(), menu));
        cx.notify();
    }

    /// What a row's menu has for a desktop.
    fn desktop_items(&self, desktop: &Desktop, cx: &mut Context<Self>) -> Vec<Item> {
        let this = cx.weak_entity();
        let items = desktop.actions().into_iter().map(|action| {
            let (this, desktop) = (this.clone(), desktop.clone());
            let name = match action {
                Action::Rename => "Rename",
                Action::SignOut if desktop.is_this => "Sign out of this device",
                Action::SignOut => "Sign this device out",
                Action::Remove => "Remove from list",
            };
            let run = move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    let which = Which::Desktop(desktop.id.clone());
                    match action {
                        Action::Rename => this.start_rename(&desktop, window, cx),
                        Action::SignOut if desktop.is_this => {
                            this.state.update(cx, |state, cx| state.sign_out(cx));
                        }
                        Action::SignOut => this.turn(&which, Mode::Confirm(Deed::SignOut), cx),
                        Action::Remove => this.turn(&which, Mode::Confirm(Deed::Remove), cx),
                    }
                });
            };
            Item {
                name,
                is_danger: action == Action::SignOut,
                run: Rc::new(run),
            }
        });
        items.collect()
    }

    /// The button that opens a row's menu.
    fn menu_button(
        &mut self,
        which: &Which,
        items: Vec<Item>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let at = self.row(which).menu_at.clone();
        let which = which.clone();
        let more = button("Actions", quiet(palette), 6.0, true, window, cx);
        more.py(px(3.0))
            .px(px(6.0))
            .child(icon(Icon::Ellipsis, 14.0))
            .child(
                canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
                    .absolute()
                    .inset(px(-1.0)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_menu(&which, items.clone(), window, cx);
            }))
            .into_any_element()
    }

    /// Asks whether to go on with what the user picked.
    fn confirm(
        &mut self,
        which: &Which,
        question: &'static str,
        deed: Deed,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_busy = self.row(which).is_busy;
        let danger = Tones::steady(Tones::danger().rest);
        let (agreed, cancelled) = (which.clone(), which.clone());
        let agree = small(button("Confirm", danger, 6.0, !is_busy, window, cx))
            .child(label(if is_busy { "Working…" } else { "Confirm" }))
            .when(!is_busy, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.run(agreed.clone(), deed.clone(), cx);
                }))
            });
        let cancel = small(button("Cancel", quiet(palette), 6.0, !is_busy, window, cx))
            .child(label("Cancel"))
            .when(!is_busy, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.turn(&cancelled, Mode::View, cx);
                }))
            });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .text_size(px(12.0))
                    .text_color(palette.low())
                    .child(label(question)),
            )
            .child(agree)
            .child(cancel)
            .into_any_element()
    }

    fn rename_form(
        &mut self,
        which: &Which,
        name: &Entity<InputState>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_busy = self.row(which).is_busy;
        let (saved, cancelled) = (which.clone(), which.clone());
        let save = small(button("Save", quiet(palette), 6.0, !is_busy, window, cx))
            .child(label("Save"))
            .when(!is_busy, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| this.rename(&saved, cx)))
            });
        let cancel = small(button("Cancel", quiet(palette), 6.0, true, window, cx))
            .child(label("Cancel"))
            .on_click(cx.listener(move |this, _, _, cx| this.turn(&cancelled, Mode::View, cx)));
        div()
            .flex()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(4.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(line(palette))
                    .bg(filled(palette))
                    .text_size(px(12.5))
                    .text_color(palette.high())
                    .child(field::show(name, palette, cx)),
            )
            .child(save)
            .child(cancel)
            .into_any_element()
    }

    fn desktop(
        &mut self,
        desktop: &Desktop,
        is_first: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let which = Which::Desktop(desktop.id.clone());
        let row = self.row(&which);
        let is_open = row.is_open.unwrap_or(desktop.is_this);
        let error = row.error.clone();
        let (renames, asks) = match &row.mode {
            Mode::View => (None, None),
            Mode::Rename(field, _) => (Some(field.clone()), None),
            Mode::Confirm(deed) => (None, Some(deed.clone())),
        };
        let items = self.desktop_items(desktop, cx);
        let end = match asks {
            Some(deed) => {
                let question = match deed {
                    Deed::Remove => "Remove?",
                    _ => "Sign out?",
                };
                Some(self.confirm(&which, question, deed, palette, window, cx))
            }
            None if renames.is_some() || items.is_empty() => None,
            None => Some(self.menu_button(&which, items, palette, window, cx)),
        };
        let name = match renames {
            Some(field) => self.rename_form(&which, &field, palette, window, cx),
            None => name_of(desktop, palette).into_any_element(),
        };
        let is_reached = !desktop.is_signed_out && !desktop.is_old;
        let sessions = if !is_reached {
            None
        } else if desktop.sessions.is_empty() {
            desktop.is_online.then(|| {
                about("No open sessions shared from this device.", palette).into_any_element()
            })
        } else {
            Some(self.sessions(&which, desktop, is_open, palette, window, cx))
        };
        entry(Icon::Monitor, is_first, palette)
            .when(desktop.is_signed_out, |row| row.opacity(0.6))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name)
                    .child(about(desktop.about.clone(), palette))
                    .children(desktop.is_old.then(|| {
                        about(
                            "Update this install to sign it out on its own; \"Sign out of all\" \
                             covers it.",
                            palette,
                        )
                    }))
                    .children(sessions)
                    .children(error.map(wrong)),
            )
            .children(end)
            .into_any_element()
    }

    /// The sessions that are open on a desktop, under how many there are.
    fn sessions(
        &mut self,
        which: &Which,
        desktop: &Desktop,
        is_open: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = desktop.sessions.len();
        let count = if count == 1 {
            "1 open session".to_owned()
        } else {
            format!("{count} open sessions")
        };
        let shown = if is_open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let which = which.clone();
        let head = ringed(
            pressable("sessions", count.clone()),
            "sessions",
            0.0,
            window,
            cx,
        )
        .gap(px(4.0))
        .text_size(px(11.5))
        .text_color(palette.low())
        .child(icon(shown, 12.0))
        .child(label(count))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.row(&which).is_open = Some(!is_open);
            cx.notify();
        }));
        let session = |session: &devices::OpenSession| {
            div()
                .flex()
                .justify_between()
                .gap(px(10.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .text_color(palette.high())
                        .child(label(session.title.clone()).cut()),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .text_color(palette.low())
                        .child(label(session.about.clone())),
                )
        };
        div()
            .mt(px(6.0))
            .child(div().flex().items_start().h(px(LINE)).child(head))
            .children(is_open.then(|| {
                div()
                    .mt(px(4.0))
                    .pl(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .children(desktop.sessions.iter().map(session))
            }))
            .into_any_element()
    }

    fn browser(
        &mut self,
        browser: &Browser,
        is_first: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let which = Which::Browser(browser.id.clone());
        let row = self.row(&which);
        let error = row.error.clone();
        let end = if matches!(row.mode, Mode::Confirm(_)) {
            self.confirm(&which, "Sign out?", Deed::SignOut, palette, window, cx)
        } else {
            let this = cx.weak_entity();
            let asked = which.clone();
            let sign_out = Item {
                name: "Sign out",
                is_danger: true,
                run: Rc::new(move |_, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.turn(&asked, Mode::Confirm(Deed::SignOut), cx);
                    });
                }),
            };
            self.menu_button(&which, vec![sign_out], palette, window, cx)
        };
        let part = |text: String, look: Look| (SharedString::from(text), look);
        let name = rich(vec![
            part(format!("{} ", browser.label), Look::default()),
            part(
                "(app.fleetify.dev)".to_owned(),
                Look {
                    color: Some(palette.low()),
                    weight: Some(FontWeight::NORMAL),
                    ..Look::default()
                },
            ),
        ]);
        entry(Icon::Globe, is_first, palette)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.high())
                            .child(name),
                    )
                    .child(about(browser.about.clone(), palette))
                    .children(error.map(wrong)),
            )
            .child(end)
            .into_any_element()
    }

    /// What is said and done about all of them at once.
    fn all(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let row = self.row(&Which::All);
        let error = row.error.clone();
        let end = if matches!(row.mode, Mode::Confirm(_)) {
            let question = "Sign out everywhere, this device included?";
            self.confirm(&Which::All, question, Deed::SignOut, palette, window, cx)
        } else {
            const NAME: &str = "Sign out of all";
            let danger = Tones::steady(Tones::danger().rest);
            small(button(NAME, danger, 6.0, true, window, cx))
                .child(label(NAME))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.turn(&Which::All, Mode::Confirm(Deed::SignOut), cx);
                }))
                .into_any_element()
        };
        let said = div()
            .flex_1()
            .min_w_0()
            .text_size(px(11.5))
            .text_color(palette.dim())
            .child(paragraph(
                "A Fleetify account is for one person. Don't recognise something? Sign it out.",
            ));
        let line = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .mb(px(22.0))
            .child(said)
            .child(end);
        div().child(line).children(
            error.map(|error| wrong(error).flex().justify_end().mt(px(-14.0)).mb(px(22.0))),
        )
    }
}

/// What a row of the list is in: its icon, and then its own.
fn entry(shown: Icon, is_first: bool, palette: Palette) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(10.0))
        .py(px(12.0))
        .px(px(14.0))
        .when(!is_first, |row| {
            row.border_t_1().border_color(line(palette))
        })
        .child(
            div()
                .flex_none()
                .mt(px(2.0))
                .text_color(palette.low())
                .child(icon(shown, 15.0)),
        )
}

/// What is said under a row's name.
fn about(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .mt(px(3.0))
        .text_size(px(11.5))
        .text_color(palette.low())
        .child(paragraph(text).in_room_of(ROOM))
}

fn wrong(why: SharedString) -> Div {
    div()
        .mt(px(6.0))
        .text_size(px(11.5))
        .text_color(gpui::rgb(RED))
        .child(paragraph(why))
}

/// A desktop's name, and what there is to know about it at a glance.
fn name_of(desktop: &Desktop, palette: Palette) -> Div {
    let badge = |text: &'static str| {
        div()
            .flex()
            .py(px(1.0))
            .px(px(6.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(strong_line(palette))
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.low())
            .child(label(text).spacing(0.04))
    };
    let (presence, color) = if desktop.is_online {
        ("Online", gpui::rgb(GREEN).into())
    } else {
        ("Offline", palette.dim())
    };
    // Drawn: which font has the characters, and how large, is the system's.
    let dot = div()
        .flex_none()
        .mt(px(1.0))
        .ml(px(1.0))
        .mr(px(3.8))
        .size(px(5.0))
        .rounded_full()
        .map(|dot| {
            if desktop.is_online {
                dot.bg(color)
            } else {
                dot.border_1().border_color(color)
            }
        });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(7.0))
        .child(
            div()
                .flex()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(label(desktop.label.clone())),
        )
        .children(desktop.is_this.then(|| badge("This device")))
        .children(desktop.is_signed_out.then(|| badge("Signed out")))
        .children(desktop.is_old.then(|| badge("Old version")))
        .children((!desktop.is_signed_out).then(|| {
            div()
                .flex()
                .items_center()
                .text_size(px(11.5))
                .text_color(color)
                .child(dot)
                .child(label(presence))
        }))
}

/// The card around the list, which is filled here and not elsewhere.
fn list_card(palette: Palette) -> Div {
    div()
        .mb(px(10.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
}

impl Render for Devices {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let Some(shown) = self.shown.clone() else {
            let said = if self.has_failed {
                "Couldn't load your devices."
            } else {
                "Loading your devices…"
            };
            return list_card(palette)
                .flex()
                .py(px(12.0))
                .px(px(14.0))
                .text_size(px(12.5))
                .text_color(palette.low())
                .child(label(said));
        };
        let mut list = list_card(palette);
        for (nth, desktop) in shown.desktops.iter().enumerate() {
            let row = window.with_id(("desktop", nth), |window| {
                self.desktop(desktop, nth == 0, palette, window, cx)
            });
            list = list.child(div().id(("desktop", nth)).child(row));
        }
        for (nth, browser) in shown.browsers.iter().enumerate() {
            let is_first = shown.desktops.is_empty() && nth == 0;
            let row = window.with_id(("browser", nth), |window| {
                self.browser(browser, is_first, palette, window, cx)
            });
            list = list.child(div().id(("browser", nth)).child(row));
        }
        div().child(list).child(self.all(palette, window, cx))
    }
}

/// Something to do, in a row's menu.
#[derive(Clone)]
struct Item {
    name: &'static str,
    is_danger: bool,
    run: Run,
}

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// The menu under a row's button.
struct ActionsMenu {
    items: Vec<(Item, FocusHandle)>,
    button: Bounds<Pixels>,
}

impl ActionsMenu {
    fn new(items: Vec<Item>, button: Bounds<Pixels>, cx: &mut Context<Self>) -> Self {
        let items = items.into_iter();
        Self {
            items: items
                .map(|item| (item, cx.focus_handle().tab_stop(true)))
                .collect(),
            button,
        }
    }

    /// Up and down go round.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.items.len();
        let at = self
            .items
            .iter()
            .position(|(_, focus)| focus.is_focused(window));
        let to = match (&*event.keystroke.key, at) {
            ("down", at) => at.map_or(0, |at| (at + 1) % count),
            ("up", at) => at.map_or(count - 1, |at| (at + count - 1) % count),
            _ => return,
        };
        cx.stop_propagation();
        self.items[to].1.focus(window, cx);
        cx.notify();
    }
}

impl EventEmitter<DismissEvent> for ActionsMenu {}

impl Focusable for ActionsMenu {
    /// The first of its items.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.items
            .first()
            .map_or_else(|| cx.focus_handle(), |(_, focus)| focus.clone())
    }
}

impl Render for ActionsMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let button = self.button;
        let washed = palette.fg(0.06);
        let items = self.items.iter().map(|(item, focus)| {
            let run = item.run.clone();
            pressable(item.name, item.name)
                .track_focus(focus)
                .w_full()
                .py(px(7.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .text_size(px(12.5))
                .text_color(if item.is_danger {
                    gpui::rgb(RED).into()
                } else {
                    palette.high()
                })
                .when(focus.is_focused(window), |row| row.bg(washed))
                .hover(|style| style.bg(washed))
                .relative()
                .child(label(item.name))
                .children(own_ring(is_ringed(focus, window, cx), 6.0, 0.0))
                .on_click(cx.listener(move |_, _, window, cx| {
                    cx.emit(DismissEvent);
                    // After the menu gave the keyboard back.
                    let run = run.clone();
                    window.defer(cx, move |window, cx| run(window, cx));
                }))
        });
        let items: Vec<_> = items.collect();
        div()
            .id("actions")
            .occlude()
            .absolute()
            .top(button.bottom() + px(4.0))
            .right(relative(
                1.0 - button.right() / window.viewport_size().width,
            ))
            .min_w(px(190.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(filled(palette))
            .shadow(vec![cast(
                gpui::black().opacity(0.25),
                [0.0, 8.0],
                24.0,
                0.0,
            )])
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(move |_, event: &gpui::MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !button.contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(items)
    }
}
