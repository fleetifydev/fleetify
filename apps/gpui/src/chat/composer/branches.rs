//! The branches the session works on, with the menus to change them
//! (`git/branch-strip.tsx`, `git/branch-picker-menu.tsx`).

use std::sync::Arc;
use std::time::Duration;

use fleetify_host::branches::{folder_of, Links, SessionBranches};
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::branches::{
    cut_in_the_middle, place, Branch, Doing, Place, Row, Side, Strip, Sync, WAITS,
};
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, AnyElement, ClipboardItem, Context, Div,
    Entity, Focusable as _, FontWeight, Hsla, MouseButton, SharedString, Stateful, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};

use fleetify_viewmodel::chat::pulls::Look;

use super::menus::{rising_over, Menu};
use super::pulls::{TIGHT, TIGHTER};
use super::setup::parts::bare;
use super::{noted, Composer, Open};
use crate::assets::{mono, Icon};
use crate::theme::{curve, hsla, Palette};
use crate::ui::button::pressable;
use crate::ui::field::field;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// How long a copied name says so.
const COPIED: Duration = Duration::from_millis(1400);
/// How many letters of a branch show.
const LETTERS: usize = 32;
/// How long it takes something new in the row to come in.
const COMES: Duration = Duration::from_millis(340);
/// How high a menu gets, and how wide what it says is.
const TALLEST: f32 = 380.0;
const SAYS: f32 = 268.0;
const RED: u32 = 0xf8_71_71_eb;

/// The branches of the session's folder.
pub(super) struct Branches {
    pub of: Option<Arc<SessionBranches>>,
    pub strip: Strip,
    /// The field for the name of another base, once it was asked for.
    naming: Option<Entity<InputState>>,
    /// The one whose name was just copied.
    copied: Option<(String, Task<()>)>,
    _follows: Task<()>,
}

impl Default for Branches {
    fn default() -> Self {
        Self {
            of: None,
            strip: Strip::default(),
            naming: None,
            copied: None,
            _follows: Task::ready(()),
        }
    }
}

impl Branches {
    /// The user is back at the app.
    pub(super) fn look_again(&self) {
        if let Some(of) = &self.of {
            of.look_again();
        }
    }
}

impl Composer {
    /// The branches of the session's folder, for what else shows them.
    pub fn session_branches(&self) -> Option<Arc<SessionBranches>> {
        self.branches.of.clone()
    }

    /// Follows the branches of the session's folder, which may be another.
    pub(super) fn follow_branches(&mut self, cx: &mut Context<Self>) {
        // Fleet works in no folder of the user's.
        let session = self.choices.session().filter(|_| self.hub.is_none());
        let folder = session.and_then(folder_of);
        let known = self.branches.of.as_deref().map(SessionBranches::folder);
        if folder.as_deref() == known {
            return;
        }
        let state = self.state.read(cx);
        let links = Links {
            chat: self.chat.clone(),
            sessions: state.vm.clone(),
            client: state.client.clone(),
            github: state.github.clone(),
            services: state.services.clone(),
            runtime: state.runtime.clone(),
        };
        let of = session.and_then(|session| SessionBranches::of(session, links));
        let mut now = of.as_deref().map(SessionBranches::watch);
        let strip = of.as_deref().map(SessionBranches::now).unwrap_or_default();
        let follows = cx.spawn(async move |this, cx| {
            let Some(now) = &mut now else { return };
            while now.changed().await.is_ok() {
                let strip = now.borrow_and_update().clone();
                let told = this.update(cx, |this, cx| {
                    // What was picked is done.
                    if strip.menu.is_none() && this.has_branches_open() {
                        this.open = None;
                    }
                    this.branches.strip = strip;
                    this.shut_pulls();
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
        if self.has_branches_open() || self.has_pulls_open() {
            self.open = None;
        }
        self.branches = Branches {
            of,
            strip,
            _follows: follows,
            ..Branches::default()
        };
    }

    fn has_branches_open(&self) -> bool {
        matches!(self.open, Some(Open::Menu(Menu::Branches)))
    }

    /// Opens the menu of `side`, or closes it.
    fn turn_branches(&mut self, side: Side, cx: &mut Context<Self>) {
        let Some(of) = &self.branches.of else { return };
        let open = self.branches.strip.menu.as_ref().map(|menu| menu.side);
        self.branches.naming = None;
        if self.has_branches_open() && open == Some(side) {
            of.close();
            return self.close_menu(cx);
        }
        of.open(side);
        self.branches.strip = of.now();
        self.open = Some(Open::Menu(Menu::Branches));
        cx.notify();
    }

    /// Takes the field for another base away. False when there is none.
    pub(super) fn stop_naming(&mut self, cx: &mut Context<Self>) -> bool {
        let was_naming = self.has_branches_open() && self.branches.naming.take().is_some();
        if was_naming {
            cx.notify();
        }
        was_naming
    }

    /// The field goes with its menu, and leaves the keyboard to the message.
    pub(super) fn settle_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_branches_open() {
            return;
        }
        if let Some(name) = self.branches.naming.take() {
            if name.focus_handle(cx).is_focused(window) {
                self.focus(window, cx);
            }
        }
    }

    fn name_base(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = field("e.g. release-v3", window, cx);
        cx.subscribe(&name, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.pin_base(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        name.focus_handle(cx).focus(window, cx);
        self.branches.naming = Some(name);
        cx.notify();
    }

    fn pin_base(&self, cx: &mut Context<Self>) {
        let (of, name) = (&self.branches.of, &self.branches.naming);
        if let (Some(of), Some(name)) = (of, name) {
            of.pin(&name.read(cx).value());
        }
    }

    /// Does something that changes the files of the folder, unless the agent is
    /// at them.
    pub(super) fn change_branches(&self, act: impl FnOnce(&SessionBranches)) {
        if let Some(of) = self.branches.of.as_ref().filter(|_| !self.is_running()) {
            act(of);
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.seen.turn.running
    }

    // ── The row ──

    /// Where the session works. `None` when there is nothing to say.
    pub(super) fn place(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        // Until something was said there is a row for it over the composer.
        let shows = self.hub.is_none() && !self.is_unset;
        let session = self.choices.session().filter(|_| shows)?;
        // One whose folder isn't on this computer has none to show.
        self.branches.of.as_ref()?;
        let strip = &self.branches.strip;
        let place = place(session, &strip.git)?;
        // One that isn't started picks its branch over the composer.
        let is_started = !self.choices.is_draft();
        let opens = is_started && strip.git.has_menus();
        let mut name = |side, branch, color| {
            let name = self.branch(side, branch, color, opens, palette, window, cx);
            name.into_any_element()
        };
        let names: Vec<_> = match place {
            Place::Base(branch) => vec![name(Side::Base, branch, palette.dim())],
            Place::Own { branch, .. } if self.width < TIGHTER => {
                vec![name(Side::Own, branch, palette.low())]
            }
            Place::Own { branch, base } => vec![
                name(Side::Own, branch, palette.low()),
                div()
                    .flex_none()
                    .text_color(palette.ghost())
                    .opacity(0.35)
                    .child(icon(Icon::ArrowLeft, 10.0).stroke(1.75).turned(180.0))
                    .into_any_element(),
                name(Side::Base, base, palette.dim()),
            ],
        };
        let is_open = opens && self.has_branches_open();
        let names = div()
            .relative()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(4.0))
            .py(px(1.0))
            .px(px(2.0))
            .children(is_open.then(|| noted(&self.opener)))
            .children(names)
            .children(is_open.then(|| self.branch_menu(palette, cx)).flatten());
        let has_room = self.width >= TIGHTER;
        let counts = strip.counts().filter(|_| is_started && has_room);
        let counts = counts.map(|counts| self.counts(counts, palette, cx));
        let sync = strip.sync().filter(|_| is_started && has_room);
        let sync = sync.map(|sync| self.sync(sync, palette, cx));
        let worktree = strip.is_worktree.then(|| {
            let title = "This session works in an isolated git worktree — its file edits are \
                         separate from the source repo's working tree";
            titled(div().id("worktree"), title)
                .flex_none()
                .opacity(0.7)
                .child(icon(Icon::FolderGit, 12.0).stroke(1.9))
        });
        let look = is_started.then(|| Look::of(strip, session, self.is_running()));
        let look = look.unwrap_or_default();
        let glyph = look.chip.is_none().then(|| {
            div()
                .flex_none()
                .opacity(0.55)
                .child(icon(Icon::GitBranch, 12.0).stroke(1.85))
        });
        let chip = self.pull_chip(&look, palette, cx);
        let has_counts = counts.is_some();
        let review = self.review(&look, palette, cx);
        let making = self.making(&look, has_counts, palette, cx);
        let pull = self.pull_actions(&look, palette, cx);
        let row = div()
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
            .children(glyph)
            .children(chip)
            .child(names)
            .children(counts)
            .children(worktree)
            .child(div().flex_1())
            .children(sync)
            .children(review)
            .children(making)
            .children(pull.map(|pull| pull.ml(px(2.0))));
        Some(row)
    }

    /// A branch's name, which opens its menu and can be copied.
    #[expect(clippy::too_many_arguments, reason = "it is drawn from all of them")]
    fn branch(
        &self,
        side: Side,
        branch: Branch,
        color: Hsla,
        opens: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = match side {
            Side::Own => "own",
            Side::Base => "base",
        };
        let copied = self.branches.copied.as_ref();
        let is_copied = copied.is_some_and(|(name, _)| *name == branch.name);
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
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.copy_branch(&name, cx);
                    }))
            });
            let name = cut_in_the_middle(&branch.name, LETTERS);
            let pill = if opens {
                pressable("name", format!("{}: {}", side.title(), branch.name))
                    .rounded(px(5.0))
                    .hover(|pill| pill.bg(palette.fg(0.04)))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, _, cx| this.turn_branches(side, cx)))
            } else {
                div().id("name").flex().items_center()
            };
            let pill = titled(pill, branch.name)
                .min_w_0()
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
                this.branches.copied = None;
                cx.notify();
            });
        });
        self.branches.copied = Some((name.to_owned(), forgets));
        cx.notify();
    }

    /// The lines the branch changes, which open the changes.
    fn counts(
        &self,
        (plus, minus): (u64, u64),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = format!("{plus} lines added, {minus} removed. Open the changes");
        let count = |sign: &str, count: u64, color: u32| {
            let count = (count > 0).then(|| label(format!("{sign}{count}")).tabular());
            count.map(|count| div().text_color(gpui::rgb(color)).child(count))
        };
        let button = titled(pressable("counts", title.clone()), title)
            .flex_none()
            .gap(px(4.0))
            .h(px(22.0))
            .mx(px(-1.0))
            .px(px(5.0))
            .rounded(px(6.0))
            .hover(|button| button.bg(palette.fg(0.06)))
            .children(count("+", plus, 0x4a_be_7d))
            .children(count("−", minus, 0xf0_6e_6e))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, cx| {
                let session = this.session.clone();
                this.state
                    .update(cx, |state, cx| state.show_branch_changes(session, cx));
            }));
        coming(button, "counts come")
    }

    /// The button that brings the base up to its remote.
    fn sync(&self, sync: Sync, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let is_free = !self.is_running() && self.branches.strip.doing.is_none();
        let hint = if self.is_running() {
            WAITS.to_owned()
        } else {
            sync.hint
        };
        let shown = if sync.is_running {
            loader(11.0, palette.low()).into_any_element()
        } else {
            icon(Icon::RefreshCw, 11.0).stroke(1.85).into_any_element()
        };
        let button = titled(pressable("sync", sync.says.clone()), hint)
            .flex_none()
            .gap(px(5.0))
            .text_size(px(sizes::S12))
            .text_color(palette.low())
            .map(|button| {
                if is_free {
                    button.hover(|button| button.text_color(palette.high()))
                } else {
                    button.opacity(0.5).cursor_default()
                }
            })
            .child(shown)
            .children((self.width >= TIGHT).then(|| label(sync.says)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, _| this.change_branches(SessionBranches::sync)));
        coming(button, "sync comes")
    }

    // ── The menus ──

    fn branch_menu(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let strip = &self.branches.strip;
        let menu = strip.menu.as_ref()?;
        let head = div()
            .pt(px(6.0))
            .px(px(9.0))
            .pb(px(5.0))
            .text_size(px(sizes::S11))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.dim())
            .child(label(menu.side.title()));
        let says = |says: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .py(px(12.0))
                .px(px(14.0))
                .text_size(px(sizes::S12))
                .text_color(palette.low())
                .child(label(says))
        };
        let base = strip.git.base.as_deref();
        let rows = match strip.rows() {
            None => vec![says("Loading branches…").into_any_element()],
            Some(rows) if rows.is_empty() => vec![says(menu.side.empty()).into_any_element()],
            Some(rows) => {
                let rows = rows.into_iter().map(|row| {
                    let is_base = base == Some(&*row.name);
                    self.branch_row(menu.side, row, is_base, palette, cx)
                });
                rows.collect()
            }
        };
        let rows = div()
            .id("branches")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .children(rows);
        let foot = div()
            .flex_none()
            .mt(px(4.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(palette.fg(0.07))
            .child(match (menu.side, &self.branches.naming) {
                (Side::Own, _) => self.new_branch_row(palette, cx),
                (Side::Base, Some(name)) => self.base_field(name, palette, cx),
                (Side::Base, None) => {
                    let plus = icon(Icon::Plus, 13.0).stroke(2.2).into_any_element();
                    let says = "Create new main branch";
                    line(says, says, plus, strip.doing.is_none(), palette)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.branches.strip.doing.is_none() {
                                this.name_base(window, cx);
                            }
                        }))
                        .into_any_element()
                }
            });
        let trouble = menu.trouble.clone().map(|why| {
            div()
                .flex_none()
                .pt(px(6.0))
                .px(px(10.0))
                .pb(px(8.0))
                .text_size(px(sizes::S11))
                .text_color(gpui::rgba(RED))
                .child(paragraph(why).within(px(SAYS)))
        });
        let shown = self
            .menu("branch-menu", palette, cx)
            .left_0()
            .flex()
            .flex_col()
            .max_h(px(TALLEST))
            .child(head)
            .child(rows)
            .child(foot)
            .children(trouble);
        Some(rising_over(shown, 26.0, palette))
    }

    fn branch_row(
        &self,
        side: Side,
        row: Row,
        is_base: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_idle = self.branches.strip.doing.is_none();
        let waits = side == Side::Own && !row.is_current && self.is_running();
        let shown = if row.is_coming {
            loader(11.0, palette.dim()).into_any_element()
        } else {
            let mark = if is_base {
                Icon::GitMerge
            } else {
                Icon::GitBranch
            };
            icon(mark, 11.0).into_any_element()
        };
        let name = SharedString::from(row.name.clone());
        let line = line(name.clone(), name, shown, is_idle && !waits, palette)
            .when(row.is_current, |line| {
                line.text_color(palette.high())
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        div()
                            .flex_none()
                            .text_color(palette.dim())
                            .child(icon(Icon::Check, 11.0)),
                    )
            })
            .children(row.pull.map(|number| pull_badge(number, palette)))
            .on_click(cx.listener(move |this, _, _, cx| {
                // The others come from the base: nobody goes to it from here.
                if side == Side::Base || row.is_current {
                    this.close_menu(cx);
                } else {
                    this.change_branches(|branches| branches.switch(&row.name));
                }
            }));
        if waits {
            return titled(line, WAITS).into_any_element();
        }
        line.into_any_element()
    }

    fn new_branch_row(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let strip = &self.branches.strip;
        let is_free = strip.doing.is_none() && !self.is_running();
        let (says, shown) = if strip.doing == Some(Doing::Creating) {
            let shown = loader(11.0, palette.dim()).into_any_element();
            ("Creating branch…", shown)
        } else {
            let shown = icon(Icon::Plus, 12.0).stroke(2.2).into_any_element();
            ("Create new branch", shown)
        };
        let line = line("new branch", says, shown, is_free, palette).on_click(cx.listener(
            |this, _, _, _| {
                let title = this.choices.session().map(|session| &*session.title);
                let title = title.unwrap_or_default();
                this.change_branches(|branches| branches.create(title));
            },
        ));
        if self.is_running() {
            return titled(line, WAITS).into_any_element();
        }
        line.into_any_element()
    }

    /// The field for the name of another base, with its button.
    fn base_field(
        &self,
        name: &Entity<InputState>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let doing = self.branches.strip.doing.as_ref();
        let is_pinning = doing == Some(&Doing::Pinning);
        let can_pin = doing.is_none() && !name.read(cx).value().trim().is_empty();
        let ground = hsla(palette.theme.color.surface.page);
        let field = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(palette.fg(0.12))
            .bg(palette.fg(0.04))
            .font_family(mono(cx))
            .text_color(palette.high())
            .child(bare(name, 12.5, palette, cx));
        let button = pressable("pin", "Pin")
            .flex_none()
            .gap(px(5.0))
            .h(px(28.0))
            .px(px(11.0))
            .rounded(px(5.0))
            .bg(palette.high())
            .text_size(px(sizes::S11_5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ground)
            .when(!can_pin, |button| button.opacity(0.55).cursor_default())
            .children(is_pinning.then(|| loader(11.0, ground)))
            .child(label("Pin"))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, cx| this.pin_base(cx)));
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .py(px(6.0))
            .px(px(8.0))
            .child(field)
            .child(button)
            .into_any_element()
    }
}

/// A line of a menu.
fn line(
    id: impl Into<SharedString>,
    says: impl Into<SharedString>,
    shown: AnyElement,
    is_free: bool,
    palette: Palette,
) -> Stateful<Div> {
    let says = says.into();
    pressable(id.into(), says.clone())
        .w_full()
        .flex_none()
        .min_h(px(30.0))
        .gap(px(9.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .text_size(px(sizes::S12_5))
        .text_color(palette.med())
        .map(|line| {
            if is_free {
                line.hover(|line| line.bg(palette.fg(0.06)).text_color(palette.high()))
            } else {
                line.opacity(0.5).cursor_default()
            }
        })
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(div().flex_none().text_color(palette.dim()).child(shown))
        .child(div().flex().flex_1().min_w_0().child(label(says).cut()))
}

/// Says that a branch has an open pull request.
fn pull_badge(number: u64, palette: Palette) -> Stateful<Div> {
    let color = gpui::rgb(palette.pick(0x4a_de_80, 0x1a_7f_37));
    titled(div().id("pull"), format!("PR #{number} · OPEN"))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.0))
        .py(px(2.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(gpui::rgba(0x4a_de_80_24))
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(icon(Icon::GitPullRequest, 9.0))
        .child(label(format!("#{number}")))
}

/// Lets something new in the row come in from the right.
pub(super) fn coming(button: Stateful<Div>, name: &'static str) -> AnyElement {
    let comes = Animation::new(COMES).with_easing(curve(easing::GLIDE));
    button
        .relative()
        .with_animation(name, comes, |button, time| {
            button.opacity(time).left(px(6.0 * (1.0 - time)))
        })
        .into_any_element()
}
