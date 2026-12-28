//! The pull requests of the session's repository in the row under the composer
//! (`git/pr-switcher-chip.tsx`, `git/pr-checks-indicator.tsx`,
//! `git/pr-checks-popover.tsx` and the merging in `git/branch-strip.tsx`).

use std::time::Duration;

use fleetify_host::branches::SessionBranches;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::branches::GitKey;
use fleetify_viewmodel::chat::pulls::{
    Asking, Button, Check, Cluster, Look, Merged, Outcome, PullRow, Standing, Tally,
};
use gpui::{
    div, prelude::*, px, svg, Animation, AnimationExt as _, AnyElement, BoxShadow, Context, Div,
    FontWeight, Hsla, MouseButton, MouseDownEvent, SharedString, Stateful, Window,
};

use super::branches::coming;
use super::menus::{rising_over, Menu};
use super::{noted, pull_dialog, review_dialog, Composer, Open};
use crate::assets::{mono, Icon};
use crate::state::open_page;
use crate::theme::{hsla, Palette};
use crate::ui::button::pressable;
use crate::ui::dialog::Question as Asked;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const GREEN: u32 = 0x40_b4_78;
/// How wide the composer has to be for the buttons of the row to have words, and
/// for more than the session's own branch and what matters most to show.
pub(super) const TIGHT: f32 = 760.0;
pub(super) const TIGHTER: f32 = 480.0;
/// How high the lists get, and how far over the row they stand.
const TALLEST: f32 = 320.0;
const OVER: f32 = 27.0;

fn color_of(standing: Standing, palette: Palette) -> Hsla {
    match standing {
        Standing::Draft => palette.dim(),
        Standing::Failing => gpui::rgb(0xf8_71_71).into(),
        Standing::Conflict => gpui::rgb(0xfb_92_3c).into(),
        Standing::Pending => gpui::rgb(0xfb_bf_24).into(),
        Standing::Open => gpui::rgb(GREEN).into(),
    }
}

fn is_red(palette: Palette) -> Hsla {
    hsla(palette.theme.color.error.text)
}

impl Composer {
    pub(super) fn has_pulls_open(&self) -> bool {
        let open = match &self.open {
            Some(Open::Menu(menu)) => menu,
            _ => return false,
        };
        matches!(
            open,
            Menu::Pulls | Menu::Checks | Menu::Merging(_) | Menu::Making | Menu::MoreMaking
        )
    }

    /// Closes what is open of one that is gone, or can't be merged any more.
    pub(super) fn shut_pulls(&mut self) {
        let Some(Open::Menu(open)) = &self.open else {
            return;
        };
        let look = || self.look();
        let is_there = match open {
            Menu::Pulls => look().chip.is_some(),
            Menu::Checks => look()
                .cluster
                .is_some_and(|cluster| cluster.tally.is_some()),
            Menu::Merging(number) => self.can_merge(*number),
            Menu::Making | Menu::MoreMaking => {
                look().making.is_some_and(|making| making.button.can_press)
            }
            _ => return,
        };
        if !is_there {
            self.open = None;
        }
    }

    fn look(&self) -> Look {
        let session = self.choices.session();
        let look =
            session.map(|session| Look::of(&self.branches.strip, session, self.is_running()));
        look.unwrap_or_default()
    }

    /// Asks whether a pull request is to be made of the branch, if one can be.
    pub fn ask_pull(&mut self, cx: &mut Context<Self>) {
        let making = self.look().making;
        if making.is_some_and(|making| making.button.can_press) {
            self.open = Some(Open::Menu(Menu::Making));
            cx.notify();
        }
    }

    /// Does what a key of git means for the folder of the session.
    pub fn git_key(&mut self, key: GitKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(of) = self.branches.of.clone() else {
            return;
        };
        match key {
            GitKey::Pull => self.change_branches(SessionBranches::pull_base),
            GitKey::OpenPull => of.open_page(),
            GitKey::Merge => match self.look().merges() {
                Ok(number) => {
                    self.open = Some(Open::Menu(Menu::Merging(number)));
                    cx.notify();
                }
                Err(why) => self.chat.note_error(&why),
            },
            GitKey::Push => {
                let Some(asked) = of.now().git.push_question() else {
                    let why = "There is no branch here that could be pushed.";
                    return self.chat.note_error(why);
                };
                let question = Asked {
                    title: asked.title.into(),
                    message: Some(asked.says.into()),
                    agree: asked.agrees.into(),
                    ..Asked::default()
                };
                let overlays = self.state.read(cx).overlays.clone();
                overlays.update(cx, |overlays, cx| {
                    overlays.ask(question, move |_, _, _| of.commit_and_push(), window, cx);
                });
            }
        }
    }

    pub(super) fn is_menu_open(&self, which: Menu) -> bool {
        matches!(&self.open, Some(Open::Menu(open)) if *open == which)
    }

    fn with_pulls(&self, act: impl FnOnce(&SessionBranches)) {
        if let Some(of) = &self.branches.of {
            act(of);
        }
    }

    // ── Which one ──

    /// The one that shows, with the list of all that are open.
    pub(super) fn pull_chip(
        &self,
        look: &Look,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let chip = look.chip.as_ref()?;
        let color = color_of(chip.standing, palette);
        let ground = match chip.standing {
            Standing::Draft => palette.fg(0.06),
            _ => color.opacity(0.13),
        };
        let is_open = self.is_menu_open(Menu::Pulls);
        let turned = if is_open { 180.0 } else { 0.0 };
        let button = titled(pressable("pull", "Switch pull request"), chip.hint.clone())
            .flex_none()
            .gap(px(4.0))
            .py(px(1.5))
            .px(px(7.0))
            .rounded_full()
            .bg(ground)
            .hover(|chip| chip.opacity(0.85))
            .font_family(mono(cx))
            .text_size(px(sizes::S11_5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.med())
            .child(
                div()
                    .flex_none()
                    .text_color(color)
                    .child(icon(Icon::GitPullRequest, 11.0).stroke(2.0)),
            )
            .child(label(format!("#{}", chip.number)))
            .when(self.width >= TIGHT, |button| {
                let word = div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(label(chip.standing.word()));
                button
                    .child(div().opacity(0.4).child(label("·")))
                    .child(word)
            })
            .child(
                div()
                    .flex_none()
                    .opacity(0.6)
                    .child(icon(Icon::ChevronDown, 10.0).stroke(2.25).turned(turned)),
            )
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Pulls, cx)));
        let list = is_open.then(|| {
            let rows: Vec<_> = look
                .rows
                .iter()
                .map(|row| self.pull_row(row, palette, cx))
                .collect();
            let list = self
                .sheet("pulls", palette, cx)
                .left_0()
                .w(px(300.0))
                .p(px(4.0))
                .max_h(px(TALLEST))
                .overflow_y_scroll()
                .children(rows);
            rising_over(list, OVER, palette)
        });
        Some(
            div()
                .relative()
                .flex_none()
                .children(is_open.then(|| noted(&self.opener)))
                .child(button)
                .children(list),
        )
    }

    fn pull_row(&self, row: &PullRow, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let number = row.number;
        let color = color_of(row.standing, palette);
        let (word, ink, ground) = if row.is_draft {
            ("DRAFT", palette.low(), palette.fg(0.08))
        } else {
            let green: Hsla = gpui::rgb(GREEN).into();
            ("OPEN", green, green.opacity(0.13))
        };
        let badge = div()
            .flex_none()
            .py(px(1.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .bg(ground)
            .text_size(px(9.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink)
            .child(label(word).spacing(0.04));
        let title = format!("Open #{number} on GitHub");
        let opens = titled(pressable("open", title.clone()), title)
            .flex_none()
            .p(px(2.0))
            .text_color(palette.dim())
            .hover(|opens| opens.text_color(palette.high()))
            .child(icon(Icon::ExternalLink, 10.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.with_pulls(|pulls| pulls.open_pull(number));
                this.close_menu(cx);
            }));
        let id = SharedString::from(format!("pull {number}"));
        list_row(id, format!("#{number} {}", row.name), palette)
            .gap(px(8.0))
            .px(px(8.0))
            .rounded(px(5.0))
            .hover(|row| row.bg(palette.fg(0.06)))
            .child(div().flex_none().size(px(6.0)).rounded_full().bg(color))
            .child(
                div()
                    .flex_none()
                    .font_family(mono(cx))
                    .text_size(px(sizes::S11_5))
                    .text_color(palette.med())
                    .child(label(format!("#{number}"))),
            )
            .child(badge)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(sizes::S11_5))
                    .text_color(palette.low())
                    .child(label(row.name.clone()).cut()),
            )
            .children(row.is_shown.then(|| {
                div()
                    .flex_none()
                    .text_color(palette.med())
                    .child(icon(Icon::Check, 11.0).stroke(2.5))
            }))
            .child(opens)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.with_pulls(|pulls| pulls.pick_pull(number));
                this.close_menu(cx);
            }))
    }

    // ── What can be done with it ──

    pub(super) fn pull_actions(
        &self,
        look: &Look,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let is_tight = self.width < TIGHT;
        let mut parts: Vec<AnyElement> = Vec::new();
        if look.is_checking {
            let checking = titled(div().id("checking"), "Checking PR status…")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .text_size(px(sizes::S12))
                .text_color(palette.low())
                .child(loader(11.0, palette.low()))
                .children((!is_tight).then(|| label("Checking…")));
            parts.push(checking.into_any_element());
        }
        if let Some(merged) = &look.merged {
            parts.extend(self.after_merging(merged, palette, cx));
        }
        if let Some(cluster) = &look.cluster {
            parts.extend(self.cluster(cluster, palette, cx));
        }
        if let Some(number) = look.closed {
            let says = format!("Closed · #{number}");
            let closed = action("closed", says.clone(), says, true, None, palette)
                .child_before(icon(Icon::X, 11.0).into_any_element())
                .into_element(is_tight)
                .on_click(cx.listener(move |this, _, _, _| {
                    this.with_pulls(|pulls| pulls.open_pull(number));
                }));
            parts.push(closed.into_any_element());
        }
        (!parts.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .children(parts)
        })
    }

    fn cluster(
        &self,
        cluster: &Cluster,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (number, is_tight) = (cluster.number, self.width < TIGHT);
        let title = format!("Open #{number} on GitHub");
        let opens = action(
            "open pull",
            format!("Open · #{number}"),
            title,
            true,
            None,
            palette,
        )
        .child_after(
            icon(Icon::ExternalLink, 11.0)
                .stroke(1.85)
                .into_any_element(),
        )
        .into_element(is_tight)
        .on_click(cx.listener(move |this, _, _, _| {
            this.with_pulls(|pulls| pulls.open_pull(number));
        }));
        let ring = cluster
            .tally
            .map(|tally| self.checks_ring(number, tally, palette, cx));
        let which = Menu::Merging(number);
        let is_open = self.is_menu_open(which);
        let merges = self
            .merge_button(&cluster.button, palette)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.can_merge(number) {
                    this.toggle_menu(which, cx);
                }
            }));
        let asks = is_open
            .then(|| self.merge_card(number, palette, cx))
            .flatten();
        let merges = div()
            .relative()
            .flex_none()
            .children(is_open.then(|| noted(&self.opener)))
            .child(merges)
            .children(asks);
        // The list of all has it too.
        let is_needed = self.width >= TIGHTER || self.branches.strip.is_worktree;
        let opens = is_needed.then(|| coming(opens, "open comes"));
        let mut parts: Vec<_> = opens.into_iter().collect();
        parts.extend(ring);
        parts.push(merges.into_any_element());
        parts
    }

    fn can_merge(&self, number: u64) -> bool {
        let look = self.look();
        let cluster = look.cluster.filter(|cluster| cluster.number == number);
        cluster.is_some_and(|cluster| cluster.button.can_press)
    }

    fn merge_button(&self, button: &Button, palette: Palette) -> Stateful<Div> {
        let is_tight = self.width < TIGHT;
        let shown = if button.is_busy {
            loader(11.0, purple(palette, false)).into_any_element()
        } else {
            icon(Icon::GitMerge, 11.0).into_any_element()
        };
        let colors = (purple(palette, false), purple(palette, true));
        action(
            "merge",
            button.says.clone(),
            button.hint.clone(),
            button.can_press,
            Some(colors),
            palette,
        )
        .child_after(shown)
        .into_element(is_tight)
    }

    /// Asks before it is merged.
    fn merge_card(
        &self,
        number: u64,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let asking = Asking::of(&self.branches.strip, number)?;
        let resolves = asking.agrees != "Merge";
        let question = Question {
            title: asking.title,
            name: Some(asking.name),
            branches: format!("{} → {}", asking.head, asking.base),
            says: asking.says,
            agrees: asking.agrees,
            color: purple(palette, false),
            ink: gpui::rgb(palette.pick(0x0b_0b_0b, 0xff_ff_ff)).into(),
        };
        let act = move |pulls: &SessionBranches| {
            if resolves {
                pulls.resolve_pull();
            } else {
                pulls.merge_pull(number);
            }
        };
        Some(self.asking_card(question, act, palette, cx))
    }

    /// A question over the row, and what is done on a yes.
    fn asking_card(
        &self,
        question: Question,
        act: impl Fn(&SessionBranches) + 'static,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = |id: &'static str, says: &'static str| {
            pressable(id, says)
                .py(px(4.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .text_size(px(sizes::S12))
                .child(label(says))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        };
        let cancel = button("cancel", "Cancel")
            .border_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .text_color(palette.low())
            .hover(|cancel| cancel.text_color(palette.high()))
            .on_click(cx.listener(|this, _, _, cx| this.close_menu(cx)));
        let agree = button("agree", question.agrees)
            .bg(question.color)
            .font_weight(FontWeight::MEDIUM)
            .text_color(question.ink)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_menu(cx);
                this.with_pulls(&act);
            }));
        let within = px(272.0);
        let name = question.name.map(|name| {
            div()
                .text_color(palette.med())
                .child(paragraph(name).within(within))
        });
        let branches = titled(div().id("branches"), question.branches.clone())
            .flex()
            .font_family(mono(cx))
            .child(label(question.branches).cut());
        let card = self
            .sheet("asking", palette, cx)
            .right_0()
            .w(px(300.0))
            .py(px(10.0))
            .px(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(sizes::S12))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(question.title)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .text_size(px(sizes::S11_5))
                    .text_color(palette.low())
                    .children(name)
                    .child(branches)
                    .child(paragraph(question.says).within(within)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.0))
                    .child(cancel)
                    .child(agree),
            );
        rising_over(card, OVER, palette)
    }

    // ── Making one ──

    /// Has the session's agent review what the branch changes.
    pub(super) fn review(
        &self,
        look: &Look,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let agent = look.reviewer.clone().filter(|_| self.width >= TIGHTER)?;
        let button = titled(
            pressable("review", "Review changes"),
            format!("Review with {agent}"),
        )
        .flex_none()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .text_size(px(sizes::S11_5))
        .text_color(palette.low())
        .hover(|button| button.bg(palette.fg(0.06)).text_color(palette.high()))
        .map(|button| {
            if self.width < TIGHT {
                button.child(icon(Icon::ScanEye, 12.0))
            } else {
                button.child(label("Review"))
            }
        })
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some(of) = this.branches.of.clone() {
                let asked = agent.clone();
                review_dialog::open(&this.state, &this.session, of, asked, window, cx);
            }
        }));
        Some(coming(button, "review comes"))
    }

    /// Makes one of the session's branch. Once there are changes to be seen
    /// beside it, it is the row's one button that has a ground.
    pub(super) fn making(
        &self,
        look: &Look,
        has_counts: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let making = look.making.as_ref()?;
        let button = &making.button;
        let can_press = button.can_press;
        let is_tight = self.width < TIGHT;
        let part = |id: &'static str, name: String, hint: String| {
            let color = if has_counts {
                palette.high()
            } else {
                palette.low()
            };
            titled(pressable(id, name), hint)
                .gap(px(5.0))
                .h(px(24.0))
                .rounded(px(7.0))
                .text_color(color)
                .map(|part| {
                    if can_press {
                        part.hover(|part| part.bg(palette.fg(0.06)).text_color(palette.high()))
                    } else {
                        part.cursor_default()
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        };
        let mark = if button.is_busy {
            Some(loader(10.0, palette.low()).into_any_element())
        } else {
            is_tight.then(|| icon(Icon::GitPullRequest, 12.0).into_any_element())
        };
        let makes = part("create", button.says.clone(), button.hint.clone())
            .px(px(8.0))
            .text_size(px(sizes::S11_5))
            .when(has_counts, |makes| makes.font_weight(FontWeight::MEDIUM))
            .children(mark)
            .children((!is_tight).then(|| label(button.says.clone())))
            .on_click(cx.listener(move |this, _, _, cx| {
                if can_press {
                    this.toggle_menu(Menu::Making, cx);
                }
            }));
        let is_more = self.is_menu_open(Menu::MoreMaking);
        let more = making.has_more.then(|| {
            let turned = if is_more { 180.0 } else { 0.0 };
            let name = "More create options";
            part("more ways", name.to_owned(), name.to_owned())
                .px(px(4.0))
                .when(has_counts, |more| {
                    more.border_l_1().border_color(palette.fg(0.08))
                })
                .child(icon(Icon::ChevronDown, 11.0).stroke(2.25).turned(turned))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if can_press {
                        this.toggle_menu(Menu::MoreMaking, cx);
                    }
                }))
        });
        let is_open = is_more || self.is_menu_open(Menu::Making);
        let over = is_open.then(|| {
            if is_more {
                return self.more_making(palette, cx);
            }
            let question = Question {
                title: "Create a pull request?".to_owned(),
                name: None,
                branches: format!("{} → {}", making.head, making.base),
                says: making.says.clone(),
                agrees: "Create PR",
                color: gpui::rgb(0x6e_a2_e4).into(),
                ink: gpui::rgb(0x0b_0b_0b).into(),
            };
            self.asking_card(question, SessionBranches::make_pull, palette, cx)
        });
        let shown = match (button.is_busy, can_press) {
            (true, _) => 0.7,
            (false, true) => 1.0,
            (false, false) => 0.5,
        };
        let pair = div()
            .id("making")
            .flex()
            .items_center()
            .rounded(px(7.0))
            .opacity(shown)
            .when(has_counts, |pair| pair.bg(palette.fg(0.08)))
            .child(makes)
            .children(more);
        Some(
            div()
                .relative()
                .flex_none()
                .children(is_open.then(|| noted(&self.opener)))
                .child(coming(pair, "making comes"))
                .children(over),
        )
    }

    fn more_making(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let row = |name: &'static str, is_draft: bool, cx: &mut Context<Self>| {
            list_row(name, name, palette)
                .gap(px(9.0))
                .px(px(10.0))
                .rounded(px(5.0))
                .text_size(px(sizes::S12_5))
                .hover(|row| row.bg(palette.fg(0.06)))
                .child(icon(Icon::GitPullRequest, 12.0))
                .child(label(name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_menu(cx);
                    if let Some(of) = this.branches.of.clone() {
                        pull_dialog::open(&this.state, of, is_draft, window, cx);
                    }
                }))
        };
        let custom = row("Create with custom title…", false, cx);
        let draft = row("Create draft PR", true, cx);
        let list = self
            .sheet("more-making", palette, cx)
            .right_0()
            .w(px(220.0))
            .p(px(4.0))
            .child(custom)
            .child(draft);
        rising_over(list, OVER, palette)
    }

    /// What there is to do once the branch's own was merged.
    fn after_merging(
        &self,
        merged: &Merged,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (number, is_tight) = (merged.number, self.width < TIGHT);
        let title = format!("Open #{number} on GitHub");
        let view = action("view pull", "View", title, true, None, palette)
            .child_after(
                icon(Icon::ExternalLink, 11.0)
                    .stroke(1.85)
                    .into_any_element(),
            )
            .into_element(is_tight)
            .on_click(cx.listener(move |this, _, _, _| {
                this.with_pulls(|pulls| pulls.open_pull(number));
            }));
        let starts = merged.starts.as_ref().map(|button| {
            let blue: Hsla = gpui::rgb(palette.pick(0x6e_a2_e4, 0x25_63_eb)).into();
            let shown = if button.is_busy {
                loader(11.0, blue).into_any_element()
            } else {
                icon(Icon::Check, 11.0).into_any_element()
            };
            let (says, hint) = (button.says.clone(), button.hint.clone());
            let can_press = button.can_press;
            let button = action(
                "next round",
                says,
                hint,
                can_press,
                Some((blue, blue)),
                palette,
            )
            .child_before(shown)
            .into_element(is_tight)
            .on_click(cx.listener(move |this, _, _, _| {
                if can_press {
                    this.with_pulls(SessionBranches::start_next_round);
                }
            }));
            coming(button, "next comes")
        });
        let mut parts = vec![coming(view, "view comes")];
        parts.extend(starts);
        parts
    }

    // ── Its checks ──

    fn checks_ring(
        &self,
        number: u64,
        tally: Tally,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_open = self.is_menu_open(Menu::Checks);
        let color = if tally.failed > 0 {
            is_red(palette)
        } else if tally.running > 0 {
            palette.med()
        } else {
            gpui::rgb(GREEN).into()
        };
        let ring = ring(tally.done(), color, palette);
        let ring = if tally.running > 0 && tally.failed == 0 {
            let pulses = Animation::new(Duration::from_millis(1400)).repeat();
            ring.with_animation("pulses", pulses, |ring, time| {
                let far = (time * std::f32::consts::TAU).cos().mul_add(0.5, 0.5);
                ring.opacity(0.6f32.mul_add(far, 0.4))
            })
            .into_any_element()
        } else {
            ring.into_any_element()
        };
        let button = titled(pressable("checks", tally.title()), tally.title())
            .flex_none()
            .justify_center()
            .size(px(22.0))
            .rounded_full()
            .when(is_open, |button| button.bg(palette.ghost()))
            .hover(|button| button.bg(palette.fg(0.08)))
            .child(ring)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Checks, cx)));
        let list = is_open
            .then(|| self.checks_list(number, tally, palette, cx))
            .flatten();
        div()
            .relative()
            .flex_none()
            .children(is_open.then(|| noted(&self.opener)))
            .child(button)
            .children(list)
            .into_any_element()
    }

    fn checks_list(
        &self,
        number: u64,
        tally: Tally,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let status = self.branches.strip.pulls.status(number)?;
        let page = status.checks_page();
        let line = hsla(palette.theme.color.border.subtle);
        let green: Hsla = gpui::rgb(GREEN).into();
        let counts = [
            (tally.passed, "passed", green),
            (tally.failed, "failing", is_red(palette)),
            (tally.running, "running", palette.med()),
        ];
        let mut head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.0))
            .py(px(9.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(line)
            .text_size(px(sizes::S11_5))
            .font_weight(FontWeight::SEMIBOLD);
        let counts = counts.into_iter().filter(|(count, _, _)| *count > 0);
        for (nth, (count, word, color)) in counts.enumerate() {
            if nth > 0 {
                head = head.child(div().text_color(palette.ghost()).child(label("·")));
            }
            let says = label(format!("{count} {word}"));
            head = head.child(div().text_color(color).child(says));
        }
        let rows = status.checks.iter().enumerate().map(|(nth, check)| {
            let to = check.url.clone().or_else(|| page.clone());
            self.check_row(nth, number, check, to, palette, cx)
        });
        let rows: Vec<_> = rows.collect();
        let foot = |id: &'static str, says: &'static str, shown: Icon| {
            list_row(id, says, palette)
                .gap(px(9.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .text_size(px(sizes::S12))
                .text_color(palette.med())
                .hover(|row| row.bg(palette.ghost()))
                .child(icon(shown, 12.0))
                .child(label(says))
        };
        let again = (!status.failed_runs().is_empty()).then(|| {
            let row = foot("again", "Re-run failed checks", Icon::RotateCw);
            row.on_click(cx.listener(move |this, _, _, _| {
                this.with_pulls(|pulls| pulls.run_again(number, None));
            }))
        });
        let all = page.map(|page| {
            let row = foot("all", "Open checks on GitHub", Icon::ExternalLink);
            row.on_click(cx.listener(move |this, _, _, cx| {
                open_page(&page, cx);
                this.close_menu(cx);
            }))
        });
        let has_foot = again.is_some() || all.is_some();
        let list = self
            .sheet("checks-list", palette, cx)
            .right_0()
            .w(px(256.0))
            .max_h(px(TALLEST))
            .rounded(px(9.0))
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .id("check rows")
                    .min_h_0()
                    .p(px(4.0))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .when(has_foot, |list| {
                list.child(
                    div()
                        .flex_none()
                        .p(px(4.0))
                        .border_t_1()
                        .border_color(line)
                        .children(again)
                        .children(all),
                )
            });
        Some(rising_over(list, OVER, palette))
    }

    fn check_row(
        &self,
        nth: usize,
        number: u64,
        check: &Check,
        to: Option<String>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mark = |shown: Icon, color: Hsla| {
            let shown = icon(shown, 13.0).stroke(2.5);
            div().flex_none().text_color(color).child(shown)
        };
        let mark = match check.outcome {
            Outcome::Passed => mark(Icon::Check, gpui::rgb(GREEN).into()),
            Outcome::Failed => mark(Icon::X, is_red(palette)),
            Outcome::Running => div().flex_none().child(loader(12.0, palette.med())),
        };
        let color = if check.outcome == Outcome::Running {
            palette.med()
        } else {
            palette.high()
        };
        let end = if check.can_run_again() {
            let name = check.name.clone();
            let title = format!("Re-run “{name}”");
            titled(pressable("again", title.clone()), title)
                .flex_none()
                .p(px(2.0))
                .rounded(px(4.0))
                .text_color(palette.dim())
                .hover(|again| again.text_color(palette.high()))
                .child(icon(Icon::RotateCw, 11.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.with_pulls(|pulls| pulls.run_again(number, Some(&name)));
                }))
                .into_any_element()
        } else {
            div()
                .flex_none()
                .text_color(palette.dim())
                .opacity(if to.is_some() { 0.45 } else { 0.0 })
                .child(icon(Icon::ExternalLink, 11.0).stroke(1.85))
                .into_any_element()
        };
        let title = match (&check.url, &to) {
            (Some(_), _) => format!("Open “{}” on GitHub", check.name),
            (None, Some(_)) => format!(
                "“{}” has no direct link yet — open the PR's checks on GitHub",
                check.name
            ),
            (None, None) => check.name.clone(),
        };
        let id = SharedString::from(format!("check {nth}"));
        titled(list_row(id, check.name.clone(), palette), title)
            .gap(px(9.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .when(to.is_some(), |row| row.hover(|row| row.bg(palette.ghost())))
            .child(mark)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(sizes::S12))
                    .text_color(color)
                    .child(label(check.name.clone()).cut()),
            )
            .child(end)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(to) = &to {
                    open_page(to, cx);
                    this.close_menu(cx);
                }
            }))
    }

    /// What the lists of this row are on.
    fn sheet(&self, id: &'static str, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let shadow = BoxShadow {
            color: gpui::black().opacity(0.42),
            offset: gpui::point(px(0.0), px(-8.0)),
            blur_radius: px(28.0),
            spread_radius: px(0.0),
            inset: false,
        };
        div()
            .id(id)
            .absolute()
            .occlude()
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Its own button closes it itself.
                if !this.opener.get().contains(&event.position) {
                    this.close_menu(cx);
                }
            }))
    }
}

/// What the user is asked over the row.
struct Question {
    title: String,
    name: Option<String>,
    branches: String,
    says: String,
    agrees: &'static str,
    color: Hsla,
    ink: Hsla,
}

/// What merges, at rest and under the pointer.
fn purple(palette: Palette, is_lit: bool) -> Hsla {
    let color = if is_lit {
        palette.pick(0xdd_d6_fe, 0xa7_8b_fa)
    } else {
        palette.pick(0xc4_b5_fd, 0x8b_5c_f6)
    };
    gpui::rgb(color).into()
}

fn list_row(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    pressable(id.into(), name)
        .w_full()
        .flex_none()
        .py(px(6.0))
        .text_color(palette.high())
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// A button of the row that looks like a link.
struct Action {
    base: Stateful<Div>,
    says: SharedString,
    before: Option<AnyElement>,
    after: Option<AnyElement>,
}

/// `colors` are those at rest and under the pointer, for one that stands out.
fn action(
    id: &'static str,
    says: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    can_press: bool,
    colors: Option<(Hsla, Hsla)>,
    palette: Palette,
) -> Action {
    let says = says.into();
    let (rest, lit) = colors.unwrap_or((palette.low(), palette.high()));
    let base = titled(pressable(id, says.clone()), hint)
        .flex_none()
        .gap(px(5.0))
        .text_size(px(sizes::S12))
        .text_color(rest)
        .when(colors.is_some(), |button| {
            button.font_weight(FontWeight::MEDIUM)
        })
        .map(|button| {
            if can_press {
                button.hover(|button| button.text_color(lit))
            } else {
                button.opacity(0.5).cursor_default()
            }
        })
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
    Action {
        base,
        says,
        before: None,
        after: None,
    }
}

impl Action {
    fn child_before(mut self, shown: AnyElement) -> Self {
        self.before = Some(shown);
        self
    }

    fn child_after(mut self, shown: AnyElement) -> Self {
        self.after = Some(shown);
        self
    }

    fn into_element(self, is_tight: bool) -> Stateful<Div> {
        self.base
            .children(self.before)
            .children((!is_tight).then(|| label(self.says)))
            .children(self.after)
    }
}

/// How far the checks are, as a ring.
fn ring(done: f32, color: Hsla, palette: Palette) -> Div {
    let around = std::f32::consts::TAU * 6.5;
    let circle = |more: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="15" height="15" viewBox="0 0 15 15" fill="none"><circle cx="7.5" cy="7.5" r="6.5" stroke="#000" stroke-width="2"{more}/></svg>"##
        )
    };
    let filled = around * done;
    let arc = circle(&format!(
        r#" stroke-linecap="round" stroke-dasharray="{filled} {around}" transform="rotate(-90 7.5 7.5)""#
    ));
    let whole = || svg().absolute().inset_0().size(px(15.0));
    let track = hsla(palette.theme.color.border.subtle).opacity(0.55);
    div()
        .relative()
        .flex_none()
        .size(px(15.0))
        .child(whole().data(circle("").as_bytes()).text_color(track))
        .when(done > 0.0, |ring| {
            ring.child(whole().data(arc.as_bytes()).text_color(color))
        })
}
