//! What the library's dialogs are made of (`library/create-item-dialog.tsx`,
//! `rule-form.tsx`, `hook-form.tsx`). Their buttons change at once.

use fleetify_client::protocol::{LibraryDraft, LibraryScope};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, MouseButton, ScrollHandle, SharedString, Stateful,
    Toggled, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::store::LibraryStore;
use crate::assets::{mono, Icon};
use crate::settings::parts::{line, small_text};
use crate::settings::tools::press;
use crate::shell::Cancel;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::dialog::scrim;
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::strut;
use crate::ui::text::{label, paragraph};

/// `--c-danger`, which no theme says and is `#d44` then.
pub const DANGER: u32 = 0xdd_44_44;

/// `--sidebar`, on which the fields are.
pub fn sunken(palette: Palette) -> Hsla {
    hsla(palette.theme.color.surface.sidebar)
}

/// What is asked of a new item is asked of a saved one too, but for this.
pub const KEEPS: &str = "leave blank to keep current";

/// The saving of what a dialog is for.
pub struct Saver {
    pub store: Entity<LibraryStore>,
    /// The item that is changed. None for a new one.
    pub id: Option<String>,
    pub error: Option<SharedString>,
    is_saving: bool,
    follower: Follower,
}

impl Saver {
    pub fn new(store: Entity<LibraryStore>, id: Option<String>) -> Self {
        Self {
            store,
            id,
            error: None,
            is_saving: false,
            follower: Follower::default(),
        }
    }
}

/// Keeps the part of a dialog in sight that has the keyboard.
#[derive(Default)]
struct Follower {
    scroll: ScrollHandle,
    /// One around each part, to know which has it.
    around: Vec<FocusHandle>,
    /// What had it the last time.
    last: Option<FocusHandle>,
}

impl Follower {
    /// Scrolls to the part that the keyboard has just gone to. Not after a
    /// press: what is under the pointer stays there.
    fn follow(&mut self, window: &Window, cx: &App) {
        let now = window.focused(cx);
        if now == self.last {
            return;
        }
        self.last = now;
        let mut parts = self.around.iter();
        let at = parts.position(|part| part.contains_focused(window, cx));
        if let Some(at) = at.filter(|_| window.last_input_was_keyboard()) {
            self.scroll.scroll_to_item(at);
        }
    }

    /// The parts, each with what is around it.
    fn parts(&mut self, parts: Vec<AnyElement>, cx: &App) -> Vec<Div> {
        let more = parts.len().saturating_sub(self.around.len());
        self.around.extend((0..more).map(|_| cx.focus_handle()));
        let parts = parts.into_iter().zip(&self.around);
        let around = |(part, focus)| div().flex_none().track_focus(focus).child(part);
        parts.map(around).collect()
    }
}

/// A dialog in which something is written for the library.
pub trait Editor: Sized + EventEmitter<DismissEvent> + 'static {
    /// What it writes, as its title has it.
    fn kind(&self) -> &'static str;

    fn saver(&mut self) -> &mut Saver;

    /// Whether all that is needed is filled in.
    fn is_ready(&self, cx: &App) -> bool;

    /// Whether something was filled in since it opened.
    fn is_changed(&self, cx: &App) -> bool;

    fn draft(&self, cx: &App) -> LibraryDraft;

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.saver().is_saving || !self.is_ready(cx) {
            return;
        }
        let draft = self.draft(cx);
        let saver = self.saver();
        saver.is_saving = true;
        saver.error = None;
        let id = saver.id.clone();
        let saved = saver
            .store
            .clone()
            .update(cx, |store, cx| store.save(id, draft, cx));
        // Goes on whether this is still open or not.
        cx.spawn(async move |this, cx| {
            let answer = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.saver().is_saving = false;
                match answer {
                    Ok(()) => cx.emit(DismissEvent),
                    Err(why) => this.saver().error = Some(why.into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Closes it, unless it is being saved: it stays open for that long, to say
    /// what went wrong.
    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.saver().is_saving {
            cx.emit(DismissEvent);
        }
    }
}

/// The whole of a dialog, with `parts` between its title and its buttons. It
/// has the keyboard as `focus` until one of its parts does.
pub fn dialog<V: Editor>(
    this: &mut V,
    width: f32,
    focus: &FocusHandle,
    parts: Parts,
    window: &mut Window,
    cx: &mut Context<V>,
) -> impl IntoElement {
    const AROUND: f32 = 24.0;
    let palette = palette(window, cx);
    let (kind, is_ready) = (this.kind(), this.is_ready(cx));
    let saver = this.saver();
    let (is_new, is_saving) = (saver.id.is_none(), saver.is_saving);
    let error = saver.error.clone();
    let does = if is_new { "New" } else { "Edit" };
    let close = press("Close", [2.0, 0.0], true, window, cx)
        .text_color(palette.dim())
        .child(icon(Icon::X, 16.0))
        .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
    let title = div()
        .flex()
        .items_center()
        .justify_between()
        .text_size(px(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(format!("{does} {kind}")))
        .child(close);
    let error = error.map(|why| {
        small_text(why, gpui::rgb(DANGER).into())
            .text_size(px(12.0))
            .py(px(8.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
    });
    let cancel = press("Cancel", [7.0, 1.0], true, window, cx)
        .py(px(6.0))
        .px(px(14.0))
        .border_1()
        .border_color(line(palette))
        .text_color(palette.med())
        .child(label("Cancel"))
        .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
    let says = match (is_new, is_saving) {
        (true, false) => "Create",
        (true, true) => "Creating…",
        (false, false) => "Save",
        (false, true) => "Saving…",
    };
    let can_save = is_ready && !is_saving;
    let (fill, text) = if can_save {
        (palette.high(), hsla(palette.theme.color.surface.card))
    } else {
        (palette.srf(), palette.dim())
    };
    // One button whatever it says, so that it keeps the keyboard.
    let agree = press("agree", [7.0, 0.0], can_save, window, cx)
        .aria_label(says)
        // As high as the one beside it, which has a border.
        .py(px(7.0))
        .px(px(14.0))
        .bg(fill)
        .text_color(text)
        .child(label(says))
        .when(can_save, |button| {
            button.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
        });
    let buttons = div()
        .flex()
        .justify_end()
        .gap(px(8.0))
        .mt(px(2.0))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(cancel)
        .child(agree);
    let all = Parts::default()
        .child(title)
        .children(parts.0)
        .children(error)
        .child(buttons);
    let follower = &mut this.saver().follower;
    follower.follow(window, cx);
    let all = follower.parts(all.0, cx);
    let panel = column()
        .id("panel")
        .occlude()
        .w(px(width))
        .max_w_full()
        .max_h(window.viewport_size().height * 0.9)
        .overflow_y_scroll()
        .track_scroll(&follower.scroll)
        .py(px(20.0))
        .px(px(22.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(line(palette))
        .bg(hsla(palette.theme.color.surface.card))
        // A press on the panel isn't one on what is around it.
        .on_click(|_, _, cx| cx.stop_propagation())
        .children(all);
    scrim(panel)
        .p(px(AROUND))
        .bg(gpui::black().opacity(0.45))
        .track_focus(focus)
        .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close(cx)))
        .on_click(cx.listener(|this, _, _, cx| {
            // A press beside it must not throw away what was written.
            if !this.is_changed(cx) {
                this.close(cx);
            }
        }))
}

/// What a dialog has between its title and its buttons.
#[derive(Default)]
pub struct Parts(Vec<AnyElement>);

impl ParentElement for Parts {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements);
    }
}

/// The parts of a form, under each other.
pub fn column() -> Div {
    div().flex().flex_col().gap(px(14.0))
}

/// A part of a form: what it is called, what is to know about it, and what it
/// is filled in with.
pub fn named(
    name: &'static str,
    hint: impl Into<SharedString>,
    content: impl IntoElement,
    palette: Palette,
) -> Div {
    let hint = hint.into();
    let hint = (!hint.is_empty()).then(|| {
        div()
            .flex_1()
            .min_w_0()
            .font_weight(FontWeight::NORMAL)
            .text_color(palette.dim())
            .child(paragraph(hint))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.med())
                .child(label(name))
                .children(hint),
        )
        .child(content)
}

/// Has a press on a part's name lead into its `field`.
pub fn leading(part: Div, field: FocusHandle) -> Div {
    part.on_mouse_down(MouseButton::Left, move |_, window, cx| {
        if !window.default_prevented() {
            field.focus(window, cx);
            // Or the dialog would take the keyboard.
            window.prevent_default();
        }
    })
}

/// A line that is as high as a browser makes it, to parts of a pixel. GPUI
/// rounds the height of a text up, which would add up from row to row.
pub fn high(height: f32, line: impl IntoElement, palette: Palette) -> Div {
    div()
        .flex()
        .min_w_0()
        .items_center()
        .child(strut(height, palette.scale))
        .child(div().flex_1().min_w_0().my(px(-2.0)).child(line))
}

/// What is said under a field, in small letters.
pub fn remark(text: impl Into<SharedString>, color: Hsla) -> Div {
    small_text(text, color).text_size(px(11.0)).mt(px(4.0))
}

/// The box that a field is in.
pub fn boxed(edge: Hsla, palette: Palette) -> Div {
    div()
        .min_w_0()
        .py(px(7.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(edge)
        .bg(sunken(palette))
        .text_size(px(13.0))
        .text_color(palette.high())
}

/// The state of a field with `text` in it. The dialog follows what is typed.
pub fn text_field<V: 'static>(
    hint: &'static str,
    text: &str,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let field = field(hint, window, cx);
    let text = text.to_owned();
    field.update(cx, |field, cx| field.set_value(text, window, cx));
    cx.subscribe(&field, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    field
}

/// Keeps of what is typed in `field` only what `kept` leaves of it.
pub fn limit<V: 'static>(
    field: &Entity<InputState>,
    kept: fn(&str) -> String,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    cx.subscribe_in(field, window, move |_, field, event, window, cx| {
        if !matches!(event, InputEvent::Change) {
            return;
        }
        field.update(cx, |field, cx| {
            let typed = field.value();
            let kept = kept(&typed);
            if *kept != *typed {
                let end = kept.len();
                field.set_value(kept, window, cx);
                field.set_selected_range(end..end, cx);
            }
        });
        cx.notify();
    })
    .detach();
}

/// A field of one line. Its hint is what a browser makes of one that nothing
/// is said about.
pub fn show_field<V: 'static>(
    field: &Entity<InputState>,
    is_mono: bool,
    edge: Option<Hsla>,
    palette: Palette,
    cx: &mut Context<V>,
) -> Div {
    let focus = field.focus_handle(cx);
    let hint = palette.high().opacity(0.5);
    let is_off = !field.read(cx).is_editable();
    // A field that can't be changed would show its words half as strong.
    let words = if is_off {
        div().overflow_hidden().child(label(field.read(cx).value()))
    } else {
        div().child(hinted(field, hint, palette, cx))
    };
    boxed(edge.unwrap_or(line(palette)), palette)
        .when(is_mono, |field| field.font_family(mono(cx)))
        .when(!is_off, |field| {
            // The room around the words is the field's too.
            field
                .cursor_text()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if !focus.is_focused(window) {
                        focus.focus(window, cx);
                    }
                })
        })
        .child(high(19.5, words, palette))
}

/// One of a few values beside each other.
pub fn segment(
    name: &'static str,
    is_on: bool,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let shadow = cast(gpui::black().opacity(0.12), [0.0, 1.0], 2.0, 0.0);
    press(name, [6.0, 0.0], is_enabled, window, cx)
        .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
        .py(px(5.0))
        .px(px(14.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .map(|segment| {
            if is_on {
                segment
                    .bg(hsla(palette.theme.color.surface.card))
                    .text_color(palette.high())
                    .shadow(vec![shadow])
            } else {
                segment.text_color(palette.med())
            }
        })
        .when(!is_enabled, |segment| {
            segment.opacity(0.4).cursor_not_allowed()
        })
        .child(label(name))
}

pub fn segments(all: impl IntoIterator<Item = Stateful<Div>>, palette: Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
        .children(all)
}

/// The two places that something can be written to.
pub const SCOPES: [(LibraryScope, &str); 2] = [
    (LibraryScope::Global, "Global"),
    (LibraryScope::Folder, "Folder"),
];

/// A button that has the user pick something of theirs.
pub fn picker(
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    press(name, [7.0, 1.0], true, window, cx)
        .gap(px(6.0))
        .py(px(5.0))
        .px(px(10.0))
        .border_1()
        .border_color(line(palette))
        .bg(sunken(palette))
        .text_size(px(12.0))
        .text_color(palette.med())
}
