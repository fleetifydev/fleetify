//! The row over the composer that says where a new session is going to work
//! (`chat/session-toolbar.tsx`).

mod branches;
mod container;
mod history;
pub(in crate::chat) mod parts;
mod remote;
mod source;

use std::cell::Cell;
use std::rc::Rc;

use fleetify_client::protocol::{Session, ToAttach};
use fleetify_host::containers::DockerContainers;
use fleetify_viewmodel::draft::{self, Draft, Source};
use fleetify_viewmodel::sessions::list::folder_name;
use gpui::{
    deferred, div, prelude::*, px, relative, AnyElement, App, Bounds, Context, Entity, FontWeight,
    MouseDownEvent, PathPromptOptions, Pixels, Window,
};

use self::branches::BranchPart;
use self::container::ContainerPart;
use self::history::HistoryPart;
use self::parts::{chip, mark, menu, words, Is};
use self::remote::RemotePart;
use self::source::GitPart;
use crate::assets::Icon;
use crate::settings::parts::{filled, line};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::button::{faded, is_ringed, own_focus, pressable};
use crate::ui::field::field;
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, lettered};
use crate::ui::tooltip::titled;

/// Which menu of the row is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Source,
    Branches,
    History,
}

/// What the user picked for a session that is there already.
pub(in crate::chat) enum Picked {
    /// Another place to work.
    Place(Box<Draft>),
    /// The tools of a server, from this folder there.
    Tools(ToAttach),
}

/// A session that is there already, whose place is picked anew.
struct Moving {
    /// Where it works, with what was picked so far.
    draft: Draft,
    picked: Option<Picked>,
}

pub struct Setup {
    state: Entity<AppState>,
    /// Without it, it is about the session that isn't started yet.
    moving: Option<Moving>,
    /// The draft when this last looked at it.
    draft: Option<Draft>,
    open: Option<Open>,
    /// Where the open menu is.
    menu_at: Rc<Cell<Bounds<Pixels>>>,
    /// The kind of place the user looks at in the source's menu.
    tab: Source,
    git: GitPart,
    remote: RemotePart,
    container: ContainerPart,
    branches: BranchPart,
    history: HistoryPart,
}

impl Setup {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::of(state, None, window, cx);
        let source = this.state.update(cx, |state, _| state.take_source());
        if let Some(source) = source {
            this.tab = source;
            this.open_sources(cx);
        }
        this
    }

    /// The row of `session`, which is there already, for as long as the user
    /// picks another place for it.
    pub fn moving(
        state: Entity<AppState>,
        session: &Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let moving = Moving {
            draft: Draft::of_session(session),
            picked: None,
        };
        let mut this = Self::of(state, Some(moving), window, cx);
        this.tab = Source::Remote;
        this.open_sources(cx);
        this
    }

    /// The row of `session`, which is there already, before anything was said in
    /// its chat.
    pub fn first(
        state: Entity<AppState>,
        session: &Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let moving = Moving {
            draft: Draft::of_session(session),
            picked: None,
        };
        Self::of(state, Some(moving), window, cx)
    }

    /// What was picked for a session that is there already.
    pub fn take_picked(&mut self) -> Option<Picked> {
        self.moving.as_mut()?.picked.take()
    }

    /// Whether the user is done with a session that is there already: only where
    /// it works can be picked anew.
    pub fn is_over(&self) -> bool {
        self.moving.is_some() && self.open != Some(Open::Source)
    }

    /// The draft has its place now.
    fn settle(&mut self) {
        if let Some(moving) = &mut self.moving {
            moving.picked = Some(Picked::Place(Box::new(moving.draft.clone())));
            self.open = None;
        }
    }

    fn of(
        state: Entity<AppState>,
        moving: Option<Moving>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |this, _, cx| this.look_at_draft(cx))
            .detach();
        // What lies over the page then goes under them.
        let overlays = state.read(cx).overlays.clone();
        cx.observe(&overlays, |_, _, cx| cx.notify()).detach();
        // Also one that goes through once its dialog is closed.
        let github = state.read(cx).github.clone();
        crate::github::when_changed(&github, cx, |this, cx| {
            if this.open == Some(Open::Source) {
                this.read_repositories(cx);
            }
        })
        .detach();
        let servers = state.read(cx).remote.clone();
        cx.observe(&servers, |this, _, cx| {
            if this.open == Some(Open::Source) {
                cx.notify();
            }
        })
        .detach();
        let folders = servers.read(cx).folders();
        let docker = {
            let state = state.read(cx);
            DockerContainers::new(state.client.clone(), state.runtime.clone())
        };
        let mut this = Self {
            draft: None,
            open: None,
            menu_at: Rc::default(),
            tab: Source::Local,
            git: GitPart::new(window, cx),
            remote: RemotePart::new(folders, cx),
            container: ContainerPart::new(docker, window, cx),
            branches: BranchPart::new(window, cx),
            history: HistoryPart::new(window, cx),
            state,
            moving,
        };
        this.look_for_git(cx);
        this.look_at_draft(cx);
        this
    }

    /// Closes the menu that is open. False when none is.
    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.open.take().is_some();
        if was_open {
            cx.notify();
        }
        was_open
    }

    fn toggle(&mut self, menu: Open, cx: &mut Context<Self>) -> bool {
        self.open = (self.open != Some(menu)).then_some(menu);
        cx.notify();
        self.open.is_some()
    }

    /// Opens the source's menu, or begins anew with what is in it.
    fn open_sources(&mut self, cx: &mut Context<Self>) {
        self.open = Some(Open::Source);
        self.read_repositories(cx);
        self.read_servers(cx);
        self.read_containers(cx);
        cx.notify();
    }

    /// Changes what the session is going to be.
    fn set(&mut self, change: impl FnOnce(&mut Draft), cx: &mut Context<Self>) {
        if let Some(moving) = &mut self.moving {
            change(&mut moving.draft);
            return self.look_at_draft(cx);
        }
        self.state
            .update(cx, |state, cx| state.set_draft(change, cx));
    }

    /// Takes what changed of the draft.
    fn look_at_draft(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        // The page goes along with it.
        let now = match &self.moving {
            Some(moving) => Some(&moving.draft),
            None => state.draft(),
        };
        let Some(now) = now.cloned() else {
            return;
        };
        if self.draft.as_ref() == Some(&now) {
            return;
        }
        let before = self.draft.replace(now.clone());
        let before = before.as_ref();
        let is_new_folder = before.map(Draft::folder) != Some(now.folder());
        let tool = |draft: &Draft| draft.session().tool.clone();
        if is_new_folder {
            self.read_branches(true, cx);
        }
        if is_new_folder || before.map(tool) != Some(tool(&now)) {
            self.read_history(cx);
        }
        self.follow_container(cx);
        if !self.branches.has_git && now.session().use_worktree {
            self.set(|draft| draft.use_worktree(false), cx);
        }
        cx.notify();
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(folder) = paths.first().map(|path| path.display().to_string()) else {
                return;
            };
            let _ = this.update(cx, |this, cx| this.work_in(&folder, cx));
        })
        .detach();
    }

    fn work_in(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.tab = Source::Local;
        self.open = None;
        self.drop_check(cx);
        self.set(|draft| draft.pick_folder(folder), cx);
        self.settle();
        cx.notify();
    }

    /// Where the session works, or is likely to: the kind of place the user
    /// looks at.
    fn source(&self, draft: &Draft) -> Source {
        draft.source().unwrap_or(match self.tab {
            // Until one is picked it works here.
            Source::Container => Source::Local,
            tab => tab,
        })
    }

    fn source_chip(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (which, name) = match self.source(draft) {
            Source::Local => (Icon::Monitor, "Local"),
            Source::Git => (Icon::Github, "Git"),
            Source::Remote => (Icon::Server, "Remote"),
            Source::Container => (Icon::Box, "Container"),
        };
        let is_open = self.open == Some(Open::Source);
        let is = Is {
            open: is_open,
            opens: true,
            ..Is::PLAIN
        };
        let parts = vec![mark(which, palette.dim()), label(name).into_any_element()];
        let chip = chip("source", name, None, is, parts, window, cx).on_click(cx.listener(
            |this, _, _, cx| {
                if this.toggle(Open::Source, cx) {
                    this.open_sources(cx);
                }
            },
        ));
        let menu = is_open.then(|| {
            let content = self.source_menu(palette, window, cx);
            let menu = menu(
                "source-menu",
                340.0,
                content,
                &self.menu_at,
                palette,
                window,
            );
            // Over the card with the last folder.
            self.over_page(menu, 1, cx)
        });
        div().relative().flex_none().child(chip).children(menu)
    }

    fn folder_chip(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let source = self.source(draft);
        let place = draft.place();
        let is_picked = place.is_some();
        let hint = match source {
            Source::Git => "Select repo",
            Source::Remote => "Pick remote folder",
            Source::Local | Source::Container => "Pick folder",
        };
        let which = match source {
            Source::Git => Icon::Github,
            Source::Remote if is_picked => Icon::Server,
            Source::Container => Icon::Box,
            _ => Icon::FolderOpen,
        };
        let name = place.unwrap_or_else(|| hint.to_owned());
        let color = if is_picked {
            palette.high()
        } else {
            palette.dim()
        };
        let shown = div()
            .text_color(color)
            .child(label(name.clone()))
            .into_any_element();
        let from_menu = source != Source::Local;
        let parts = vec![mark(which, palette.dim()), shown];
        let chip = chip("folder", name, None, Is::PLAIN, parts, window, cx).on_click(cx.listener(
            move |this, _, _, cx| {
                if from_menu {
                    this.open_sources(cx);
                } else {
                    this.pick_folder(cx);
                }
            },
        ));
        let is_draft = self.moving.is_none();
        let last =
            (is_draft && !is_picked && !from_menu).then(|| self.last_folder(palette, window, cx));
        div()
            .relative()
            .flex_none()
            .child(chip)
            .children(last.flatten())
    }

    /// The folder the user worked in last, to work in it again.
    fn last_folder(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let folder = draft::last_folder(self.state.read(cx).agents_sessions())?.to_owned();
        let card = window.with_id("last-folder", |window| {
            let hover = Hover::of("hover", window, cx);
            let fill = if hover.is_on(cx) {
                filled(palette)
            } else {
                palette.srf()
            };
            let quick = std::time::Duration::from_millis(120);
            let fill = faded("fill", fill, quick, window, cx);
            let focus = own_focus("focus", window, cx);
            let ring = is_ringed(&focus, window, cx).then(|| {
                div()
                    .absolute()
                    .inset(px(-3.0))
                    .rounded(px(10.0))
                    .border_2()
                    .border_color(palette.fg(0.55))
            });
            let name = folder_name(&folder).to_owned();
            let title = format!("Last folder: {name}");
            titled(pressable("last-folder", title), folder.clone())
                .track_focus(&focus)
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.prevent_default();
                })
                .gap(px(7.0))
                .max_w(px(280.0))
                .py(px(6.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(line(palette))
                .bg(fill)
                .on_hover(hover.listen())
                .children(ring)
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.dim())
                        .child(icon(Icon::FolderOpen, 12.0)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(palette.dim())
                                .child(label("Last folder").spacing(0.03)),
                        )
                        .child(words(name, 12.0, FontWeight::NORMAL, palette.high())),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.work_in(&folder, cx)))
        });
        let place = div().absolute().left_0().bottom(relative(1.0)).pb(px(6.0));
        let place = lettered(place, palette).child(card);
        Some(self.over_page(place, 0, cx))
    }

    /// Has `part` lie over the rest of the page, the more so the higher its
    /// `priority`, but under a dialog that is over the page.
    fn over_page(&self, part: impl IntoElement, priority: usize, cx: &App) -> AnyElement {
        if self.is_covered(cx) {
            part.into_any_element()
        } else {
            deferred(part).with_priority(priority).into_any_element()
        }
    }

    fn is_covered(&self, cx: &App) -> bool {
        self.state.read(cx).overlays.read(cx).is_busy()
    }

    /// Closes the menu, unless the press was in it or in a dialog over it.
    fn pressed_elsewhere(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let is_in_it = self.menu_at.get().contains(&event.position);
        if self.open.is_some() && !is_in_it && !self.is_covered(cx) {
            self.close(cx);
        }
    }

    fn is_open(&self, menu: Open) -> bool {
        self.open == Some(menu)
    }

    fn client(&self, cx: &App) -> fleetify_client::Client {
        self.state.read(cx).client.clone()
    }

    /// Tells the user that something didn't work.
    fn tell(&self, title: &'static str, why: String, window: &mut Window, cx: &mut Context<Self>) {
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.tell(title, why, window, cx));
    }
}

/// What is in `field`.
fn typed(field: &Entity<gpui_base::input::InputState>, cx: &App) -> String {
    field.read(cx).value().to_string()
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let row = div()
            .id("setup")
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .pb(px(8.0));
        let Some(draft) = self.draft.clone() else {
            return row;
        };
        let source = self.source_chip(&draft, palette, window, cx);
        let folder = self.folder_chip(&draft, palette, window, cx);
        // A folder on a server has no branches here.
        let is_here = draft.server().is_none();
        let branches = is_here.then(|| self.branch_chip(&draft, palette, window, cx));
        let container = self.container_chip(&draft, palette, window, cx);
        let history = self.history_chip(&draft, palette, window, cx);
        let title = "Add another folder";
        let plus = vec![mark(Icon::Plus, palette.dim())];
        let add = chip(
            "add",
            title,
            Some(title.into()),
            Is::PLAIN,
            plus,
            window,
            cx,
        )
        .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx)));
        row.on_mouse_down_out(cx.listener(|this, event, _, cx| this.pressed_elsewhere(event, cx)))
            .child(source)
            .child(folder)
            .children(container)
            .children(branches)
            .child(history)
            .child(add)
    }
}
