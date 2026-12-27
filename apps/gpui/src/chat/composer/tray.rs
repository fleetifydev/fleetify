//! The line under the field: what the next message runs with, and the
//! branches the session works on (`git/branch-strip.tsx`).

use std::path::PathBuf;
use std::time::Duration;

use fleetify_desktop::git;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::agents::models::effort_label;
use fleetify_viewmodel::chat::branches::{cut_in_the_middle, place, Branch, Git, Place};
use gpui::{
    div, prelude::*, px, ClipboardItem, Context, Div, FontWeight, Hsla, MouseButton, ScrollEvent,
    Stateful, Task, Window,
};

use super::run_panel::usage_ring;
use super::{noted, Composer};
use crate::assets::Icon;
use crate::theme::{hsla, Palette};
use crate::ui::button::{faded, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::nudged;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// How often git is asked for the branches.
const ASKS: Duration = Duration::from_secs(5);
/// How long a copied name says so.
const COPIED: Duration = Duration::from_millis(1400);
/// How many letters of a branch show.
const LETTERS: usize = 32;

impl Composer {
    /// Asks git what the session's folder is on, again and again.
    pub(super) fn ask_git(&self, cx: &mut Context<Self>) -> Task<()> {
        let runtime = self.state.read(cx).runtime.clone();
        cx.spawn(async move |this, cx| loop {
            let folder = this.read_with(cx, |this, _| {
                let session = this.choices.session()?;
                let folder = session.worktree_path.as_deref();
                let folder = folder.filter(|folder| !folder.is_empty());
                Some(PathBuf::from(folder.unwrap_or(&session.project_path)))
            });
            let Ok(folder) = folder else { return };
            if let Some(folder) = folder.filter(|folder| !folder.as_os_str().is_empty()) {
                let asked = runtime.spawn(async move { git::get_context(&folder).await });
                let Ok(answer) = asked.await else { return };
                let text = |key: &str| answer[key].as_str().map(str::to_owned);
                let git = Git {
                    branch: text("branch"),
                    base: text("baseBranch"),
                };
                let told = this.update(cx, |this, cx| {
                    if this.git != git {
                        this.git = git;
                        cx.notify();
                    }
                });
                if told.is_err() {
                    return;
                }
            }
            cx.background_executor().timer(ASKS).await;
        })
    }

    pub(super) fn tray(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // What the agents selected on the map run with is on their cards.
        let runs_with = (!self.has_target()).then(|| self.runs_with(palette, window, cx));
        let session = self.choices.session();
        let session = session.filter(|_| self.hub.is_none());
        let place = session.and_then(|session| place(session, &self.git));
        let is_worktree = session.is_some_and(|session| {
            let folder = session.worktree_path.as_deref();
            folder.is_some_and(|folder| !folder.is_empty())
        });
        let place = place.map(|place| self.place(place, is_worktree, palette, window, cx));
        let line = nudged()
            .flex()
            .items_center()
            .gap(px(10.0))
            .pl(px(12.0))
            .pr(px(10.0))
            .children(runs_with)
            .children(place);
        div()
            .relative()
            .h(px(32.0))
            .border_t_1()
            .border_color(hsla(palette.theme.color.border.control))
            .child(line)
    }

    /// The button that says what runs the next message.
    fn runs_with(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_here = self.hub.is_none();
        let percent = if is_here { self.context().percent() } else { 0 };
        let is_open = self.is_run_panel_open();
        window.with_id("runs-with", |window| {
            let quick = Duration::from_millis(150);
            let hover = Hover::of("hover", window, cx);
            let on = hover.is_on(cx);
            let rest = if on { palette.low() } else { palette.dim() };
            let rest = faded("rest", rest, quick, window, cx);
            let strong = if on { palette.high() } else { palette.med() };
            let strong = faded("strong", strong, quick, window, cx);
            let wash = palette.fg(if on { 0.04 } else { 0.0 });
            let wash = faded("wash", wash, quick, window, cx);
            let dot = || div().opacity(0.5).child(label("·"));
            let mode = self.choices.mode().filter(|_| is_here);
            let mode = mode.map(|mode| mode.word().into_owned());
            let effort = effort_label(self.choices.effort()).to_owned();
            let title = "Model, effort, permissions and usage";
            let button = pressable("runs-with", title);
            // With the panel open, its name would lie over it.
            let button = if is_open {
                button
            } else {
                titled(button, title)
            };
            let button = button
                .flex_none()
                .gap(px(5.0))
                .h(px(24.0))
                .ml(px(-6.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .bg(wash)
                .text_size(px(sizes::S12))
                .text_color(rest)
                .on_hover(hover.listen())
                .child(
                    div()
                        .text_color(strong)
                        .child(label(self.choices.model.clone())),
                )
                .child(label(effort))
                .children(
                    mode.map(|mode| [dot(), div().child(label(mode))])
                        .into_iter()
                        .flatten(),
                )
                .when(percent > 0, |button| {
                    button
                        .child(dot())
                        .child(usage_ring(percent, 11.0, palette))
                        .child(label(format!("{percent}%")))
                })
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_run_panel(cx)))
                .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                    let by = event.delta.pixel_delta(px(20.0)).y;
                    if by != px(0.0) {
                        this.turn_effort(by > px(0.0), cx);
                        cx.stop_propagation();
                    }
                }));
            div()
                .relative()
                .flex_none()
                .children((is_open && is_here).then(|| noted(&self.opener)))
                .child(button)
        })
    }

    fn place(
        &self,
        place: Place,
        is_worktree: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let branches: Vec<_> = match place {
            Place::Base(branch) => {
                vec![self
                    .branch("base", branch, palette.dim(), palette, window, cx)
                    .into_any_element()]
            }
            Place::Own { branch, base } => vec![
                self.branch("own", branch, palette.low(), palette, window, cx)
                    .into_any_element(),
                div()
                    .flex_none()
                    .text_color(palette.ghost())
                    .opacity(0.35)
                    .child(icon(Icon::ArrowLeft, 10.0).stroke(1.75).turned(180.0))
                    .into_any_element(),
                self.branch("base", base, palette.dim(), palette, window, cx)
                    .into_any_element(),
            ],
        };
        let worktree = is_worktree.then(|| {
            let title = "This session works in an isolated git worktree — its file edits are \
                         separate from the source repo's working tree";
            titled(div().id("worktree"), title)
                .flex_none()
                .opacity(0.7)
                .child(icon(Icon::FolderGit, 12.0).stroke(1.9))
        });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.0))
            .min_h(px(24.0))
            .pl(px(10.0))
            .border_l_1()
            .border_color(palette.fg(0.08))
            .text_size(px(sizes::S11_5))
            .text_color(palette.dim())
            .children(worktree)
            .child(
                div()
                    .flex_none()
                    .opacity(0.55)
                    .child(icon(Icon::GitBranch, 12.0).stroke(1.85)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(2.0))
                    .children(branches),
            )
    }

    /// A branch's name, which can be copied.
    fn branch(
        &self,
        id: &'static str,
        branch: Branch,
        color: Hsla,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_copied = matches!(&self.copied, Some((name, _)) if *name == branch.name);
        window.with_id(id, |window| {
            let hover = Hover::of("hover", window, cx);
            let copy = (hover.is_on(cx) || is_copied).then(|| {
                let (title, shown, color) = if is_copied {
                    let shown = icon(Icon::Check, 10.0).stroke(2.2);
                    ("Copied".to_owned(), shown, palette.high())
                } else {
                    let shown = icon(Icon::Copy, 10.0).stroke(1.85);
                    (format!("Copy {}", branch.name), shown, palette.low())
                };
                let name = branch.name.clone();
                titled(pressable("copy", title.clone()), title)
                    .flex_none()
                    .p(px(1.0))
                    .text_color(color)
                    .child(shown)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, _, cx| this.copy_branch(&name, cx)))
            });
            let name = cut_in_the_middle(&branch.name, LETTERS);
            let pill = titled(div().id("name"), branch.name)
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(5.0))
                .max_w(px(320.0))
                .px(px(2.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .when(branch.is_faint, |pill| pill.opacity(0.55))
                .on_hover(hover.listen())
                .child(div().flex().min_w_0().child(label(name).cut()))
                .children(copy);
            div().id(id).flex().min_w_0().child(pill)
        })
    }

    fn copy_branch(&mut self, name: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(name.to_owned()));
        let forgets = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((name.to_owned(), forgets));
        cx.notify();
    }
}
