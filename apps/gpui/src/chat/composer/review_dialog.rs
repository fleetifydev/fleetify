//! What an agent says of what a session's branch changes
//! (`git/review-dialog.tsx`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_host::branches::{Review, SessionBranches};
use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, App, ClipboardItem, Context, DismissEvent,
    Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Role, SharedString, Stateful,
    Task, Window,
};

use crate::assets::{mono, Icon};
use crate::chat::ink::{Ink, Kept, Measure};
use crate::chat::markdown::markdown;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};
use crate::workspace::selecting::Selecting;

const WIDTH: f32 = 720.0;
const COMES: Duration = Duration::from_millis(120);
/// How long the button says that it copied.
const COPIED: Duration = Duration::from_millis(1400);

enum Stands {
    Reading,
    Written(Review),
    Failed(SharedString),
}

pub struct ReviewDialog {
    state: Entity<AppState>,
    session: Arc<str>,
    branches: Arc<SessionBranches>,
    base: String,
    /// Who is asked.
    asked: String,
    stands: Stands,
    /// Runs until it is copied no more.
    copied: Option<Task<()>>,
    selecting: Selecting,
    kept: Rc<Kept>,
    scroll: SmoothScroll,
    focus: FocusHandle,
    reads: Task<()>,
}

impl EventEmitter<DismissEvent> for ReviewDialog {}

impl Focusable for ReviewDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens it over the window, and has `asked` read the changes.
pub(super) fn open(
    state: &Entity<AppState>,
    session: &str,
    branches: Arc<SessionBranches>,
    asked: String,
    window: &mut Window,
    cx: &mut App,
) {
    let opened = state.read(cx).files_opened;
    let dialog = cx.new(|cx| {
        // It lies over what is opened from it.
        cx.observe(state, move |_, state, cx| {
            if state.read(cx).files_opened != opened {
                cx.emit(DismissEvent);
            }
        })
        .detach();
        let mut dialog = ReviewDialog {
            state: state.clone(),
            session: session.into(),
            base: branches.base(),
            branches,
            asked,
            stands: Stands::Reading,
            copied: None,
            selecting: Selecting::new(cx),
            kept: Rc::default(),
            scroll: SmoothScroll::default(),
            focus: cx.focus_handle(),
            reads: Task::ready(()),
        };
        dialog.read(cx);
        dialog
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |over, cx| over.open_dialog(&dialog, window, cx));
}

impl ReviewDialog {
    fn read(&mut self, cx: &mut Context<Self>) {
        self.stands = Stands::Reading;
        self.scroll.reset();
        let branches = self.branches.clone();
        let reviewed = cx
            .background_executor()
            .spawn(async move { branches.review().await });
        self.reads = cx.spawn(async move |this, cx| {
            let reviewed = reviewed.await;
            let _ = this.update(cx, |this, cx| {
                this.stands = match reviewed {
                    Ok(review) => Stands::Written(review),
                    Err(why) => Stands::Failed(why.into()),
                };
                cx.notify();
            });
        });
        cx.notify();
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn head(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let by = match &self.stands {
            Stands::Written(review) if !review.by.is_empty() => format!(" · {}", review.by),
            _ => String::new(),
        };
        let close = pressable("close", "Close dialog")
            .flex_none()
            .justify_center()
            .size(px(21.0))
            .ml(px(4.0))
            .rounded(px(5.0))
            .text_color(palette.low())
            .hover(|close| close.bg(palette.fg(0.08)))
            .child(icon(Icon::X, 13.0).stroke(2.0))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .py(px(11.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.med())
                    .child(icon(Icon::ScanEye, 14.0).stroke(1.85)),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label("Code review")),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .font_family(mono(cx))
                    .text_size(px(11.0))
                    .text_color(palette.low())
                    .child(label(format!("base: {}{by}", self.base)).cut()),
            )
            .child(close)
    }

    /// The review itself, `width` wide.
    fn page(
        &self,
        text: &str,
        width: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut ink = Ink::new(
            palette,
            mono(cx),
            self.selecting.texts.clone(),
            self.kept.clone(),
            self.state.clone(),
            self.session.clone(),
            width - 34.0,
        );
        ink.measure = Measure::PAGE;
        let page = markdown(&text.to_owned().into(), &ink, window, cx).body;
        let area = self.scroll.area("review", window, cx).min_h_0().child(
            div()
                .py(px(12.0))
                .px(px(16.0))
                .text_color(palette.med())
                .child(page),
        );
        let area = self
            .scroll
            .with_thumb("review", area, palette)
            .flex()
            .flex_col()
            .min_h_0();
        self.selecting
            .in_area(area, |this: &mut Self| &mut this.selecting, cx)
            .id("review page")
    }

    fn foot(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let written = match &self.stands {
            Stands::Reading => return None,
            Stands::Written(review) => Some(review.text.clone()),
            Stands::Failed(_) => None,
        };
        let copy = written.map(|text| {
            let (says, mark) = if self.copied.is_some() {
                ("Copied", Icon::Check)
            } else {
                ("Copy markdown", Icon::Copy)
            };
            small("copy", says, Some(mark), false, palette)
                .on_click(cx.listener(move |this, _, _, cx| this.copy(text.clone(), cx)))
        });
        let again = small("again", "Re-run", Some(Icon::RefreshCw), false, palette)
            .on_click(cx.listener(|this, _, _, cx| this.read(cx)));
        let close = small("done", "Close", None, true, palette)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let foot = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(px(8.0))
            .py(px(10.0))
            .px(px(14.0))
            .border_t_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .children(copy)
            .child(again)
            .child(close);
        Some(foot)
    }
}

fn small(
    id: &'static str,
    says: &'static str,
    mark: Option<Icon>,
    is_lit: bool,
    palette: Palette,
) -> Stateful<Div> {
    pressable(id, says)
        .flex_none()
        .gap(px(6.0))
        .py(px(5.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(palette.fg(0.1))
        .bg(palette.fg(if is_lit { 0.06 } else { 0.0 }))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if is_lit {
            palette.high()
        } else {
            palette.med()
        })
        .hover(|button| button.text_color(palette.high()))
        .children(mark.map(|mark| icon(mark, 11.0).stroke(1.85)))
        .child(label(says))
}

impl Render for ReviewDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selecting.texts.begin();
        let palette = palette(window, cx);
        let view = window.viewport_size();
        let width = (f32::from(view.width) * 0.92).min(WIDTH);
        let shadow = cast(gpui::black().opacity(0.5), [0.0, 18.0], 48.0, 0.0);
        let note = || {
            div()
                .id("note")
                .min_h(px(200.0))
                .py(px(12.0))
                .px(px(16.0))
                .text_size(px(13.0))
        };
        let content = match &self.stands {
            Stands::Reading => note().text_color(palette.low()).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .child(loader(13.0, palette.low()))
                    .child(label(format!("Reviewing with {}…", self.asked))),
            ),
            Stands::Failed(why) => note()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.0))
                .text_color(palette.med())
                .child(paragraph(why.clone()).within(px(width - 34.0)))
                .child(
                    small("retry", "Retry", Some(Icon::RefreshCw), true, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.read(cx))),
                ),
            Stands::Written(review) => {
                let text = review.text.clone();
                self.page(&text, width, palette, window, cx)
                    .min_h(px(200.0))
            }
        };
        let panel = div()
            .id("review dialog")
            .role(Role::Dialog)
            .aria_label("Code review")
            .occlude()
            .flex()
            .flex_col()
            .w(px(width))
            .max_h(view.height * 0.82)
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            // A press on it isn't one on what is around it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(self.head(palette, cx))
            .child(content)
            .children(self.foot(palette, cx));
        let comes = Animation::new(COMES).with_easing(curve(easing::EASE_OUT));
        let panel = panel.with_animation("comes", comes, gpui::Styled::opacity);
        div()
            .id("scrim")
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.55))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(panel)
    }
}
