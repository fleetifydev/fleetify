//! The chip that says which branch a session starts on, and whether it gets a
//! worktree of its own.

use std::path::PathBuf;
use std::time::Duration;

use fleetify_client::protocol::RemoteBranches;
use fleetify_desktop::git;
use fleetify_viewmodel::draft::branches::{self, local_name, matching, Branches, Known};
use fleetify_viewmodel::draft::{is_on_this_machine, Draft};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, Entity, Focusable as _, FontWeight,
    SharedString, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use serde_json::Value;

use super::parts::{bare, heading, menu, quiet, row, wash, words, Is, TEXT};
use super::{typed, Open, Setup};
use crate::assets::Icon;
use crate::settings::parts::line;
use crate::theme::{hsla, Palette};
use crate::ui::button::faded;
use crate::ui::field::field;
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// How long after a folder was picked its branches are read.
const WAITS: Duration = Duration::from_millis(250);

/// The branches of a repository that isn't cloned yet.
struct There {
    url: String,
    /// `None` while they are read.
    answer: Option<Result<RemoteBranches, SharedString>>,
}

pub(super) struct BranchPart {
    /// Whether this computer has git. It counts as there until that is known.
    pub has_git: bool,
    here: Option<Branches>,
    is_reading: bool,
    /// The folder may not be a repository yet: it is made one before its
    /// branches are read.
    is_setting_up: bool,
    there: Option<There>,
    is_switching: bool,
    search: Entity<InputState>,
    _reads: Task<()>,
    _asks: Task<()>,
}

impl BranchPart {
    pub fn new(window: &mut Window, cx: &mut Context<Setup>) -> Self {
        let search = field("Search branches", window, cx);
        cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            has_git: true,
            here: None,
            is_reading: false,
            is_setting_up: false,
            there: None,
            is_switching: false,
            search,
            _reads: Task::ready(()),
            _asks: Task::ready(()),
        }
    }

    fn known<'a>(&'a self, draft: &Draft) -> Known<'a> {
        let repository = draft.repository();
        let there = self.there.as_ref();
        let there = there.filter(|there| repository.is_some_and(|own| own.url == there.url));
        let answer = there.and_then(|there| there.answer.as_ref());
        Known {
            has_git: self.has_git,
            here: self.here.as_ref(),
            there: answer.and_then(|answer| answer.as_ref().ok()),
            is_switching: self.is_switching,
        }
    }
}

/// What to do with a branch in the menu.
#[derive(Clone, Copy)]
enum Pick {
    /// Start from it, once the repository is cloned.
    Clone,
    /// Check out one that is here.
    Local,
    /// Check out one of a remote's.
    Remote,
}

impl Setup {
    pub(super) fn look_for_git(&mut self, cx: &mut Context<Self>) {
        let asked = self.state.read(cx).runtime.spawn(git::has_git());
        cx.spawn(async move |this, cx| {
            let Ok(answer) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.branches.has_git = answer["ok"] == true;
                if !this.branches.has_git {
                    this.set(|draft| draft.use_worktree(false), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the branches of the draft's folder. One that was picked just now
    /// `is_new`: it becomes a repository first, if it isn't one.
    pub(super) fn read_branches(&mut self, is_new: bool, cx: &mut Context<Self>) {
        if is_new {
            self.branches.here = None;
        } else if self.branches.is_setting_up {
            // That ends with reading them.
            return;
        }
        let folder = self.draft.as_ref().and_then(Draft::folder);
        let Some(folder) = folder.filter(|folder| is_on_this_machine(folder)) else {
            self.branches.is_reading = false;
            self.branches.is_setting_up = false;
            self.branches._reads = Task::ready(());
            return;
        };
        let folder = PathBuf::from(folder);
        let (runtime, name, email) = {
            let state = self.state.read(cx);
            let account = &state.account;
            let (name, email) = (account.own_name.clone(), account.email.clone());
            (state.runtime.clone(), name, email)
        };
        self.branches.is_reading = true;
        self.branches.is_setting_up = is_new;
        self.branches._reads = cx.spawn(async move |this, cx| {
            if is_new {
                cx.background_executor().timer(WAITS).await;
            }
            let read = runtime.spawn(async move {
                if is_new {
                    let ready = git::ensure_repo(&folder, name.as_deref(), email.as_deref()).await;
                    if let Some(error) = ready["error"].as_str() {
                        tracing::warn!(%error, "couldn't make a folder a repository");
                    }
                }
                git::list_branches(&folder).await
            });
            let said = read.await.unwrap_or(Value::Null);
            let _ = this.update(cx, |this, cx| {
                this.branches.is_reading = false;
                this.branches.is_setting_up = false;
                this.branches.here = Some(Branches::read(&said));
                cx.notify();
            });
        });
    }

    /// Reads the branches of the repository to clone, unless they are here.
    fn read_there(&mut self, cx: &mut Context<Self>) {
        let repository = self.draft.as_ref().and_then(Draft::repository);
        let Some(url) = repository.map(|repository| repository.url.clone()) else {
            return;
        };
        let had = self.branches.there.as_ref();
        if had.is_some_and(|had| had.url == url && !matches!(had.answer, Some(Err(_)))) {
            return;
        }
        self.branches.there = Some(There {
            url: url.clone(),
            answer: None,
        });
        let client = self.client(cx);
        let runtime = self.state.read(cx).runtime.clone();
        let asked = runtime.spawn(async move { client.remote_branches(&url).await });
        self.branches._asks = cx.spawn(async move |this, cx| {
            let answer = match asked.await {
                Ok(answer) => answer.map_err(|error| crate::draft::said(error).into()),
                Err(error) => Err(error.to_string().into()),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(there) = &mut this.branches.there {
                    there.answer = Some(answer);
                }
                cx.notify();
            });
        });
    }

    fn open_branches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.toggle(Open::Branches, cx) {
            return;
        }
        let search = self.branches.search.clone();
        search.update(cx, |search, cx| search.set_value("", window, cx));
        search.focus_handle(cx).focus(window, cx);
        if self.draft.as_ref().and_then(Draft::repository).is_some() {
            self.read_there(cx);
        } else {
            self.read_branches(false, cx);
        }
    }

    fn pick_branch(
        &mut self,
        branch: &str,
        pick: Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Pick::Clone = pick {
            self.set(|draft| draft.pick_branch(branch), cx);
            self.close(cx);
            return;
        }
        let here = self.branches.here.as_ref();
        let is_current = here.and_then(|here| here.current.as_deref()) == Some(branch);
        if self.branches.is_switching || is_current {
            self.close(cx);
            return;
        }
        let Some(folder) = self.draft.as_ref().and_then(Draft::folder) else {
            return;
        };
        let folder = PathBuf::from(folder);
        self.branches.is_switching = true;
        let (branch, to) = (branch.to_owned(), folder.clone());
        let runtime = self.state.read(cx).runtime.clone();
        let name = branch.clone();
        let asked = runtime.spawn(async move { git::checkout(&to, &name, false).await });
        cx.spawn_in(window, async move |this, cx| {
            let said = asked.await.unwrap_or(Value::Null);
            let _ = this.update_in(cx, |this, window, cx| {
                this.branches.is_switching = false;
                this.close(cx);
                cx.notify();
                let (title, shown) = match pick {
                    Pick::Remote => ("Couldn't check out", local_name(&branch)),
                    Pick::Local | Pick::Clone => ("Couldn't switch", &*branch),
                };
                if said["ok"] != true {
                    let why = said["error"].as_str().unwrap_or("Git didn't answer.");
                    return this.tell(title, why.to_owned(), window, cx);
                }
                // The user may have picked another folder meanwhile.
                let now = this.draft.as_ref().and_then(Draft::folder);
                if now.is_some_and(|now| folder == *now) {
                    if let Some(here) = &mut this.branches.here {
                        here.current = Some(shown.to_owned());
                    }
                    this.read_branches(false, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn branch_chip(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shown = branches::chip(draft, self.branches.known(draft));
        let can_have_worktree = self.branches.has_git && draft.is_ready();
        let is_open = self.is_open(Open::Branches);
        let is = Is {
            open: is_open,
            enabled: can_have_worktree,
            opens: false,
        };
        let shell = window.with_id("git", |window| {
            let hover = Hover::of("hover", window, cx);
            let wash = wash(is, &hover, palette, window, cx);
            let branch = quiet("branch", shown.name.clone(), shown.is_enabled, window, cx);
            let branch = if is_open {
                branch
            } else {
                titled(branch, shown.title)
            };
            let color = if shown.is_enabled {
                palette.high()
            } else {
                palette.dim()
            };
            let branch = branch
                .h_full()
                .gap(px(5.0))
                .pl(px(8.0))
                .pr(px(10.0))
                .when(!shown.is_enabled, |branch| branch.opacity(0.5))
                .text_color(color)
                .child(icon(Icon::GitBranch, 11.0))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .max_w(px(140.0))
                        .child(label(shown.name).cut()),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if shown.is_enabled {
                        this.open_branches(window, cx);
                    }
                }));
            let worktree = self.worktree(draft, can_have_worktree, palette, window, cx);
            div()
                .id("git")
                .flex()
                .items_center()
                .h(px(24.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .bg(wash)
                .text_size(px(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .on_hover(hover.listen())
                .child(branch)
                .child(div().w(px(1.0)).h_full().bg(palette.fg(0.12)))
                .child(worktree)
        });
        let open = is_open.then(|| {
            let content = self.branch_menu(draft, palette, window, cx);
            let menu = menu(
                "branches-menu",
                300.0,
                content,
                &self.menu_at,
                palette,
                window,
            );
            // Over the card with the last folder.
            self.over_page(menu, 1, cx)
        });
        div().relative().flex_none().child(shell).children(open)
    }

    fn worktree(
        &self,
        draft: &Draft,
        is_enabled: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_on = draft.session().use_worktree;
        let quick = Duration::from_millis(120);
        let edge = if is_on { palette.high() } else { palette.dim() };
        let edge = faded("tick edge", edge, quick, window, cx);
        let fill = palette.high().opacity(if is_on { 1.0 } else { 0.0 });
        let fill = faded("tick fill", fill, quick, window, cx);
        let color = if is_enabled && is_on {
            palette.high()
        } else {
            palette.dim()
        };
        let tick = is_on.then(|| {
            div()
                .text_color(hsla(palette.theme.color.surface.card))
                .child(icon(Icon::Check, 8.0).stroke(3.5))
        });
        let button = quiet("worktree", "worktree", is_enabled, window, cx);
        titled(
            button,
            branches::worktree_title(draft, self.branches.has_git),
        )
        .aria_toggled(if is_on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .h_full()
        .gap(px(5.0))
        .px(px(9.0))
        .when(!is_enabled, |button| button.opacity(0.5))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(11.0))
                .rounded(px(3.0))
                .border(px(1.5))
                .border_color(edge)
                .bg(fill)
                .children(tick),
        )
        .child(div().text_color(color).child(label("worktree")))
        .on_click(cx.listener(move |this, _, _, cx| {
            if is_enabled {
                this.set(|draft| draft.use_worktree(!is_on), cx);
            }
        }))
    }

    fn branch_menu(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_clone = draft.repository().is_some();
        let there = self.branches.there.as_ref();
        let answer = there.and_then(|there| there.answer.as_ref());
        let is_loading = if is_clone {
            answer.is_none()
        } else {
            self.branches.is_reading
        };
        let search =
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(6.0))
                .pb(px(4.0))
                .px(px(8.0))
                .border_b_1()
                .border_color(line(palette))
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.dim())
                        .child(icon(Icon::Search, 11.0)),
                )
                .child(bare(&self.branches.search, 12.5, palette, cx))
                .children(is_loading.then(|| {
                    words("Loading…", 10.5, FontWeight::NORMAL, palette.dim()).flex_none()
                }));
        let typed = typed(&self.branches.search, cx);
        let rows = if is_clone {
            self.rows_there(draft, answer, &typed, palette, window, cx)
        } else {
            self.rows_here(&typed, palette, window, cx)
        };
        div().p(px(4.0)).child(search).children(rows)
    }

    fn rows_there(
        &self,
        draft: &Draft,
        answer: Option<&Result<RemoteBranches, SharedString>>,
        typed: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let there = match answer {
            Some(Ok(there)) => there,
            Some(Err(why)) => {
                return vec![div()
                    .py(px(8.0))
                    .px(px(12.0))
                    .text_size(px(11.5))
                    .text_color(gpui::rgb(0xf8_71_71))
                    .child(paragraph(why.clone()).within(px(266.0)))
                    .into_any_element()]
            }
            // The search's line says that they are read.
            None => return Vec::new(),
        };
        let usual = there.default_branch.as_deref();
        let own = draft.repository().and_then(|own| own.branch.as_deref());
        let found = matching(&there.branches, typed);
        if found.is_empty() {
            return vec![none_match(typed, palette)];
        }
        let rows = found.into_iter().map(|branch| {
            let end = if Some(branch) == own.or(usual) {
                End::Tick
            } else if Some(branch) == usual {
                End::Usual
            } else {
                End::Nothing
            };
            branch_row(branch, Pick::Clone, end, palette, window, cx)
        });
        rows.collect()
    }

    fn rows_here(
        &self,
        typed: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(here) = &self.branches.here else {
            return Vec::new();
        };
        let local = matching(&here.local, typed);
        let remote = matching(&here.remote, typed);
        if local.is_empty() && remote.is_empty() {
            return vec![none_match(typed, palette)];
        }
        let over = |name: &str, top: f32| {
            heading(name, 10.5, FontWeight::MEDIUM, 0.3, palette)
                .pt(px(top))
                .pb(px(2.0))
                .px(px(10.0))
                .into_any_element()
        };
        let mut rows = Vec::new();
        if !local.is_empty() {
            rows.push(over("Local", 6.0));
        }
        for branch in local {
            let end = if here.current.as_deref() == Some(branch) {
                End::Tick
            } else {
                End::Nothing
            };
            rows.push(branch_row(branch, Pick::Local, end, palette, window, cx));
        }
        if !remote.is_empty() {
            rows.push(over("Remote", 8.0));
        }
        for branch in remote {
            let end = End::Nothing;
            rows.push(branch_row(branch, Pick::Remote, end, palette, window, cx));
        }
        rows
    }
}

/// What is at the end of a branch's row.
enum End {
    Nothing,
    /// It is the one that is on.
    Tick,
    /// It is the repository's usual one.
    Usual,
}

fn branch_row(
    branch: &str,
    pick: Pick,
    end: End,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Setup>,
) -> AnyElement {
    let name = SharedString::from(branch.to_owned());
    let id = SharedString::from(match pick {
        Pick::Clone | Pick::Local => format!("local {branch}"),
        Pick::Remote => format!("remote {branch}"),
    });
    let end = match end {
        End::Nothing => None,
        End::Tick => Some(
            div()
                .flex_none()
                .child(icon(Icon::Check, 11.0))
                .into_any_element(),
        ),
        End::Usual => Some(
            words("default", 10.0, FontWeight::NORMAL, palette.dim())
                .flex_none()
                .into_any_element(),
        ),
    };
    row(id, name.clone(), palette.fg(0.06), window, cx)
        .gap(px(10.0))
        .py(px(7.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .child(words(name.clone(), 12.5, FontWeight::MEDIUM, palette.high()).flex_1())
        .children(end)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.pick_branch(&name, pick, window, cx);
        }))
        .into_any_element()
}

fn none_match(typed: &str, palette: Palette) -> AnyElement {
    let says = format!("No branches match \"{typed}\".");
    div()
        .pt(px(10.0))
        .pb(px(14.0))
        .px(px(12.0))
        .text_size(px(12.0))
        .text_color(palette.low())
        .child(paragraph(says).within(px(266.0)))
        .into_any_element()
}
