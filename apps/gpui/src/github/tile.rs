//! Who is signed in to GitHub, and how one signs in
//! (`integrations/github-integration-tile.tsx`).

use std::time::Duration;

use fleetify_viewmodel::github::{Attempt, Cli, GitHub, Identity, Installation, Link, Method};
use fleetify_viewmodel::settings::providers::{Standing, Tone as Mood};
use gpui::{
    div, img, prelude::*, px, relative, AnyElement, ClickEvent, ClipboardItem, Context, Div,
    FontWeight, Hsla, ObjectFit, SharedString, Stateful, Window,
};

use super::GitHubDialog;
use crate::assets::{mono, Icon};
use crate::plugins::kit::{button, ground, words, Skin};
use crate::settings::parts::{bright_switch, filled, line, small_text, Tone, Tones, RED};
use crate::settings::providers::kit::pill;
use crate::state::open_page;
use crate::theme::Palette;
use crate::ui::icon::icon;
use crate::ui::mark::{loader, turning};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// One of the two ways to sign in (`ChoiceRow`).
struct Way {
    name: SharedString,
    mark: Icon,
    is_white: bool,
    badge: Option<&'static str>,
    /// The user is at it.
    is_underway: bool,
    is_enabled: bool,
}

impl GitHubDialog {
    pub(super) fn tile(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let shown = self.setup.shown().borrow().clone();
        let tile = div()
            .rounded(px(10.0))
            .border_1()
            .border_color(line(palette))
            .bg(ground(palette))
            .py(px(14.0))
            .px(px(16.0));
        if !shown.is_known() {
            const TURNS: Duration = Duration::from_millis(1200);
            return tile
                .child(turning(Icon::LoaderCircle, 18.0, palette.dim(), TURNS))
                .child(line_of("Loading…", 13.0, palette.low()));
        }
        let identity = shown.identity();
        let is_on = shown.choice.is_on;
        let header = header(&shown, identity, palette);
        let setup = self.setup.clone();
        let switch = bright_switch("GitHub", is_on, window, cx, move |_, _| {
            setup.switch(!is_on);
        });
        let header = header.child(switch);
        let header = self.around("header", header, window, cx);
        let ways = (is_on && identity.is_none()).then(|| self.ways(&shown, window, cx));
        let waits = shown
            .attempt
            .as_ref()
            .and_then(|attempt| self.waits(attempt, palette, window, cx));
        let organizations = match identity {
            Some(Identity::Oauth(link)) if is_on => {
                let can_add = shown.attempt.is_none();
                Some(self.organizations(link, can_add, palette, window, cx))
            }
            _ => None,
        };
        let leaves = (is_on && identity.is_some()).then(|| {
            let skin = Skin::still(palette.high(), None, Some(line(palette)), 6.0);
            let leave = button("Disconnect", skin, true, window, cx)
                .py(px(6.0))
                .px(px(12.0));
            let leave = words(leave, "Disconnect", 12.0, FontWeight::NORMAL)
                .on_click(cx.listener(|this, _, _, _| this.setup.disconnect()));
            let leave = div().flex().justify_end().mt(px(12.0)).child(leave);
            self.around("leave", leave, window, cx)
        });
        let error = shown.error.map(|why| {
            small_text(why, gpui::rgb(RED).into())
                .mt(px(10.0))
                .text_size(px(11.5))
        });
        tile.child(header)
            .children(ways)
            .children(waits)
            .children(organizations)
            .children(leaves)
            .children(error)
    }

    /// The two ways to sign in.
    fn ways(&self, shown: &GitHub, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const CLI: &str = "Use GitHub CLI";
        let by = shown.attempt.as_ref().map(|attempt| attempt.by);
        let browser = Way {
            name: "Connect with GitHub".into(),
            mark: Icon::Github,
            is_white: true,
            badge: None,
            is_underway: by == Some(Method::Oauth),
            is_enabled: by != Some(Method::Cli),
        };
        let cli = Way {
            name: match &shown.cli {
                Cli::SignedIn(login) => format!("{CLI} · @{login}").into(),
                _ => CLI.into(),
            },
            mark: Icon::Terminal,
            is_white: false,
            badge: (shown.cli == Cli::Missing).then_some("Not Installed"),
            is_underway: by == Some(Method::Cli),
            is_enabled: !matches!(shown.cli, Cli::Missing | Cli::Unknown)
                && by != Some(Method::Oauth),
        };
        let ways = [(Method::Oauth, browser), (Method::Cli, cli)].map(|(by, way)| {
            let name = by.id();
            let can_start = way.is_enabled && !way.is_underway;
            let shown = window.with_id(name, |window| way.show(window, cx));
            let shown = shown.when(can_start, |row| {
                row.on_click(cx.listener(move |this, _, _, _| this.setup.connect(by)))
            });
            let shown = div().id(name).child(shown);
            self.around(name, shown, window, cx)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .mt(px(14.0))
            .children(ways)
    }

    /// What the user does meanwhile, in the browser.
    fn waits(
        &self,
        attempt: &Attempt,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let shown = match (attempt.by, &attempt.code, &attempt.page) {
            (Method::Oauth, _, page) => self.waits_for_page(page.as_deref(), palette, window, cx),
            (Method::Cli, None, None) => return None,
            (Method::Cli, code, page) => {
                self.waits_for_code(code.as_deref(), page.as_deref(), palette, window, cx)
            }
        };
        let shown = shown
            .mt(px(12.0))
            .py(px(11.0))
            .px(px(12.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf());
        Some(self.around("waits", shown, window, cx))
    }

    /// `page` is the one that the browser couldn't be opened for.
    fn waits_for_page(
        &self,
        page: Option<&str>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const SAYS: &str = "Waiting for GitHub authorization…";
        let next = match page {
            None => "Complete the flow in your browser, or cancel to try again.",
            Some(_) => "Your browser couldn't be opened. Copy the link and open it yourself.",
        };
        let copy = page.map(|page| {
            let copy = small("Copy link", palette, true, window, cx).child(icon(Icon::Copy, 11.0));
            copy.child(label("Copy link")).on_click(copies(page))
        });
        let cancel = small("Cancel", palette, true, window, cx)
            .child(label("Cancel"))
            .on_click(cx.listener(|this, _, _, _| this.setup.cancel()));
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(loader(13.0, palette.dim()))
                    .child(
                        div()
                            .min_w_0()
                            .child(line_of(SAYS, 12.5, palette.high()).line_height(relative(1.3)))
                            .child(
                                small_text(next, palette.dim())
                                    .mt(px(2.0))
                                    .text_size(px(11.0)),
                            ),
                    ),
            )
            .children(copy)
            .child(cancel)
    }

    fn waits_for_code(
        &self,
        code: Option<&str>,
        page: Option<&str>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const OPEN: &str = "Open browser";
        const STOP: &str = "Stop waiting";
        let code = code.map(|code| {
            let shown = div()
                .flex()
                .py(px(4.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .bg(filled(palette))
                .font_family(mono(cx))
                .text_size(px(17.0))
                .font_weight(FontWeight::BOLD)
                .text_color(palette.high())
                .child(label(code.to_owned()).spacing(0.18));
            let copy = small("Copy", palette, true, window, cx)
                .child(icon(Icon::Copy, 11.0))
                .child(label("Copy"))
                .on_click(copies(code));
            let open = page.map(|page| {
                small(OPEN, palette, true, window, cx)
                    .child(label(OPEN))
                    .child(icon(Icon::ExternalLink, 10.0))
                    .on_click(opens(page.to_owned()))
            });
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(shown)
                .child(copy)
                .children(open)
        });
        let stop = small(STOP, palette, true, window, cx)
            .child(label(STOP))
            .on_click(cx.listener(|this, _, _, _| this.setup.cancel()));
        div()
            .child(over("One-time code", palette).mb(px(6.0)))
            .children(code)
            .child(div().flex().mt(px(8.0)).child(stop))
    }

    /// The accounts and organizations that the app is installed on.
    fn organizations(
        &mut self,
        link: &Link,
        can_add: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const ADD: &str = "Add organization";
        const NONE: &str = "No organizations yet. Add one to grant Fleetify access to its repos.";
        let all = &link.installations;
        let name = match all.len() {
            0 => "Installed on".to_owned(),
            count => format!("Installed on · {count}"),
        };
        let add = small(ADD, palette, can_add, window, cx)
            .child(icon(Icon::Plus, 12.0))
            .child(label(ADD))
            .when(can_add, |button| {
                button.on_click(cx.listener(|this, _, _, _| this.setup.add_organization()))
            });
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(over(&name, palette))
            .child(add);
        let head = self.around("add", head, window, cx);
        let rows = all
            .iter()
            .map(|one| self.organization(one, palette, window, cx));
        let rows: Vec<_> = rows.collect();
        let rows = if rows.is_empty() {
            small_text(NONE, palette.low())
        } else {
            div().flex().flex_col().gap(px(6.0)).children(rows)
        };
        div().mt(px(14.0)).child(head).child(rows.mt(px(8.0)))
    }

    fn organization(
        &mut self,
        of: &Installation,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const MANAGE: &str = "Manage on GitHub";
        let id = SharedString::from(of.id.clone());
        let picture = of.picture.as_deref();
        let picture = picture.and_then(|address| self.pictures.get(address, cx));
        let picture = match picture {
            Some(picture) => img(picture)
                .flex_none()
                .size(px(20.0))
                .object_fit(ObjectFit::Fill)
                .rounded(px(if of.is_organization { 4.0 } else { 10.0 }))
                .into_any_element(),
            // As wide as the picture where one is on its way or missing.
            None => div()
                .flex()
                .flex_none()
                .justify_center()
                .when(of.picture.is_some(), |place| place.w(px(20.0)))
                .text_color(palette.dim())
                .child(icon(Icon::Github, 16.0))
                .into_any_element(),
        };
        let badge = div()
            .flex()
            .flex_none()
            .py(px(2.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .bg(filled(palette))
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.dim())
            .child(label(of.badge().to_uppercase()).spacing(0.04));
        let name = line_of(of.name().to_owned(), 12.5, palette.high());
        let shown = window.with_id(id.clone(), |window| {
            let skin = Skin::still(palette.low(), None, Some(line(palette)), 5.0);
            let manage = titled(button(MANAGE, skin, true, window, cx), MANAGE)
                .size(px(24.0))
                .child(icon(Icon::ExternalLink, 11.0))
                .on_click(opens(of.page()));
            let row = div()
                .flex()
                .items_center()
                .gap(px(9.0))
                .py(px(7.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(line(palette))
                .bg(palette.srf())
                .child(picture)
                .child(name.flex_1().min_w_0())
                .child(badge)
                .child(manage);
            self.around("row", row, window, cx)
        });
        div().id(id).child(shown).into_any_element()
    }
}

impl Way {
    fn show(self, window: &mut Window, cx: &mut Context<GitHubDialog>) -> Stateful<Div> {
        const DIMMED: f32 = 0.55;
        let under = ground(crate::theme::palette(window, cx));
        let (back, ink): (Hsla, Hsla) = if self.is_white {
            (gpui::white(), gpui::black())
        } else {
            (gpui::black(), gpui::white())
        };
        let seen = |color: Hsla| {
            if self.is_enabled {
                color
            } else {
                under.blend(color.opacity(DIMMED))
            }
        };
        let tone = |fill: Hsla, edge: f32| Tone {
            text: seen(ink),
            fill: seen(fill),
            edge: seen(fill.blend(ink.opacity(edge))),
        };
        let (rest, hovered) = if self.is_white {
            (tone(back, 0.08), tone(gpui::rgb(0xf1_f1_f1).into(), 0.16))
        } else {
            (tone(back, 0.12), tone(gpui::rgb(0x11_11_11).into(), 0.22))
        };
        let skin = Skin {
            tones: if self.is_underway {
                Tones::steady(rest)
            } else {
                Tones { rest, hovered }
            },
            radius: 8.0,
            has_border: true,
            fades: Duration::from_millis(120),
        };
        let can_press = self.is_enabled && !self.is_underway;
        let mark = if self.is_underway {
            loader(14.0, seen(ink)).into_any_element()
        } else {
            icon(self.mark, 14.0).into_any_element()
        };
        // What lies over the row starts inside its border.
        let over_row = || div().absolute().top_0().bottom_0().flex().items_center();
        let badge = self.badge.map(|badge| {
            let (fill, text) = if self.is_white {
                (0.06, 0.7)
            } else {
                (0.10, 0.75)
            };
            over_row().right(px(10.0)).child(
                div()
                    .flex()
                    .py(px(3.0))
                    .px(px(7.0))
                    .rounded(px(4.0))
                    .bg(seen(back.blend(ink.opacity(fill))))
                    .text_size(px(10.0))
                    .text_color(seen(back.blend(ink.opacity(text))))
                    .child(label(badge.to_uppercase()).spacing(0.04)),
            )
        });
        let row = button(self.name.clone(), skin, can_press, window, cx)
            .w_full()
            .h(px(40.0))
            .px(px(13.0))
            .child(over_row().left(px(13.0)).child(mark))
            .children(badge);
        let row = words(row, self.name, 13.0, FontWeight::SEMIBOLD);
        row.when(!can_press, |row| row.cursor_not_allowed())
    }
}

/// Who is signed in, and how.
fn header(shown: &GitHub, identity: Option<Identity>, palette: Palette) -> Div {
    let name = identity.map_or_else(
        || "GitHub".to_owned(),
        |identity| format!("@{}", identity.login()),
    );
    let how = match identity {
        Some(Identity::Oauth(link)) => format!("via Fleetify OAuth · {}", day(link)),
        Some(Identity::Cli(_)) => "via gh CLI".to_owned(),
        None => "Not connected. Used for PR creation and repo context.".to_owned(),
    };
    let standing = identity.map(|_| {
        let standing = if shown.choice.is_on {
            Standing::new(Mood::Good, "Connected")
        } else {
            Standing::new(Mood::Idle, "Paused")
        };
        pill(&standing, palette)
    });
    let name = line_of(name, 13.5, palette.high()).font_weight(FontWeight::MEDIUM);
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .flex_none()
                .text_color(palette.fg(1.0))
                .child(icon(Icon::Github, 22.0)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(name.min_w_0())
                        .children(standing),
                )
                .child(line_of(how, 12.0, palette.low()).mt(px(3.0))),
        )
}

/// The day that the account was linked, here.
fn day(link: &Link) -> String {
    let at = link.connected_at.as_deref().unwrap_or_default();
    chrono::DateTime::parse_from_rfc3339(at).map_or_else(
        |_| "Invalid Date".to_owned(),
        |at| {
            let at = at.with_timezone(&chrono::Local);
            at.format("%-m/%-d/%Y").to_string()
        },
    )
}

fn line_of(text: impl Into<SharedString>, size: f32, color: Hsla) -> Div {
    div()
        .flex()
        .text_size(px(size))
        .text_color(color)
        .child(label(text).cut())
}

/// What is over a part, in capitals.
fn over(name: &str, palette: Palette) -> Div {
    const SIZE: f32 = 11.0;
    div()
        .flex()
        .text_size(px(SIZE))
        .text_color(palette.dim())
        .child(label(name.to_uppercase()).spacing(0.6 / SIZE))
}

/// A small button with an outline (`miniBtn`).
fn small(
    name: &'static str,
    palette: Palette,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut Context<GitHubDialog>,
) -> Stateful<Div> {
    let skin = Skin::still(palette.low(), None, Some(line(palette)), 5.0);
    button(name, skin, is_enabled, window, cx)
        .h(px(24.0))
        .px(px(9.0))
        .gap(px(5.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
}

fn copies(text: &str) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) {
    let text = text.to_owned();
    move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
}

fn opens(page: String) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) {
    move |_, _, cx| {
        open_page(&page, cx);
    }
}
