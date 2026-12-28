//! Who can see a session, and a copy of it for others
//! (`ShareMenu` in `chat/session-details.tsx`).

use std::time::Duration;

use fleetify_host::chat_export::{self, Format};
use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, App, ClipboardItem, Context,
    DismissEvent, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, SharedString,
    Stateful, Task, Window,
};

use crate::assets::Icon;
use crate::overlays;
use crate::session_actions;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::dialog::{coming_in, scrim};
use crate::ui::icon::icon;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const WIDTH: f32 = 500.0;
/// The room inside at the sides.
const BESIDE: f32 = 16.0;
/// How long the button says that it copied.
const SAYS: Duration = Duration::from_millis(1400);
const COMES: Duration = Duration::from_millis(180);

pub struct Share {
    state: Entity<AppState>,
    session: String,
    focus: FocusHandle,
    /// While the button says so.
    copied: Option<Task<()>>,
}

impl EventEmitter<DismissEvent> for Share {}

impl Focusable for Share {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens it for a session.
pub fn open(
    state: &Entity<AppState>,
    session: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Share> {
    let share = cx.new(|cx| Share {
        state: state.clone(),
        session: session.to_owned(),
        focus: cx.focus_handle(),
        copied: None,
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| overlays.open_dialog(&share, window, cx));
    share
}

impl Share {
    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let Some(session) = state.session(&self.session).cloned() else {
            return;
        };
        let (client, overlays) = (state.client.clone(), state.overlays.clone());
        let read = async move { chat_export::markdown(&client, &session).await };
        let read = state.runtime.spawn(read);
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await.unwrap_or_else(|why| Err(why.to_string()));
            match read {
                Ok(text) => {
                    // Also once the dialog is closed.
                    let copied = ClipboardItem::new_string(text);
                    let _ = cx.update(|_, cx| cx.write_to_clipboard(copied));
                    let _ = this.update(cx, |this, cx| {
                        this.copied = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(SAYS).await;
                            let _ = this.update(cx, |this, cx| {
                                this.copied = None;
                                cx.notify();
                            });
                        }));
                        cx.notify();
                    });
                }
                Err(why) => overlays::tell(&overlays, "Couldn't copy the session", why, cx),
            }
        })
        .detach();
    }

    fn save(&self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.state.read(cx).session(&self.session).cloned();
        if let Some(session) = session {
            session_actions::export(&self.state, &session, format, window, cx);
        }
    }
}

/// Who can see the session.
fn option(which: Icon, name: &'static str, says: &'static str, palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(10.0))
        .child(
            div()
                .flex_none()
                .text_color(palette.med())
                .child(icon(which, 17.0)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.high())
                        .child(label(name)),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(palette.dim())
                        .child(paragraph(says)),
                ),
        )
}

fn button(name: &'static str, says: impl Into<SharedString>, palette: Palette) -> Stateful<Div> {
    pressable(name, name)
        .flex_none()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .bg(palette.fg(0.08))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .hover(|button| button.bg(palette.fg(0.13)))
        .child(label(says))
}

impl Render for Share {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let width = WIDTH.min(f32::from(window.viewport_size().width) - 48.0);
        let inside = width - 2.0 * BESIDE;
        let blue = gpui::rgb(0x004c_8dff);
        let amber = gpui::rgb(0x00d2_9922);
        let close = pressable("Close", "Close")
            .justify_center()
            .size(px(28.0))
            .rounded(px(7.0))
            .text_color(palette.dim())
            .hover(|close| close.bg(palette.fg(0.08)).text_color(palette.high()))
            .child(icon(Icon::X, 16.0))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .pb(px(12.0))
            .text_size(px(15.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label("Share session"))
            .child(close);
        let private = option(
            Icon::ShieldCheck,
            "Private",
            "Only you have access",
            palette,
        )
        .bg(palette.fg(0.08))
        .child(
            div()
                .flex_none()
                .text_color(blue)
                .child(icon(Icon::Check, 17.0)),
        );
        let public = option(
            Icon::LinkHorizontal,
            "Public",
            "Anyone with the link can view · not available yet",
            palette,
        )
        .id("public")
        .opacity(0.5);
        let public = titled(public, "Share links aren't available yet");
        let copies = if self.copied.is_some() {
            "Copied"
        } else {
            "Copy as Markdown"
        };
        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .mt(px(14.0))
            .mx(px(2.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(palette.med())
                    .child(label("Export a copy")),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        button("Copy as Markdown", copies, palette)
                            .on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
                    )
                    .child(button("Markdown", "Markdown", palette).on_click(
                        cx.listener(|this, _, window, cx| this.save(Format::Markdown, window, cx)),
                    ))
                    .child(button("JSON", "JSON", palette).on_click(
                        cx.listener(|this, _, window, cx| this.save(Format::Json, window, cx)),
                    )),
            );
        let note = div()
            .mt(px(14.0))
            .mx(px(2.0))
            .text_size(px(12.5))
            .line_height(relative(1.5))
            .text_color(palette.dim())
            .child(
                paragraph(
                    "Don’t share personal information or other people’s content without their \
                     permission.",
                )
                .within(px(inside - 4.0)),
            );
        let warning = div()
            .flex()
            .gap(px(12.0))
            .mt(px(14.0))
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(12.0))
            .bg(gpui::Hsla::from(amber).opacity(0.16))
            .text_size(px(13.0))
            .line_height(relative(1.5))
            .text_color(palette.high())
            .child(
                div()
                    .flex_none()
                    .mt(px(1.0))
                    .text_color(amber)
                    .child(icon(Icon::TriangleAlert, 17.0)),
            )
            .child(
                div().min_w_0().child(
                    paragraph(
                        "A session can show files and paths from anywhere on your computer, and \
                         anything the agent read, secrets included. Read it through before you \
                         pass it on.",
                    )
                    .within(px(inside - 28.0 - 17.0 - 12.0)),
                ),
            );
        let mut shadows = palette.shadows(palette.theme.shadow.float_ring);
        shadows.push(cast(gpui::black().opacity(0.6), [0.0, 30.0], 70.0, -18.0));
        let comes = Animation::new(COMES).with_easing(curve(easing::SETTLE));
        let panel = div()
            .id("share")
            .role(gpui::Role::Dialog)
            .aria_label("Share session")
            .occlude()
            .relative()
            .w(px(width))
            .px(px(BESIDE))
            .pt(px(18.0))
            .pb(px(16.0))
            .rounded(px(16.0))
            .bg(hsla(palette.theme.color.surface.float))
            .shadow(shadows)
            // A press on it isn't one on what is around it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(head)
            .child(private)
            .child(public)
            .child(row)
            .child(note)
            .child(warning)
            .with_animation("comes", comes, |panel, time| {
                panel.opacity(time).top(px(3.0 * (1.0 - time)))
            });
        let around = scrim(panel)
            .p_0()
            .bg(gpui::black().opacity(0.32))
            .track_focus(&self.focus)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)));
        coming_in(around)
    }
}
