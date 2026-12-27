//! Dictation: the button at the end of the row listens, and what was said goes
//! into the field.

use std::time::Duration;

use fleetify_desktop::voice::capture::{self, RecordingState, VoiceDevice};
use fleetify_desktop::voice::transcribe_bytes;
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::dictation::{heard, is_ready, put_in, CANT_LISTEN};
use fleetify_viewmodel::settings::voice::Engine;
use gpui::{
    anchored, deferred, div, fill, point, prelude::*, px, rgba, size, Anchor, Animation,
    AnimationExt as _, AnyElement, App, Bounds, Context, Div, Entity, FontWeight, Hsla,
    MouseButton, Role, SharedString, Stateful, Task, Window,
};
use gpui_base::motion::transition;

use super::menus::{rising, Menu, PRIMARY};
use super::presence::{Place, EASE_IN_OUT};
use super::{noted, Composer, Open};
use crate::assets::Icon;
use crate::settings::VoiceModels;
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, is_ringed, own_focus, pressable, soft_ring};
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::text::{label, lettered, paragraph};
use crate::ui::tooltip::titled;

/// How long it says why it didn't work.
const SAYS_WHY: Duration = Duration::from_secs(8);
const FADES: Duration = Duration::from_millis(150);
const ARROW: &str = "mic-arrow";

#[derive(Default)]
enum Stage {
    #[default]
    Rests,
    /// The microphone is being opened.
    Opens(#[expect(dead_code, reason = "it runs for as long as it is kept")] Task<()>),
    /// It is closed when this goes, also with the whole composer.
    Listens(RecordingState),
    /// What was said is being written down.
    Writes(#[expect(dead_code, reason = "it runs for as long as it is kept")] Task<()>),
}

pub(super) struct Dictation {
    stage: Stage,
    /// Whether what is said could be written down.
    is_ready: bool,
    /// The engine that this was looked up for.
    engine: Option<Engine>,
    /// Why it didn't work, until that is forgotten.
    failed: Option<(SharedString, Task<()>)>,
    microphones: Vec<VoiceDevice>,
    reads: Task<()>,
    wave: Entity<Wave>,
    place: Place,
}

/// What the button is while it has to do with dictation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mic {
    Rests,
    Listens,
    Writes,
}

impl Dictation {
    pub fn new(cx: &mut Context<Composer>) -> Self {
        let place = Place::default();
        Self {
            stage: Stage::default(),
            is_ready: false,
            engine: None,
            failed: None,
            microphones: Vec::new(),
            reads: Task::ready(()),
            wave: cx.new(|_| Wave {
                place: place.clone(),
                moves: false,
            }),
            place,
        }
    }

    /// What moves while it listens, to lay over the composer.
    pub fn wave(&self) -> Entity<Wave> {
        self.wave.clone()
    }

    /// The microphone's button takes the place of the one that sends while a
    /// dictation runs, and while there is nothing to send if `can_start`.
    pub fn mic(&self, can_start: bool) -> Option<Mic> {
        match self.stage {
            Stage::Listens(_) => Some(Mic::Listens),
            Stage::Writes(_) => Some(Mic::Writes),
            Stage::Rests | Stage::Opens(_) => (can_start && self.is_ready).then_some(Mic::Rests),
        }
    }

    /// What the button says of itself.
    pub fn title(&self, mic: Mic) -> SharedString {
        match (mic, &self.failed) {
            (Mic::Listens, _) => "Stop and insert what you said".into(),
            (Mic::Writes, _) => "Transcribing…".into(),
            (Mic::Rests, Some((why, _))) => why.clone(),
            (Mic::Rests, None) => "Dictate: click to start, again to insert".into(),
        }
    }

    /// Where the wave goes.
    pub fn waves(&self) -> AnyElement {
        self.place.keep(WAVE).into_any_element()
    }
}

impl Mic {
    pub fn name(self) -> &'static str {
        match self {
            Self::Rests => "Dictate",
            Self::Listens => "Stop dictating",
            Self::Writes => "Transcribing",
        }
    }
}

impl Composer {
    /// Whether the user dictates, or waits for what they said.
    pub fn is_dictating(&self) -> bool {
        !matches!(self.dictation.stage, Stage::Rests)
    }

    /// Finds out whether dictation could work. The models on this computer are
    /// looked for when `again` or when the engine that needs them was picked.
    pub(super) fn look_at_voice(&mut self, again: bool, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let (prefs, models) = (state.remembered.get().voice, state.voice.clone());
        let is_new = self.dictation.engine.replace(prefs.engine) != Some(prefs.engine);
        if prefs.engine == Engine::Local && (is_new || again) {
            models.update(cx, VoiceModels::read);
        }
        let ready = is_ready(&prefs, models.read(cx).models.as_ref());
        if self.dictation.is_ready != ready {
            self.dictation.is_ready = ready;
            cx.notify();
        }
    }

    /// The button was pressed: starts to listen, or writes down what was said.
    pub(super) fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dictation.stage = match std::mem::take(&mut self.dictation.stage) {
            Stage::Rests => Stage::Opens(self.listen(window, cx)),
            Stage::Listens(recording) => Stage::Writes(self.write_down(recording, window, cx)),
            busy => busy,
        };
        let listens = matches!(self.dictation.stage, Stage::Listens(_));
        self.dictation
            .wave
            .update(cx, |wave, cx| wave.set_moves(listens, cx));
        cx.notify();
    }

    fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        self.dictation.failed = None;
        let state = self.state.read(cx);
        let microphone = state.remembered.get().voice.microphone;
        // It waits for the system to open it.
        let opened = state
            .runtime
            .spawn_blocking(move || capture::start(microphone.as_deref()));
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |this, cx| {
                this.dictation.stage = match opened {
                    Ok(Ok(recording)) => {
                        this.dictation
                            .wave
                            .update(cx, |wave, cx| wave.set_moves(true, cx));
                        Stage::Listens(recording)
                    }
                    failed => {
                        if let Ok(Err(why)) = failed {
                            tracing::warn!(target: "voice", why, "the microphone didn't open");
                        }
                        this.say_why(CANT_LISTEN, cx);
                        Stage::Rests
                    }
                };
                cx.notify();
            });
        })
    }

    fn write_down(
        &mut self,
        recording: RecordingState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let state = self.state.read(cx);
        let prefs = state.remembered.get().voice;
        let runtime = state.runtime.clone();
        let ended = runtime.spawn_blocking(move || capture::stop_and_encode(recording));
        let written = runtime.spawn(async move {
            let said = ended.await.unwrap_or_default();
            let engine = prefs.engine.id().to_owned();
            transcribe_bytes(said, engine, prefs.language, prefs.model, prefs.prompt).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = written.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                this.dictation.stage = Stage::Rests;
                match heard(&answer) {
                    Ok(Some(words)) => this.put_in_heard(words, window, cx),
                    Ok(None) => {}
                    Err(why) => this.say_why(why, cx),
                }
                cx.notify();
            });
        })
    }

    fn put_in_heard(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.field.read(cx).selected_range().start;
        let (text, caret) = put_in(&self.text, caret, words);
        self.set_text_at(&text, caret, window, cx);
        let state = self.state.read(cx);
        let is_covered = state.settings.is_some() || state.overlays.read(cx).is_busy();
        // The keyboard stays with what the user went on to.
        if !is_covered && !self.is_locked() {
            self.focus(window, cx);
        }
    }

    fn say_why(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        let forgets = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAYS_WHY).await;
            let _ = this.update(cx, |this, cx| this.forget_why(cx));
        });
        self.dictation.failed = Some((why.into(), forgets));
    }

    fn forget_why(&mut self, cx: &mut Context<Self>) {
        self.dictation.failed = None;
        cx.notify();
    }
}

/// The menu of microphones, and the arrow that opens it.
impl Composer {
    /// How wide the arrow is now. It comes when the pointer or the keyboard is
    /// on the button.
    pub(super) fn arrow_width(
        &self,
        can_start: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> f32 {
        const WIDTH: f32 = 14.0;
        let is_there = matches!(
            self.dictation.mic(can_start),
            Some(Mic::Rests | Mic::Writes)
        );
        let is_near = mic_hover(window, cx).is_on(cx)
            || has_keyboard(PRIMARY, window, cx)
            || has_keyboard(ARROW, window, cx);
        let shows = is_there && (self.picks_microphone() || is_near);
        let wide = if shows { WIDTH } else { 0.0 };
        let comes = over(Duration::from_millis(180), easing::GLIDE);
        let width = transition("arrow-width", wide, comes, window, cx);
        // Without a dictation to start it is gone at once.
        if is_there {
            width
        } else {
            0.0
        }
    }

    fn picks_microphone(&self) -> bool {
        matches!(self.open, Some(Open::Menu(Menu::Microphones)))
    }

    /// Puts the arrow after the button, and what belongs to them over both.
    pub(super) fn with_microphones(
        &self,
        button: impl IntoElement,
        arrow: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_open = self.picks_microphone();
        let hover = mic_hover(window, cx);
        let menu = is_open.then(|| self.microphones(palette, window, cx));
        let failed = self.dictation.failed.as_ref().filter(|_| !is_open);
        let failed = failed.map(|(why, _)| bubble(why.clone(), palette, cx));
        let arrow = (arrow > 0.0).then(|| self.arrow(arrow, palette, window, cx));
        div()
            .id("dictation")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .ml(px(4.0))
            .on_hover(hover.listen())
            .child(button)
            .children(arrow)
            .children(menu)
            .children(failed)
    }

    fn arrow(
        &self,
        width: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const TITLE: &str = "Choose input device";
        let is_open = self.picks_microphone();
        window.with_id(ARROW, |window| {
            let hover = Hover::of("hover", window, cx);
            let is_on = hover.is_on(cx);
            let color = if is_on { palette.high() } else { palette.dim() };
            let color = faded("color", color, FADES, window, cx);
            let turned = if is_open { 180.0 } else { 0.0 };
            let turned = transition("turned", turned, over(FADES, easing::EASE), window, cx);
            let arrow = titled(pressable(ARROW, TITLE), TITLE);
            soft_ring(arrow, 5.0, palette, window, cx)
                .flex_none()
                .justify_center()
                .overflow_hidden()
                .w(px(width))
                .h(px(28.0))
                .opacity(width / 14.0)
                .text_color(color)
                .on_hover(hover.listen())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_menu(Menu::Microphones, cx);
                    this.look_for_microphones(cx);
                }))
                .children(is_open.then(|| noted(&self.opener)))
                .child(icon(Icon::ChevronDown, 9.0).stroke(2.25).turned(turned))
        })
    }

    fn look_for_microphones(&mut self, cx: &mut Context<Self>) {
        let runtime = &self.state.read(cx).runtime;
        let listed = runtime.spawn_blocking(capture::list_devices);
        self.dictation.reads = cx.spawn(async move |this, cx| {
            let listed = listed.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                let remembered = &this.state.read(cx).remembered;
                let picked = remembered.get().voice.microphone;
                let is_gone =
                    picked.is_some_and(|picked| listed.iter().all(|one| one.id != picked));
                // The system's own is what is used in its place.
                if is_gone && !listed.is_empty() {
                    remembered.update(|kept| kept.voice.microphone = None);
                }
                this.dictation.microphones = listed;
                cx.notify();
            });
        });
    }

    fn microphones(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        /// What stays free over the menu, and what is under it.
        const REST: f32 = 120.0;
        let picked = self.state.read(cx).remembered.get().voice.microphone;
        let listed = &self.dictation.microphones;
        let default = listed.iter().find(|one| one.is_default);
        let own = microphone("System Default", picked.is_none(), palette)
            .when_some(default, |own, default| {
                let color = if picked.is_none() {
                    palette.high()
                } else {
                    palette.dim()
                };
                let name = label(format!("\u{a0}· {}", default.name)).cut();
                own.child(div().flex().min_w_0().text_color(color).child(name))
            })
            .on_click(cx.listener(|this, _, _, cx| this.pick_microphone(None, cx)));
        let none = listed.is_empty().then(|| {
            div()
                .px(px(10.0))
                .py(px(8.0))
                .text_size(px(sizes::S11_5))
                .text_color(palette.dim())
                .child(label("No input devices found."))
        });
        let others = listed
            .iter()
            .map(|one| {
                let is_picked = picked.as_ref() == Some(&one.id);
                let id = one.id.clone();
                microphone(one.name.clone(), is_picked, palette).on_click(
                    cx.listener(move |this, _, _, cx| this.pick_microphone(Some(id.clone()), cx)),
                )
            })
            .collect::<Vec<_>>();
        let title = div()
            .flex_none()
            .pt(px(6.0))
            .px(px(9.0))
            .pb(px(5.0))
            .text_size(px(sizes::S11))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.dim())
            .child(label("Input device"));
        let menu = self
            .menu("microphones", palette, cx)
            .right_0()
            .flex()
            .flex_col()
            // A sound system can list dozens.
            .max_h(window.viewport_size().height - px(REST))
            .overflow_y_scroll()
            .child(title)
            .child(own)
            .children(none)
            .children(others);
        rising(menu, palette)
    }

    fn pick_microphone(&mut self, picked: Option<String>, cx: &mut Context<Self>) {
        let remembered = &self.state.read(cx).remembered;
        remembered.update(|kept| kept.voice.microphone = picked);
        self.close_menu(cx);
    }
}

/// Whether the pointer is on the button or its arrow.
fn mic_hover(window: &mut Window, cx: &mut App) -> Hover {
    Hover::of("mic", window, cx)
}

/// Whether the control in the element `id` was reached from the keyboard.
fn has_keyboard(id: &'static str, window: &mut Window, cx: &mut App) -> bool {
    window.with_id(id, |window| {
        let focus = own_focus("focus", window, cx);
        is_ringed(&focus, window, cx)
    })
}

/// A row of the menu.
fn microphone(name: impl Into<SharedString>, is_picked: bool, palette: Palette) -> Stateful<Div> {
    let name = name.into();
    let mark = is_picked.then(|| icon(Icon::Check, 11.0).stroke(2.5));
    let (color, weight) = if is_picked {
        (palette.high(), FontWeight::MEDIUM)
    } else {
        (palette.med(), FontWeight::NORMAL)
    };
    pressable(name.clone(), name.clone())
        .flex_none()
        .w_full()
        .min_h(px(30.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .text_size(px(sizes::S12_5))
        .font_weight(weight)
        .text_color(color)
        .hover(|row| row.bg(palette.fg(0.06)).text_color(palette.high()))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(
            div()
                .flex_none()
                .w(px(11.0))
                .mr(px(9.0))
                .text_color(palette.high())
                .children(mark),
        )
        .child(div().flex().min_w_0().child(label(name).cut()))
}

/// Why it didn't work, over the button.
fn bubble(why: SharedString, palette: Palette, cx: &mut Context<Composer>) -> AnyElement {
    const WIDTH: f32 = 280.0;
    const COMES: Duration = Duration::from_millis(140);
    /// How far it stays from the window's edge.
    const MARGIN: f32 = 8.0;
    let shadow = cast(gpui::black().opacity(0.42), [0.0, -8.0], 28.0, 0.0);
    let bubble = titled(div().id("dictation-failed"), "Dismiss")
        .role(Role::Alert)
        .relative()
        .occlude()
        .w(px(WIDTH))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(rgba(0xfa_cc_15_59))
        .bg(hsla(palette.theme.color.surface.popover))
        .shadow(vec![shadow])
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(cx.listener(|this, _, _, cx| this.forget_why(cx)));
    let comes = Animation::new(COMES).with_easing(curve(easing::EASE_OUT));
    let bubble = lettered(bubble, palette)
        .text_size(px(sizes::S11_5))
        .line_height(gpui::relative(1.45))
        .text_color(palette.high())
        .child(paragraph(why).within(px(WIDTH - 22.0)))
        .with_animation("in", comes, |bubble, time| {
            bubble.opacity(time).top(px(4.0 * (1.0 - time)))
        });
    let bubble = anchored()
        .anchor(Anchor::BottomLeft)
        .snap_to_window_with_margin(px(MARGIN))
        .child(bubble);
    // The button is at the window's end when that is narrow.
    div()
        .absolute()
        .left_0()
        .top(px(-6.0))
        .child(deferred(bubble))
        .into_any_element()
}

/// How wide the wave is, and how high it gets.
const WAVE: gpui::Size<f32> = gpui::Size {
    width: 14.0,
    height: 14.0,
};

/// Four bars that go up and down while it listens. They go over the composer
/// for the same reason as its [`Mark`](super::presence::Mark).
pub struct Wave {
    place: Place,
    moves: bool,
}

impl Wave {
    fn set_moves(&mut self, moves: bool, cx: &mut Context<Self>) {
        if self.moves != moves {
            self.moves = moves;
            cx.notify();
        }
    }
}

impl Render for Wave {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        const PERIOD: f32 = 0.8;
        const DELAY: f32 = 0.12;
        const LOW: f32 = 3.0;
        const HIGH: f32 = 12.0;
        const WIDE: f32 = 2.0;
        if !self.moves {
            return div().into_any_element();
        }
        let place = self.place.clone();
        let along = curve(EASE_IN_OUT);
        let moves = Animation::new(Duration::from_secs_f32(PERIOD))
            .repeat()
            .with_max_fps(60.0);
        div()
            .absolute()
            .with_animation("wave", moves, move |over, time| {
                let heights = [0.0, 1.0, 2.0, 3.0].map(|nth| {
                    let time = (time - nth * DELAY / PERIOD).rem_euclid(1.0);
                    let way = if time < 0.5 { time } else { 1.0 - time };
                    LOW + (HIGH - LOW) * along(way * 2.0)
                });
                over.child(place.draw(move |bounds, color: Hsla, window, _| {
                    for (nth, height) in heights.into_iter().enumerate() {
                        let left = bounds.left() + px(nth as f32 * 2.0 * WIDE);
                        let top = bounds.center().y - px(height / 2.0);
                        let bar = Bounds {
                            origin: point(left, top),
                            size: size(px(WIDE), px(height)),
                        };
                        window.paint_quad(fill(bar, color).corner_radii(px(1.0)));
                    }
                }))
            })
            .into_any_element()
    }
}
