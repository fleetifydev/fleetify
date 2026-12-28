//! The dialog in which the user writes a pull request (`git/pr-dialog.tsx`).
//! Making it goes on without the dialog.

use std::sync::Arc;
use std::time::Duration;

use fleetify_host::branches::{Made, SessionBranches, Written as WrittenPull};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::pulls::Making;
use gpui::{
    div, prelude::*, px, relative, rgb, Animation, AnimationExt as _, App, Context, DismissEvent,
    Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, MouseButton, Role,
    SharedString, Stateful, Window,
};
use gpui_base::input::{Enter, Escape, InputEvent, InputState};

use crate::assets::{mono, Icon};
use crate::overlays::tell;
use crate::settings::parts::{small_text, switch, RED};
use crate::shell::Cancel;
use crate::state::{open_page, AppState};
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::body::{BodyField, Look, Written};
use crate::ui::button::pressable;
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const WIDTH: f32 = 600.0;
const COMES: Duration = Duration::from_millis(180);
const SIZE: f32 = 12.5;
const LEADING: f32 = 1.55;
/// GitHub takes no more letters of a description.
const MOST: usize = 65_000;
const CUT: &str = "\n\n[…body truncated]";
const GREEN: u32 = 0x0022_c55e;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Title,
    Text,
}

enum Stands {
    Written,
    Making,
    Failed(SharedString),
    Made(Made),
}

pub struct PullDialog {
    state: Entity<AppState>,
    branches: Arc<SessionBranches>,
    making: Making,
    /// What it was called at first.
    first: String,
    title: Entity<InputState>,
    text: Entity<BodyField>,
    is_draft: bool,
    /// What the agent writes now, what it wrote, and why it didn't.
    writing: Option<Part>,
    wrote: Vec<Part>,
    unwritten: Option<(Part, SharedString)>,
    stands: Stands,
    /// The keyboard's place once there is nothing left to write.
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for PullDialog {}

impl Focusable for PullDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.stands {
            Stands::Made(_) => self.focus.clone(),
            _ => self.title.focus_handle(cx),
        }
    }
}

/// Opens it over the window, if there is something to make one of.
pub(super) fn open(
    state: &Entity<AppState>,
    branches: Arc<SessionBranches>,
    is_draft: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((making, title)) = branches.making() else {
        return;
    };
    let dialog = cx.new(|cx| {
        let first = title.clone();
        let look = Look {
            frame: |palette, cx| {
                div()
                    .pt(px(10.0))
                    .pb(px(9.0))
                    .px(px(12.0))
                    .font_family(mono(cx))
                    .text_size(px(SIZE))
                    .line_height(relative(LEADING))
                    .text_color(palette.high())
            },
            hint: Some("What changed and why?"),
            lines: 8,
            line: SIZE * LEADING,
            least: 160.0,
        };
        let text = cx.new(|cx| BodyField::new(look, window, cx));
        cx.subscribe(&text, |_, _, _: &Written, cx| cx.notify())
            .detach();
        let field = field("Short summary…", window, cx);
        field.update(cx, |field, cx| field.set_value(title, window, cx));
        cx.subscribe(&field, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        PullDialog {
            state: state.clone(),
            branches,
            making,
            first,
            title: field,
            text,
            is_draft,
            writing: None,
            wrote: Vec::new(),
            unwritten: None,
            stands: Stands::Written,
            focus: cx.focus_handle(),
        }
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |over, cx| over.open_dialog(&dialog, window, cx));
}

impl PullDialog {
    fn is_making(&self) -> bool {
        matches!(self.stands, Stands::Making)
    }

    fn can_make(&self, cx: &App) -> bool {
        let is_still = matches!(self.stands, Stands::Written | Stands::Failed(_));
        is_still && self.writing.is_none() && !self.title.read(cx).value().trim().is_empty()
    }

    fn make(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_make(cx) {
            return;
        }
        self.stands = Stands::Making;
        let mut body = self.text.read(cx).text(cx);
        if body.chars().count() > MOST {
            let kept = MOST - CUT.chars().count();
            body = body.chars().take(kept).chain(CUT.chars()).collect();
        }
        let written = WrittenPull {
            title: self.title.read(cx).value().to_string(),
            body,
            is_draft: self.is_draft,
        };
        let branches = self.branches.clone();
        let made = cx
            .background_executor()
            .spawn(async move { branches.make_written(written).await });
        let overlays = self.state.read(cx).overlays.clone();
        cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            let why = made.as_ref().err().cloned();
            let is_there = this.update_in(cx, |this, window, cx| {
                this.stands = match made {
                    Ok(made) => Stands::Made(made),
                    Err(why) => Stands::Failed(why.into()),
                };
                if matches!(this.stands, Stands::Made(_)) {
                    this.focus.focus(window, cx);
                }
                cx.notify();
            });
            if let (Err(_), Some(why)) = (is_there, why) {
                tell(&overlays, "No pull request was made", why, cx);
            }
        })
        .detach();
        cx.notify();
    }

    /// Has the agent write one of the two.
    fn write(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() || self.is_making() {
            return;
        }
        self.writing = Some(part);
        self.unwritten = None;
        let branches = self.branches.clone();
        let wrote = cx
            .background_executor()
            .spawn(async move { branches.write_pull().await });
        cx.spawn_in(window, async move |this, cx| {
            let wrote = wrote.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.writing = None;
                match wrote {
                    Ok((title, body)) => {
                        this.wrote.push(part);
                        match part {
                            Part::Title => this
                                .title
                                .update(cx, |field, cx| field.set_value(title, window, cx)),
                            Part::Text => {
                                this.text
                                    .update(cx, |text, cx| text.write(body, window, cx));
                            }
                        }
                    }
                    Err(why) => this.unwritten = Some((part, why.into())),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A press beside it must not throw away what was written.
    fn pressed_beside(&self, cx: &mut Context<Self>) {
        let is_empty = || {
            *self.title.read(cx).value() == *self.first && self.text.read(cx).text(cx).is_empty()
        };
        let goes = match self.stands {
            Stands::Made(_) => true,
            Stands::Written => is_empty(),
            Stands::Making | Stands::Failed(_) => false,
        };
        if goes {
            cx.emit(DismissEvent);
        }
    }

    // ── How it looks ──

    fn head(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let branch = |id: &'static str, name: &str, color: Hsla| {
            titled(div().id(id), name.to_owned())
                .flex()
                .min_w_0()
                .max_w(px(240.0))
                .text_color(color)
                .child(label(name.to_owned()).cut())
        };
        let close = titled(pressable("close", "Close"), "Close (Esc)")
            .flex_none()
            .justify_center()
            .size(px(26.0))
            .text_color(palette.dim())
            .hover(|close| close.text_color(palette.high()))
            .child(icon(Icon::X, 16.0))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        div()
            .flex()
            .items_start()
            .pt(px(18.0))
            .pl(px(22.0))
            .pr(px(16.0))
            .pb(px(14.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(7.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_color(palette.med())
                            .child(icon(Icon::GitPullRequest, 14.0).stroke(1.85))
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(palette.high())
                                    .child(label("Create pull request")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .font_family(mono(cx))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(branch("from", &self.making.head, palette.high()))
                            .child(div().text_color(palette.dim()).child(label("→")))
                            .child(branch("to", &self.making.base, palette.med())),
                    ),
            )
            .child(close)
    }

    /// What a field is for, and the agent to write it.
    fn over(
        &self,
        name: &'static str,
        part: Part,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_writing = self.writing == Some(part);
        let is_free = self.writing.is_none() && !self.is_making();
        let says = if is_writing {
            "Generating…"
        } else if self.wrote.contains(&part) {
            "Regenerate"
        } else {
            "Generate with AI"
        };
        let mark = if is_writing {
            loader(10.0, palette.low()).into_any_element()
        } else {
            icon(Icon::Sparkles, 10.0).into_any_element()
        };
        let writes = pressable(
            SharedString::from(format!("write {name}")),
            format!("{says}: {name}"),
        )
        .gap(px(5.0))
        .text_size(px(11.0))
        .text_color(palette.low())
        .map(|button| {
            if is_free {
                button.hover(|button| button.text_color(palette.high()))
            } else {
                let shown = if is_writing { 1.0 } else { 0.5 };
                button.opacity(shown).cursor_default()
            }
        })
        .child(mark)
        .child(label(says))
        .on_click(cx.listener(move |this, _, window, cx| this.write(part, window, cx)));
        div()
            .flex()
            .items_center()
            .justify_between()
            .mb(px(6.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.dim())
                    .child(label(name)),
            )
            .child(writes)
    }

    fn unwritten(&self, part: Part) -> Option<Div> {
        let (_, why) = self.unwritten.as_ref().filter(|(of, _)| *of == part)?;
        let red: Hsla = rgb(RED).into();
        Some(small_text(why.clone(), red).mt(px(6.0)).text_size(px(11.0)))
    }

    fn edge(is_on: bool, palette: Palette) -> Hsla {
        let border = palette.theme.color.border;
        hsla(if is_on { border.strong } else { border.subtle })
    }

    fn fields(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let card = hsla(palette.theme.color.surface.card);
        let focus = self.title.focus_handle(cx);
        let title = div()
            .py(px(9.0))
            .px(px(12.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(Self::edge(focus.is_focused(window), palette))
            .bg(card)
            .text_size(px(13.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // The room around the words is the field's too.
                if !focus.is_focused(window) {
                    focus.focus(window, cx);
                }
            })
            .child(hinted(
                &self.title,
                palette.high().opacity(0.5),
                palette,
                cx,
            ));
        let is_in_text = self.text.focus_handle(cx).is_focused(window);
        let text = div()
            .rounded(px(8.0))
            .border_1()
            .border_color(Self::edge(is_in_text, palette))
            .bg(card)
            .child(self.text.clone());
        let long = self.text.read(cx).text(cx).chars().count();
        let too_much = (long > MOST).then(|| {
            let says = format!(
                "Body is {long} chars; GitHub caps PR descriptions around 65,000. The last {} chars \
                 will be replaced by \"[…body truncated]\" when submitting.",
                long - MOST
            );
            div()
                .mt(px(6.0))
                .text_size(px(11.0))
                .text_color(rgb(0xfb_bf_24))
                .child(paragraph(says).within(px(WIDTH - 46.0)))
        });
        let dialog = cx.weak_entity();
        let turn = switch(
            "Open as draft",
            self.is_draft,
            !self.is_making(),
            window,
            cx,
            move |_, cx| {
                let _ = dialog.update(cx, |this, cx| {
                    this.is_draft = !this.is_draft;
                    cx.notify();
                });
            },
        );
        let draft = div().flex().items_center().gap(px(10.0)).child(turn).child(
            div()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(palette.high())
                        .child(label("Open as draft")),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(palette.dim())
                        .child(label(
                            "Reviewers won't be requested until you mark it ready.",
                        )),
                ),
        );
        let commits = self.making.commits.clone().map(|says| {
            div()
                .text_size(px(11.0))
                .text_color(palette.dim())
                .child(paragraph(says).within(px(WIDTH - 46.0)))
        });
        let trouble = match &self.stands {
            Stands::Failed(why) => Some(wrong(why.clone())),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .pt(px(16.0))
            .px(px(22.0))
            .pb(px(18.0))
            .child(
                div()
                    .child(self.over("Title", Part::Title, palette, cx))
                    .child(title)
                    .children(self.unwritten(Part::Title)),
            )
            .child(
                div()
                    .child(self.over("Description · Markdown", Part::Text, palette, cx))
                    .child(text)
                    .children(too_much)
                    .children(self.unwritten(Part::Text)),
            )
            .child(draft)
            .children(commits)
            .children(trouble)
    }

    fn foot(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        const KEYS: &str = if cfg!(target_os = "macos") {
            "⌘↵ to submit"
        } else {
            "Ctrl+Enter to submit"
        };
        let name = if self.is_draft {
            "Create draft PR"
        } else {
            "Create PR"
        };
        let (can_make, is_making) = (self.can_make(cx), self.is_making());
        let mark = is_making.then(|| loader(12.0, hsla(palette.theme.color.surface.card)));
        let shown = if can_make || is_making { 1.0 } else { 0.5 };
        let makes = main_button(name, palette)
            .opacity(shown)
            .when(!can_make, |button| button.cursor_default())
            .children(mark)
            .child(label(if is_making { "Creating…" } else { name }))
            .on_click(cx.listener(|this, _, window, cx| this.make(window, cx)));
        let cancel = quiet_button("Cancel", palette)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pt(px(12.0))
            .px(px(22.0))
            .pb(px(14.0))
            .border_t_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .child(
                div()
                    .flex_1()
                    .font_family(mono(cx))
                    .text_size(px(11.0))
                    .text_color(palette.ghost())
                    .child(label(KEYS)),
            )
            .child(cancel)
            .child(makes)
    }

    fn made(&self, made: &Made, palette: Palette, cx: &mut Context<Self>) -> Div {
        let green: Hsla = rgb(GREEN).into();
        let url = made.url.clone();
        let opens =
            quiet_button("Open in GitHub", palette).on_click(cx.listener(move |_, _, _, cx| {
                open_page(&url, cx);
                cx.emit(DismissEvent);
            }));
        let done = main_button("Done", palette)
            .child(label("Done"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.0))
            .py(px(36.0))
            .px(px(32.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(44.0))
                    .rounded_full()
                    .bg(green.opacity(0.12))
                    .text_color(green)
                    .child(icon(Icon::Check, 20.0)),
            )
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label("Pull request created")),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(palette.dim())
                    .child(label(format!("#{} opened on the remote.", made.number))),
            )
            .child(
                div()
                    .flex()
                    .mt(px(6.0))
                    .gap(px(8.0))
                    .child(opens)
                    .child(done),
            )
    }
}

fn main_button(name: &'static str, palette: Palette) -> Stateful<Div> {
    pressable(name, name)
        .gap(px(6.0))
        .py(px(7.0))
        .px(px(16.0))
        .rounded(px(7.0))
        .bg(palette.high())
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(palette.theme.color.surface.card))
}

fn quiet_button(name: &'static str, palette: Palette) -> Stateful<Div> {
    pressable(name, name)
        .py(px(6.0))
        .px(px(13.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(hsla(palette.theme.color.border.subtle))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.med())
        .hover(|button| button.text_color(palette.high()))
        .child(label(name))
}

/// Why it wasn't made.
fn wrong(why: SharedString) -> Div {
    let red: Hsla = rgb(RED).into();
    div()
        .flex()
        .items_start()
        .gap(px(8.0))
        .py(px(12.0))
        .px(px(14.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(red.opacity(0.35))
        .bg(red.opacity(0.08))
        .text_color(red)
        .child(
            div()
                .flex_none()
                .mt(px(2.0))
                .child(icon(Icon::CircleAlert, 12.0)),
        )
        .child(
            small_text(why, red)
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .line_height(relative(1.45)),
        )
}

impl Render for PullDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let view = window.viewport_size();
        let shadow = cast(gpui::black().opacity(0.5), [0.0, 24.0], 64.0, 0.0);
        let panel = div()
            .id("pull dialog")
            .role(Role::Dialog)
            .aria_label("Create pull request")
            .occlude()
            .relative()
            .flex()
            .flex_col()
            .w(px((f32::from(view.width) - 32.0).min(WIDTH)))
            .max_h(view.height * 0.88)
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            // A press on it isn't one on what is around it.
            .on_click(|_, _, cx| cx.stop_propagation());
        let panel = match &self.stands {
            Stands::Made(made) => {
                let made = made.clone();
                panel.child(self.made(&made, palette, cx))
            }
            _ => panel
                .child(self.head(palette, cx))
                .child(
                    div()
                        .id("fields")
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(self.fields(palette, window, cx)),
                )
                .child(self.foot(palette, cx)),
        };
        let comes = Animation::new(COMES).with_easing(curve(easing::EASE));
        let panel = panel.with_animation("comes", comes, |panel, time| {
            panel.opacity(time).top(px(3.0 * (1.0 - time)))
        });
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
            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                if enter.secondary {
                    cx.stop_propagation();
                    this.make(window, cx);
                }
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(DismissEvent);
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .on_click(cx.listener(|this, _, _, cx| this.pressed_beside(cx)))
            .child(panel)
    }
}
