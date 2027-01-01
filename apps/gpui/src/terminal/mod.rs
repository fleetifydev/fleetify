//! A terminal. While it has the keyboard every key is its own, Escape and Tab
//! among them.

mod dialog;
mod input;
mod paint;

use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_content::terminal::{caret, Button, Frame, Held, Place, Press, Reach, Size, Theme};
use fleetify_host::browser::KnownServers;
use fleetify_host::terminal::{Purpose, Standing, Terminal};
use fleetify_tokens::Color;
use gpui::{
    div, prelude::*, px, App, Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable,
    Modifiers, MouseButton, MouseDownEvent, Pixels, Point, ScrollDelta, ScrollEvent, SharedString,
    Subscription, Task, Window,
};
use tokio::runtime::Handle;

pub use dialog::{open, Ended};

use crate::state::open_page;
use crate::theme::{hsla, palette};
use crate::ui::motion::Hover;

/// The room around the letters: above, right, below and left.
const AROUND: [f32; 4] = [12.0, 16.0, 6.0, 18.0];
/// What is kept free beside them for the scrollbar.
const BESIDE: f32 = 14.0;
/// How large its letters are, unless the user has them otherwise.
const SIZE: f32 = 13.0;
/// The smallest that a program starts with.
const LEAST: Size = Size {
    columns: 20,
    rows: 5,
};
/// How long the scrollbar stays after the last scroll.
const STAYS: Duration = Duration::from_millis(900);
/// How often the lines move while the pointer selects beyond an edge.
const PULLS: Duration = Duration::from_millis(50);
/// How often a cursor that goes away or comes back is drawn.
const TICK: Duration = Duration::from_millis(40);

/// How big a letter is.
#[derive(Clone, Copy, PartialEq)]
struct Cell {
    width: Pixels,
    height: Pixels,
}

/// What the pressed pointer does.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Select,
    /// It is the program's.
    Program(Button),
    /// It has the scrollbar, this far below the thumb's top.
    Bar(Pixels),
}

pub struct TerminalView {
    purpose: Purpose,
    /// Whoever shows it can restart it.
    restarts: bool,
    /// How large its letters are.
    letters: f32,
    runtime: Handle,
    servers: Option<KnownServers>,
    focus: FocusHandle,
    /// Once it is known how much fits.
    terminal: Option<Terminal>,
    has_ended: bool,
    /// What shows, until something changes.
    frame: Option<Arc<Frame>>,
    /// Where the letters are, and how big each is.
    area: Bounds<Pixels>,
    cell: Cell,
    /// Text that an input method is still at.
    composed: String,
    drag: Option<Drag>,
    /// Where the pointer is.
    pointer: Option<Point<Pixels>>,
    /// The place that the program last heard of.
    told: Option<Place>,
    /// The address under the pointer, with its row and columns.
    link: Option<Link>,
    /// What the wheel turned of a line so far.
    turned: f32,
    /// When the cursor began to show.
    since: Instant,
    /// How much of it was drawn last.
    drawn: f32,
    is_scrolling: bool,
    _hides: Option<Task<()>>,
    _pulls: Option<Task<()>>,
    _blinks: Option<Task<()>>,
    _follows: Option<Task<()>>,
    _heard: Vec<Subscription>,
}

#[derive(Clone, PartialEq)]
struct Link {
    address: String,
    row: usize,
    start: usize,
    end: usize,
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<Ended> for TerminalView {}

impl TerminalView {
    pub fn new(
        purpose: Purpose,
        runtime: Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let (this, own) = (cx.weak_entity(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != own {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if this.focus.is_focused(window) && this.press(&event.keystroke, cx) {
                    cx.stop_propagation();
                }
            });
        });
        let heard = vec![
            keys,
            cx.on_focus(&focus, window, |this, _, cx| this.focus_changed(true, cx)),
            cx.on_blur(&focus, window, |this, _, cx| this.focus_changed(false, cx)),
        ];
        Self {
            purpose,
            restarts: false,
            letters: SIZE,
            runtime,
            servers: None,
            focus,
            terminal: None,
            has_ended: false,
            frame: None,
            area: Bounds::default(),
            cell: Cell {
                width: px(8.0),
                height: px(20.0),
            },
            composed: String::new(),
            drag: None,
            pointer: None,
            told: None,
            link: None,
            turned: 0.0,
            since: Instant::now(),
            drawn: 1.0,
            is_scrolling: false,
            _hides: None,
            _pulls: None,
            _blinks: None,
            _follows: None,
            _heard: heard,
        }
    }

    /// One that can be restarted, with letters of this size.
    pub fn restarting(mut self, letters: f32) -> Self {
        (self.restarts, self.letters) = (true, letters);
        self
    }

    /// Lets `servers` hear of the dev servers that the user starts there.
    pub fn telling(mut self, servers: KnownServers) -> Self {
        self.servers = Some(servers);
        self
    }

    pub fn set_letters(&mut self, letters: f32, cx: &mut Context<Self>) {
        if self.letters != letters {
            self.letters = letters;
            cx.notify();
        }
    }

    pub fn has_ended(&self) -> bool {
        self.has_ended
    }

    /// Ends the program and starts it anew, on an empty screen.
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        self.terminal = None;
        self.frame = None;
        self.has_ended = false;
        self.link = None;
        self.drag = None;
        cx.notify();
    }

    pub fn clear(&mut self) {
        if let Some(terminal) = &self.terminal {
            terminal.change(|screen| screen.clear());
        }
    }

    pub fn select_all(&mut self) {
        if let Some(terminal) = &self.terminal {
            terminal.change(|screen| screen.select_all());
        }
    }

    /// Puts all that it shows into the clipboard.
    pub fn copy_all(&self, cx: &mut App) {
        if let Some(terminal) = &self.terminal {
            let text = terminal.look(|screen| screen.text());
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Takes the room that it has, and starts the program once it has some.
    fn fit(
        &mut self,
        whole: Bounds<Pixels>,
        cell: Cell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let [top, right, bottom, left] = AROUND.map(px);
        self.area = Bounds::from_corners(
            whole.origin + gpui::point(left, top),
            whole.bottom_right() - gpui::point(right, bottom),
        );
        self.cell = cell;
        // Behind another it has no room, and keeps its size.
        if whole.size.width <= px(0.0) || whole.size.height <= px(0.0) {
            return;
        }
        let size = Size {
            columns: ((self.area.size.width - px(BESIDE)).max(px(0.0)) / cell.width) as usize,
            rows: (self.area.size.height.max(px(0.0)) / cell.height) as usize,
        };
        if let Some(terminal) = &self.terminal {
            terminal.resize(size);
            return;
        }
        let palette = palette(window, cx);
        let theme = Theme::of(palette.pick(true, false));
        let ground = code(palette.theme.color.surface.card);
        let size = Size {
            columns: size.columns.max(LEAST.columns),
            rows: size.rows.max(LEAST.rows),
        };
        let runtime = self.runtime.clone();
        let terminal = Terminal::open(
            self.purpose.clone(),
            size,
            theme.colors(ground),
            self.restarts,
            runtime,
        );
        if let (
            Some(servers),
            Purpose::Shell {
                folder: Some(folder),
                ..
            },
        ) = (&self.servers, &self.purpose)
        {
            terminal.tells(servers, folder);
        }
        let mut changed = terminal.watch();
        self._follows = Some(cx.spawn(async move |this, cx| {
            while changed.changed().await.is_ok() {
                if this.update(cx, Self::changed).is_err() {
                    return;
                }
            }
        }));
        self.terminal = Some(terminal);
        self.blink(window, cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.frame = None;
        self.since = Instant::now();
        self.link = None;
        let standing = self.terminal.as_ref().map(Terminal::standing);
        if let Some(Standing::Ended(code)) = standing.filter(|_| !self.has_ended) {
            self.has_ended = true;
            cx.emit(Ended(code));
        }
        cx.notify();
    }

    fn frame(&mut self) -> Option<Arc<Frame>> {
        if self.frame.is_none() {
            let frame = self.terminal.as_ref()?.look(|screen| screen.frame());
            self.frame = Some(Arc::new(frame));
        }
        self.frame.clone()
    }

    fn focus_changed(&mut self, has: bool, cx: &mut Context<Self>) {
        if let Some(terminal) = &self.terminal {
            terminal.send(|screen| screen.focus(has));
        }
        self.composed.clear();
        self.since = Instant::now();
        cx.notify();
    }

    // The cursor

    /// How much of the cursor shows at this moment.
    fn caret(&self) -> f32 {
        caret(self.since.elapsed())
    }

    /// Draws the cursor again as often as it changes, while it has the keyboard.
    fn blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._blinks = Some(cx.spawn_in(window, async move |this, cx| loop {
            let drawn = this.update_in(cx, |this, window, cx| {
                let is_seen = this.focus.is_focused(window) && window.is_window_active();
                if is_seen && this.caret() != this.drawn {
                    cx.notify();
                }
            });
            if drawn.is_err() {
                return;
            }
            cx.background_executor().timer(TICK).await;
        }));
    }

    // The mouse

    /// The letter under `point`, which can be beyond an edge.
    fn place(&self, point: Point<Pixels>) -> Place {
        let from = point - self.area.origin;
        let column = (from.x / self.cell.width).max(0.0);
        let row = (from.y / self.cell.height).max(0.0);
        Place {
            column: column as usize,
            row: row as usize,
            is_right: column.fract() >= 0.5,
        }
    }

    /// The same, on the screen.
    fn within(&self, point: Point<Pixels>) -> Place {
        let mut place = self.place(point);
        if let Some(terminal) = &self.terminal {
            let size = terminal.look(|screen| screen.size());
            place.column = place.column.min(size.columns - 1);
            place.row = place.row.min(size.rows - 1);
        }
        place
    }

    fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        // Else what is around it takes the keyboard.
        window.prevent_default();
        let Some(terminal) = self.terminal.clone() else {
            return;
        };
        let place = self.within(event.position);
        // With Shift it is the user's, whatever the program wants.
        let is_program = terminal.look(|screen| screen.takes_mouse()) && !event.modifiers.shift;
        let button = match event.button {
            MouseButton::Left => Button::Left,
            MouseButton::Middle => Button::Middle,
            MouseButton::Right => Button::Right,
            MouseButton::Navigate(_) => return,
        };
        if is_program {
            let held = held(event.modifiers);
            terminal.send(|screen| screen.mouse(Press::Down(button), place, held));
            self.told = Some(place);
            self.drag = Some(Drag::Program(button));
            return;
        }
        match button {
            Button::Left => {
                if event.modifiers.shift {
                    terminal.change(|screen| screen.select_to(place));
                } else {
                    let reach = match event.click_count % 3 {
                        1 => Reach::Letters,
                        2 => Reach::Words,
                        _ => Reach::Lines,
                    };
                    terminal.change(|screen| screen.select(place, reach));
                }
                self.drag = Some(Drag::Select);
            }
            #[cfg(target_os = "linux")]
            Button::Middle => {
                let text = cx.read_from_primary().and_then(|item| item.text());
                self.paste(text, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn moved(
        &mut self,
        point: Point<Pixels>,
        modifiers: Modifiers,
        is_over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer = is_over.then_some(point);
        let Some(terminal) = self.terminal.clone() else {
            return;
        };
        match self.drag {
            Some(Drag::Bar(grabbed)) => self.pull_bar(point, grabbed, cx),
            Some(Drag::Select) => {
                let place = self.within(point);
                terminal.change(|screen| screen.select_to(place));
                self.pull(point, window, cx);
            }
            Some(Drag::Program(button)) => self.tell_move(point, Some(button), modifiers),
            None if is_over => {
                if terminal.look(|screen| screen.takes_mouse()) && !modifiers.shift {
                    self.tell_move(point, None, modifiers);
                }
                self.look_for_link(point, cx);
            }
            None => {
                if self.link.take().is_some() {
                    cx.notify();
                }
            }
        }
    }

    fn tell_move(&mut self, point: Point<Pixels>, button: Option<Button>, modifiers: Modifiers) {
        let place = self.within(point);
        let is_same = |told: Place| (told.column, told.row) == (place.column, place.row);
        if self.told.is_some_and(is_same) {
            return;
        }
        self.told = Some(place);
        if let Some(terminal) = &self.terminal {
            terminal.send(|screen| screen.mouse(Press::Move(button), place, held(modifiers)));
        }
    }

    fn released(
        &mut self,
        point: Point<Pixels>,
        modifiers: Modifiers,
        clicks: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag.take() else { return };
        self._pulls = None;
        let Some(terminal) = self.terminal.clone() else {
            return;
        };
        match drag {
            Drag::Program(button) => {
                let place = self.within(point);
                terminal.send(|screen| screen.mouse(Press::Up(button), place, held(modifiers)));
            }
            Drag::Select => {
                let selected = terminal.look(|screen| screen.selected());
                match selected {
                    Some(_text) => {
                        #[cfg(target_os = "linux")]
                        cx.write_to_primary(ClipboardItem::new_string(_text));
                    }
                    None => {
                        terminal.change(|screen| screen.select_none());
                        if clicks == 1 && self.area.contains(&point) {
                            let place = self.place(point);
                            let link = terminal.look(|screen| screen.link(place));
                            if let Some((address, _)) = link {
                                open_page(&address, cx);
                            }
                        }
                    }
                }
            }
            Drag::Bar(_) => self.show_bar(cx),
        }
        cx.notify();
    }

    fn look_for_link(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminal.as_ref() else {
            return;
        };
        let place = self.place(point);
        let size = terminal.look(|screen| screen.size());
        let is_on =
            self.area.contains(&point) && place.column < size.columns && place.row < size.rows;
        let link = is_on.then(|| terminal.look(|screen| screen.link(place)));
        let link = link.flatten().map(|(address, columns)| Link {
            address,
            row: place.row,
            start: columns.start,
            end: columns.end,
        });
        if link != self.link {
            self.link = link;
            cx.notify();
        }
    }

    /// Scrolls as long as the pointer selects beyond an edge.
    fn pull(&mut self, point: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.beyond(point) == 0 {
            self._pulls = None;
            return;
        }
        self.pointer = Some(point);
        if self._pulls.is_some() {
            return;
        }
        self._pulls = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(PULLS).await;
            let pulled = this.update(cx, |this, _| {
                let (Some(terminal), Some(point)) = (&this.terminal, this.pointer) else {
                    return;
                };
                let (lines, place) = (this.beyond(point), this.within(point));
                terminal.change(|screen| {
                    screen.scroll(lines);
                    screen.select_to(place);
                });
            });
            if pulled.is_err() {
                return;
            }
        }));
    }

    /// How many lines to go up for a pointer above the letters, or down for one
    /// below them.
    fn beyond(&self, point: Point<Pixels>) -> i32 {
        let lines = |far: Pixels| ((far / self.cell.height).ceil() as i32).min(15);
        if point.y < self.area.top() {
            lines(self.area.top() - point.y)
        } else if point.y > self.area.bottom() {
            -lines(point.y - self.area.bottom())
        } else {
            0
        }
    }

    fn turned(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminal.clone() else {
            return;
        };
        cx.stop_propagation();
        self.turned += match event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(far) => far.y / self.cell.height,
        };
        let lines = self.turned.trunc();
        self.turned -= lines;
        let lines = lines as i32;
        let (place, held) = (self.within(event.position), held(event.modifiers));
        if terminal.wheel(lines, place, held, event.modifiers.shift) {
            self.show_bar(cx);
        }
    }

    // The scrollbar

    /// Shows the scrollbar for a moment.
    fn show_bar(&mut self, cx: &mut Context<Self>) {
        self.is_scrolling = true;
        self._hides = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STAYS).await;
            let _ = this.update(cx, |this, cx| {
                this.is_scrolling = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The scrollbar's top and height, and its thumb's, where there is something
    /// to scroll.
    fn bar(&self, frame: &Frame) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        let more = frame.total.saturating_sub(frame.rows);
        if more == 0 {
            return None;
        }
        let [top, _, bottom, _] = AROUND.map(px);
        let whole = self.area.size.height + top + bottom - px(16.0);
        let part = frame.rows as f32 / frame.total as f32;
        let height = (whole * part).round().max(px(28.0)).min(whole);
        let from = (whole - height) * (frame.above as f32 / more as f32);
        Some((self.area.top() - top + px(8.0), whole, from.round(), height))
    }

    fn press_bar(&mut self, point: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        window.prevent_default();
        cx.stop_propagation();
        let Some(frame) = self.frame() else { return };
        let Some((top, _, from, height)) = self.bar(&frame) else {
            return;
        };
        let at = point.y - top - from;
        let is_on = at >= px(0.0) && at <= height;
        let grabbed = if is_on { at } else { height / 2.0 };
        self.drag = Some(Drag::Bar(grabbed));
        self.pull_bar(point, grabbed, cx);
    }

    fn pull_bar(&mut self, point: Point<Pixels>, grabbed: Pixels, cx: &mut Context<Self>) {
        let Some(frame) = self.frame() else { return };
        let Some((top, whole, _, height)) = self.bar(&frame) else {
            return;
        };
        let part = (point.y - top - grabbed) / (whole - height).max(px(1.0));
        if let Some(terminal) = &self.terminal {
            terminal.change(|screen| screen.scroll_to(part));
        }
        self.show_bar(cx);
    }

    // The clipboard

    fn copy(&self, cx: &mut Context<Self>) {
        let terminal = self.terminal.as_ref();
        let text = terminal.and_then(|terminal| terminal.look(|screen| screen.selected()));
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        let text = text.filter(|text| !text.is_empty());
        if let (Some(terminal), Some(text)) = (&self.terminal, text) {
            terminal.type_in(|screen| Some(screen.paste(&text)));
            cx.notify();
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let bar = self.frame().and_then(|frame| self.bar(&frame));
        let bar = bar.map(|(_, whole, from, height)| {
            let hover = Hover::of("bar", window, cx);
            let is_dragged = matches!(self.drag, Some(Drag::Bar(_)));
            let is_wide = hover.is_on(cx) || is_dragged;
            let is_shown = is_wide || self.is_scrolling;
            let [left, right, strength] = if is_wide {
                [2.0, 2.0, 0.4]
            } else {
                [4.0, 3.0, 0.22]
            };
            div()
                .id("bar")
                .absolute()
                .top(px(8.0))
                .right(px(2.0))
                .w(px(11.0))
                .h(whole)
                .occlude()
                .opacity(if is_shown { 1.0 } else { 0.0 })
                .when(!is_shown, |bar| {
                    bar.group_hover("terminal", |bar| bar.opacity(0.7))
                })
                .on_hover(hover.listen())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        this.press_bar(event.position, window, cx);
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .top(from)
                        .left(px(left))
                        .right(px(right))
                        .h(height)
                        .rounded(px(4.0))
                        .bg(palette.fg(strength)),
                )
        });
        div()
            .id("terminal")
            .group("terminal")
            .role(gpui::Role::Terminal)
            .aria_label(SharedString::from("Terminal"))
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(hsla(palette.theme.color.surface.card))
            .on_any_mouse_down(cx.listener(|this, event, window, cx| {
                this.pressed(event, window, cx);
            }))
            .on_scroll(cx.listener(|this, event, _, cx| this.turned(event, cx)))
            .child(paint::letters(cx.entity()))
            .children(bar)
    }
}

fn held(modifiers: Modifiers) -> Held {
    Held {
        shift: modifiers.shift,
        alt: modifiers.alt,
        control: modifiers.control,
    }
}

/// A colour as a program is told it.
fn code(color: Color) -> u32 {
    let gpui::Rgba { r, g, b, .. } = hsla(color).into();
    let byte = |part: f32| (part * 255.0).round() as u32;
    byte(r) << 16 | byte(g) << 8 | byte(b)
}
