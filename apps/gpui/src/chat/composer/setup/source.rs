//! The menu that says where the session works: in a folder, or in a clone of
//! a repository (`chat/git-source-tab.tsx`).

use std::time::Duration;

use fleetify_desktop::github_link;
use fleetify_viewmodel::draft::{repository, Source};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Div, Entity, FontWeight, SharedString, Task,
    Window,
};
use gpui_base::input::{InputEvent, InputState};
use serde_json::Value;

use super::parts::{bare, heading, quiet, row, words, TEXT};
use super::{typed, Setup};
use crate::assets::{mono, Icon};
use crate::github;
use crate::settings::parts::{filled, line, strong_line};
use crate::theme::{hsla, Palette};
use crate::ui::button::faded;
use crate::ui::field::field;
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::paragraph;
use crate::ui::tooltip::titled;

const TABS: [(Source, &str); 4] = [
    (Source::Local, "Local"),
    (Source::Git, "Git"),
    (Source::Remote, "Remote"),
    (Source::Container, "Container"),
];
/// How wide the menu is within its border.
const WIDTH: f32 = 338.0;

/// A repository of the user's.
struct Repo {
    name: SharedString,
    about: Option<SharedString>,
    url: String,
    is_private: bool,
}

impl Repo {
    /// As GitHub lists it.
    fn read(of: &Value) -> Option<Self> {
        let text = |field: &str| of[field].as_str().filter(|text| !text.is_empty());
        Some(Self {
            name: text("nameWithOwner")?.to_owned().into(),
            about: text("description").map(|about| about.to_owned().into()),
            url: text("url")?.to_owned(),
            is_private: of["isPrivate"] == true,
        })
    }
}

/// What GitHub said about them.
#[derive(Default)]
enum Repos {
    #[default]
    Loading,
    Listed(Vec<Repo>),
    NotConnected,
    Failed(SharedString),
}

/// The part of the menu for repositories.
pub(super) struct GitPart {
    url: Entity<InputState>,
    /// The address in it is being checked.
    checks: Option<Task<()>>,
    /// Why it can't be used.
    refused: Option<SharedString>,
    filter: Entity<InputState>,
    repos: Repos,
    _reads: Task<()>,
}

impl GitPart {
    pub fn new(window: &mut Window, cx: &mut Context<Setup>) -> Self {
        let url = field("owner/repo or https://github.com/owner/repo", window, cx);
        let filter = field("Filter repositories…", window, cx);
        cx.subscribe_in(&url, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.git.refused = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.use_url(window, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        })
        .detach();
        cx.subscribe(&filter, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            url,
            checks: None,
            refused: None,
            filter,
            repos: Repos::Loading,
            _reads: Task::ready(()),
        }
    }
}

impl Setup {
    /// Asks GitHub for the user's repositories, if the menu shows them.
    pub(super) fn read_repositories(&mut self, cx: &mut Context<Self>) {
        if self.tab != Source::Git {
            return;
        }
        self.git.repos = Repos::Loading;
        let state = self.state.read(cx);
        let services = state.services.clone();
        let asked = state
            .runtime
            .spawn(async move { github_link::list_repos(&*services).await });
        self.git._reads = cx.spawn(async move |this, cx| {
            let Ok(answer) = asked.await else { return };
            let repos = if answer["ok"] == true {
                let all = answer["repos"].as_array();
                Repos::Listed(all.into_iter().flatten().filter_map(Repo::read).collect())
            } else if let Some(error) = answer["error"].as_str() {
                Repos::Failed(error.to_owned().into())
            } else {
                Repos::NotConnected
            };
            let _ = this.update(cx, |this, cx| {
                this.git.repos = repos;
                cx.notify();
            });
        });
    }

    /// Uses the repository at the address in the field, if it can be read.
    fn use_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = repository::clone_url(&typed(&self.git.url, cx));
        if url.is_empty() || self.git.checks.is_some() {
            return;
        }
        self.git.refused = None;
        self.lock_url(true, cx);
        let client = self.client(cx);
        let asked = url.clone();
        let runtime = self.state.read(cx).runtime.clone();
        let checked = runtime.spawn(async move { client.check_repository(&asked).await });
        self.git.checks = Some(cx.spawn_in(window, async move |this, cx| {
            let checked = checked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.git.checks = None;
                this.lock_url(false, cx);
                match checked {
                    Ok(Ok(())) => {
                        let url_field = this.git.url.clone();
                        url_field.update(cx, |field, cx| field.set_value("", window, cx));
                        this.clone_from(&url, cx);
                    }
                    Ok(Err(error)) => this.git.refused = Some(crate::draft::said(error).into()),
                    Err(_) => {
                        this.git.refused = Some("Couldn't reach this repository.".into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Forgets the address that is being checked: something else was picked.
    pub(super) fn drop_check(&mut self, cx: &mut Context<Self>) {
        if self.git.checks.take().is_some() {
            self.lock_url(false, cx);
        }
    }

    fn lock_url(&self, locked: bool, cx: &mut Context<Self>) {
        self.git
            .url
            .update(cx, |field, cx| field.set_disabled(locked, cx));
    }

    fn clone_from(&mut self, url: &str, cx: &mut Context<Self>) {
        self.open = None;
        self.drop_check(cx);
        self.set(|draft| draft.pick_repository(url), cx);
        cx.notify();
    }

    pub(super) fn source_menu(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tabs = TABS.map(|(to, name)| self.tab(to, name, palette, window, cx));
        let strip = div()
            .flex()
            .items_center()
            .relative()
            .px(px(10.0))
            .pb(px(1.0))
            .gap(px(14.0))
            // A border would lie over the line under the tab that is on.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.0))
                    .bg(line(palette)),
            )
            .children(tabs);
        let content = if self.tab == Source::Git {
            self.git_tab(palette, window, cx).into_any_element()
        } else {
            self.local_tab(palette, window, cx)
        };
        div().child(strip).child(content)
    }

    fn tab(
        &self,
        to: Source,
        name: &'static str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_on = self.tab == to;
        window.with_id(name, |window| {
            let hover = Hover::of("hover", window, cx);
            let color = if is_on || hover.is_on(cx) {
                palette.high()
            } else {
                palette.dim()
            };
            let color = faded("color", color, Duration::from_millis(120), window, cx);
            let weight = if is_on {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            };
            let under = is_on.then(|| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(-1.0))
                    .h(px(1.5))
                    .rounded(px(1.0))
                    .bg(palette.high())
            });
            quiet(name, name, true, window, cx)
                .relative()
                .pt(px(10.0))
                .pb(px(9.0))
                .on_hover(hover.listen())
                .child(words(name, TEXT, weight, color))
                .children(under)
                .on_click(cx.listener(move |this, _, window, cx| match to {
                    Source::Local | Source::Git => {
                        this.tab = to;
                        this.read_repositories(cx);
                        cx.notify();
                    }
                    Source::Remote => this.not_here_yet("Starting on a server", window, cx),
                    Source::Container => this.not_here_yet("Starting in a container", window, cx),
                }))
        })
    }

    fn local_tab(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = "Browse local folder";
        let about = "Pick a folder already on your machine";
        let row = row("browse", name, palette.srf(), window, cx)
            .gap(px(10.0))
            .py(px(8.0))
            .px(px(10.0))
            .rounded(px(5.0))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(icon(Icon::FolderOpen, 13.0)),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(words(name, 12.5, FontWeight::MEDIUM, palette.high()))
                    .child(words(about, 11.0, FontWeight::NORMAL, palette.dim())),
            )
            .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx)));
        div().p(px(4.0)).child(row).into_any_element()
    }

    fn git_tab(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let top = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .py(px(9.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(line(palette))
            .child(heading(
                "Clone from URL",
                9.5,
                FontWeight::SEMIBOLD,
                0.6,
                palette,
            ))
            .child(self.url_field(palette, window, cx))
            .children(self.git.refused.clone().map(|why| {
                div()
                    .text_size(px(10.5))
                    .font_family(mono(cx))
                    .text_color(gpui::rgb(0xef_44_44))
                    .child(paragraph(why).within(px(WIDTH - 20.0)))
            }));
        let rest = match &self.git.repos {
            Repos::NotConnected => self.not_connected(palette, window, cx),
            repos => self.repositories(repos, palette, window, cx),
        };
        div().flex().flex_col().child(top).child(rest)
    }

    fn url_field(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_checking = self.git.checks.is_some();
        let can_use = !is_checking && !typed(&self.git.url, cx).trim().is_empty();
        let says = if is_checking { "Checking…" } else { "Use" };
        let card = hsla(palette.theme.color.surface.card);
        let (text, fill) = if can_use {
            (card, palette.high())
        } else {
            (palette.dim(), palette.high().opacity(0.0))
        };
        let quick = Duration::from_millis(120);
        let text = faded("use text", text, quick, window, cx);
        let fill = faded("use fill", fill, quick, window, cx);
        let button = quiet("use", says, can_use, window, cx)
            .flex_none()
            .px(px(12.0))
            .border_l_1()
            .border_color(line(palette))
            // GPUI doesn't cut it at the box's corners.
            .rounded_r(px(5.0))
            .bg(fill)
            .child(words(says, 11.0, FontWeight::SEMIBOLD, text))
            .on_click(cx.listener(|this, _, window, cx| this.use_url(window, cx)));
        let url = bare(&self.git.url, 11.0, palette, cx)
            .py(px(6.0))
            .font_family(mono(cx))
            .when(is_checking, |field| field.opacity(0.6));
        div()
            .flex()
            .items_stretch()
            .rounded(px(6.0))
            .border_1()
            .border_color(line(palette))
            .bg(filled(palette))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl(px(9.0))
                    .pr(px(7.0))
                    .text_color(palette.dim())
                    .child(icon(Icon::Github, 11.0)),
            )
            .child(url)
            .child(button)
    }

    fn not_connected(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const ABOUT: &str = "Connect GitHub to browse your repositories. You can still use any \
                             public repo by URL above.";
        let name = "Connect GitHub";
        let button = quiet("connect", name, true, window, cx)
            .mt(px(2.0))
            .py(px(5.0))
            .px(px(11.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(strong_line(palette))
            .bg(palette.srf())
            .child(words(name, 11.0, FontWeight::SEMIBOLD, palette.high()))
            .on_click(cx.listener(|this, _, window, cx| {
                let setup = cx.weak_entity();
                let closed = move |cx: &mut App| {
                    let _ = setup.update(cx, Self::read_repositories);
                };
                github::open(&this.state, closed, window, cx);
            }));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .py(px(20.0))
            .px(px(14.0))
            .child(words(
                "GitHub not connected",
                12.0,
                FontWeight::SEMIBOLD,
                palette.high(),
            ))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.dim())
                    .text_center()
                    .child(paragraph(ABOUT).within(px(240.0))),
            )
            .child(button)
            .into_any_element()
    }

    fn repositories(
        &self,
        repos: &Repos,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filter = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .py(px(7.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(line(palette))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(icon(Icon::Search, 11.0)),
            )
            .child(bare(&self.git.filter, TEXT, palette, cx));
        let says = |text: &'static str| {
            div()
                .flex()
                .justify_center()
                .py(px(18.0))
                .px(px(12.0))
                .child(words(text, TEXT, FontWeight::NORMAL, palette.dim()))
                .into_any_element()
        };
        let rows = match repos {
            Repos::Failed(why) => vec![div()
                .p(px(10.0))
                .text_size(px(11.0))
                .font_family(mono(cx))
                .text_color(gpui::rgb(0xef_44_44))
                .child(paragraph(why.clone()).within(px(WIDTH - 28.0)))
                .into_any_element()],
            Repos::Listed(all) => {
                let typed = typed(&self.git.filter, cx).to_lowercase();
                let is_wanted = |repo: &&Repo| {
                    typed.trim().is_empty() || repo.name.to_lowercase().contains(&typed)
                };
                let rows: Vec<_> = all
                    .iter()
                    .filter(is_wanted)
                    .map(|repo| repository_row(repo, palette, window, cx))
                    .collect();
                if rows.is_empty() {
                    vec![says("No repositories found.")]
                } else {
                    rows
                }
            }
            Repos::Loading | Repos::NotConnected => vec![says("Loading repositories…")],
        };
        let list = div()
            .id("repositories")
            .max_h(px(240.0))
            .overflow_y_scroll()
            .p(px(4.0))
            .children(rows);
        div().child(filter).child(list).into_any_element()
    }
}

fn repository_row(
    repo: &Repo,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Setup>,
) -> AnyElement {
    let (name, about) = (repo.name.clone(), repo.about.clone());
    let dot = if repo.is_private {
        palette.dim()
    } else {
        gpui::rgba(0x78_b4_8c_f2).into()
    };
    let url = repo.url.clone();
    let title = about.clone().unwrap_or_else(|| name.clone());
    let row = row(name.clone(), name.clone(), palette.srf(), window, cx);
    titled(row, title)
        .gap(px(8.0))
        .py(px(5.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(px(10.0))
                .child(div().size(px(6.0)).rounded_full().bg(dot)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_baseline()
                .gap(px(7.0))
                .overflow_hidden()
                .child(
                    words(name, 11.75, FontWeight::MEDIUM, palette.high())
                        .flex_none()
                        .max_w(gpui::relative(0.6)),
                )
                .children(
                    about.map(|about| {
                        words(about, 10.75, FontWeight::NORMAL, palette.dim()).flex_1()
                    }),
                ),
        )
        // The place of today's third column.
        .child(div().flex_none())
        .on_click(cx.listener(move |this, _, _, cx| this.clone_from(&url, cx)))
        .into_any_element()
}
