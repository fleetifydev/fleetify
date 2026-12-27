//! What can be done with a card without opening it (`.fr-menu` in
//! `fleet/fleet-roots.tsx`).

use std::future::Future;
use std::rc::{Rc, Weak};
use std::time::Duration;

use fleetify_client::protocol::Session;
use fleetify_viewmodel::fleet::unfold::EASE;
use fleetify_viewmodel::sessions::CommandError;
use gpui::{
    canvas, div, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, ClipboardItem,
    Context, DismissEvent, DispatchPhase, Div, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Pixels, Point, ScrollEvent, SharedString, Stateful, Window,
};

use super::colored;
use super::dive::Inside;
use super::scene::Scene;
use super::RED;
use crate::assets::{mono, Icon};
use crate::settings::parts::filled;
use crate::shell::Cancel;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::icon::icon;
use crate::ui::text::label;

const COMES_IN: Duration = Duration::from_millis(140);
const WIDTH: f32 = 210.0;
/// The room that is kept for it at the right of the map and at its bottom,
/// where Fleet's composer is.
const ROOM: (f32, f32) = (220.0, 130.0 + 260.0);

pub struct CardMenu {
    scene: Entity<Scene>,
    id: String,
    at: Point<Pixels>,
    /// Whether it grows up and to the left from there.
    up: bool,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for CardMenu {}

impl Focusable for CardMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens the menu of a session's card, `at` a point of the window.
pub fn open(
    scene: &Entity<Scene>,
    id: String,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    open_as(scene, id, (at, false), window, cx);
}

/// The same from a button on the composer, over which it grows from `at`.
pub fn open_up(
    scene: &Entity<Scene>,
    id: String,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    open_as(scene, id, (at, true), window, cx);
}

fn open_as(
    scene: &Entity<Scene>,
    id: String,
    (at, up): (Point<Pixels>, bool),
    window: &mut Window,
    cx: &mut App,
) {
    let menu = cx.new(|cx| {
        cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                cx.emit(DismissEvent);
            }
        })
        .detach();
        CardMenu {
            scene: scene.clone(),
            id,
            at,
            up,
            focus: cx.focus_handle(),
        }
    });
    let overlays = scene.read(cx).state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
}

/// Something that was asked for a session didn't work.
pub struct Failed {
    pub what: &'static str,
    pub why: String,
}

impl EventEmitter<Failed> for Scene {}

impl Scene {
    /// Does something with a session, and says how it went. What it returns
    /// can be upgraded until then.
    pub(super) fn carry_out<T: Send + 'static>(
        &self,
        name: &'static str,
        does: impl Future<Output = Result<T, CommandError>> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Weak<()> {
        let outcome = self.state.read(cx).runtime.spawn(does);
        let runs = Rc::new(());
        let is_running = Rc::downgrade(&runs);
        cx.spawn(async move |this, cx| {
            let _runs = runs;
            let outcome = outcome.await;
            let _ = this.update(cx, |this, cx| match outcome {
                Ok(Ok(_)) => this.say(format!("{name}: done"), cx),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "couldn't {name} a session");
                    this.failed(name, error.to_string(), cx);
                }
                Err(error) => {
                    tracing::error!(%error, "a command ended");
                    this.failed(name, "It ended before it was done.".to_owned(), cx);
                }
            });
        })
        .detach();
        is_running
    }

    fn failed(&mut self, what: &'static str, why: String, cx: &mut Context<Self>) {
        self.say(format!("{what} did not work"), cx);
        cx.emit(Failed { what, why });
    }

    pub(super) fn copy(&mut self, name: &str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.say(format!("{name} copied"), cx);
    }
}

fn line(palette: Palette) -> Div {
    div()
        .h(px(1.0))
        .my(px(4.0))
        .mx(px(6.0))
        .bg(hsla(palette.theme.color.border.subtle))
}

/// A row: its icon, what it does and the key that does the same.
struct Row {
    icon: AnyElement,
    name: &'static str,
    key: Option<&'static str>,
}

impl Row {
    fn new(sign: Icon, size: f32, name: &'static str) -> Self {
        Self {
            icon: icon(sign, size).into_any_element(),
            name,
            key: None,
        }
    }

    fn key(self, key: &'static str) -> Self {
        Self {
            key: Some(key),
            ..self
        }
    }
}

impl CardMenu {
    /// A row that closes the menu and does something with the session.
    fn row(
        &self,
        row: Row,
        palette: Palette,
        does: impl Fn(&mut Scene, &Session, &mut Window, &mut Context<Scene>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const GROUP: &str = "row";
        let is_danger = row.name == "Stop";
        let (high, sign) = if is_danger {
            (colored(RED), colored(RED))
        } else {
            (palette.high(), palette.dim())
        };
        let key = row.key.map(|key| {
            div()
                .ml_auto()
                .font_family(mono(cx))
                .text_size(px(10.5))
                .text_color(palette.ghost())
                .child(label(key))
        });
        div()
            .id(row.name)
            .group(GROUP)
            .flex()
            .items_center()
            .h(px(28.0))
            .px(px(9.0))
            .gap(px(9.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .text_color(palette.med())
            .hover(|style| style.bg(filled(palette)).text_color(high))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.emit(DismissEvent);
                this.scene.update(cx, |scene, cx| {
                    if let Some(session) = scene.stage.session(&this.id).cloned() {
                        does(scene, &session, window, cx);
                    }
                });
            }))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .group_hover(GROUP, |style| style.text_color(sign))
                    .child(row.icon),
            )
            .child(label(row.name))
            .children(key)
    }

    fn rows(&self, session: &Session, palette: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let scene = self.scene.read(cx);
        let (is_open, is_working) = (scene.stage.is_open(&self.id), scene.stage.works(&self.id));
        let turn = if is_open {
            Row::new(Icon::ChevronsDownUp, 13.0, "Close card")
        } else {
            Row::new(Icon::ChevronsUpDown, 13.0, "Open card")
        };
        let mut rows = vec![
            self.row(
                turn.key("Space"),
                palette,
                |scene, session, window, cx| scene.toggle(&session.id, window, cx),
                cx,
            )
            .into_any_element(),
            self.row(
                Row::new(Icon::ExternalLink, 13.0, "Open the full chat").key("↵"),
                palette,
                |scene, session, window, cx| {
                    scene.dive(Inside::Agent(session.id.clone()), window, cx);
                },
                cx,
            )
            .into_any_element(),
            line(palette).into_any_element(),
        ];
        if is_working {
            let stop = Row {
                // `<Square size={10} fill="currentColor" />`
                icon: div()
                    .m(px(1.0))
                    .size(px(8.0))
                    .rounded(px(1.25))
                    .bg(palette.dim())
                    .into_any_element(),
                name: "Stop",
                key: None,
            };
            let stop = self.row(
                stop,
                palette,
                |scene, session, _, cx| {
                    let stops = scene.state.read(cx).vm.stop(&session.id);
                    scene.carry_out("Stop", stops, cx);
                },
                cx,
            );
            rows.push(stop.into_any_element());
        }
        let restart = self.row(
            Row::new(Icon::RotateCcw, 12.0, "Restart"),
            palette,
            |scene, session, _, cx| {
                let restarts = scene.state.read(cx).vm.restart(&session.id);
                scene.carry_out("Restart", restarts, cx);
            },
            cx,
        );
        let fork = self.row(
            Row::new(Icon::GitFork, 12.0, "Fork"),
            palette,
            |scene, session, _, cx| {
                let forks = scene.state.read(cx).vm.fork(&session.id);
                scene.carry_out("Fork", forks, cx);
            },
            cx,
        );
        let (name, pins) = if session.pinned {
            ("Unpin", false)
        } else {
            ("Pin", true)
        };
        let pin = self.row(
            Row::new(Icon::Pin, 12.0, name),
            palette,
            move |scene, session, _, cx| {
                let does = scene.state.read(cx).vm.pin(&session.id, pins);
                scene.carry_out(name, does, cx);
            },
            cx,
        );
        rows.extend([restart, fork, pin].map(Stateful::into_any_element));
        rows.push(line(palette).into_any_element());
        let copies = [
            ("Copy branch", "Branch", branch(session)),
            ("Copy folder path", "Path", folder(session)),
        ];
        for (name, what, text) in copies {
            let Some(text) = text else { continue };
            let copy = self.row(
                Row::new(Icon::Copy, 13.0, name),
                palette,
                move |scene, _, _, cx| scene.copy(what, text.clone(), cx),
                cx,
            );
            rows.push(copy.into_any_element());
        }
        rows
    }
}

pub(super) fn branch(session: &Session) -> Option<String> {
    let branch = session.worktree_branch.clone();
    branch.filter(|branch| !branch.is_empty())
}

pub(super) fn folder(session: &Session) -> Option<String> {
    let folder = session.worktree_path.as_ref();
    let folder = folder.unwrap_or(&session.project_path);
    (!folder.is_empty()).then(|| folder.clone())
}

impl Render for CardMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let scene = self.scene.read(cx);
        let (origin, field) = scene.view();
        let title: SharedString = scene.title_of(&self.id);
        let session = scene.stage.session(&self.id).cloned();
        let rows = session.map(|session| self.rows(&session, palette, cx));
        let most = |length: f64, room: f32| px((length as f32 - room).max(0.0));
        let left = (self.at.x - origin.x).min(most(field.w, ROOM.0));
        let top = (self.at.y - origin.y).min(most(field.h, ROOM.1));
        let menu = cx.entity().downgrade();
        // It is over a place of the map, which the wheel moves.
        let scrolled = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = menu.update(cx, |_, cx| cx.emit(DismissEvent));
                    }
                });
            },
        );
        let border = &palette.theme.color.border;
        let shadow = cast(gpui::black().opacity(0.7), [0.0, 16.0], 40.0, -16.0);
        let content = div()
            .id("card-menu")
            .absolute()
            .map(|menu| {
                if self.up {
                    let page = window.viewport_size();
                    menu.right(page.width - self.at.x)
                        .bottom(page.height - self.at.y)
                } else {
                    menu.left(origin.x + left).top(origin.y + top)
                }
            })
            .occlude()
            .track_focus(&self.focus)
            .min_w(px(WIDTH))
            .p(px(5.0))
            .rounded(px(11.0))
            .border(px(1.0))
            .border_color(hsla(border.strong))
            .bg(hsla(palette.theme.color.surface.sidebar))
            .shadow(vec![shadow])
            .text_size(px(13.0))
            .line_height(px(19.5))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .child(
                div()
                    .flex()
                    .max_w(px(240.0))
                    .pt(px(5.0))
                    .px(px(9.0))
                    .pb(px(6.0))
                    .text_size(px(11.0))
                    .line_height(px(16.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.dim())
                    .child(label(title).cut()),
            )
            .children(rows.into_iter().flatten())
            .child(scrolled.absolute().size_0());
        let coming = Animation::new(COMES_IN).with_easing(curve(EASE));
        div().absolute().inset_0().child(content).with_animation(
            "card-menu-in",
            coming,
            |menu, time| menu.opacity(time),
        )
    }
}
