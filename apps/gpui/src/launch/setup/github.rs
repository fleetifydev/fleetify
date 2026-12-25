//! Signing in to GitHub (`GithubWidget`).

use std::rc::Rc;
use std::time::Duration;

use fleetify_host::first_setup::FirstSetup;
use fleetify_viewmodel::first_setup::words::Connected;
use fleetify_viewmodel::github::{Attempt, Cli, GitHub as Shown, Method};
use gpui::{
    div, prelude::*, px, relative, Context, Div, FontWeight, Hsla, Rgba, Role, SharedString,
    Stateful, Task, Window,
};
use tokio::sync::watch;

use super::kit::{lit, panel, placed, quiet, white, words, RED};
use crate::assets::{mono, Icon};
use crate::settings::parts::strong_line;
use crate::settings::providers::kit::{redrawn_by, Copied};
use crate::state::open_page;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};

const COPIED: Duration = Duration::from_millis(1500);
const STOPPED: &str = "Stopped waiting for gh auth.";

pub struct GitHub {
    setup: Rc<FirstSetup>,
    shown: watch::Receiver<Shown>,
    copied: Copied,
    /// The user stopped the CLI's sign-in.
    is_stopped: bool,
    _redrawn: Task<()>,
}

impl GitHub {
    pub fn new(setup: Rc<FirstSetup>, cx: &mut Context<Self>) -> Self {
        let shown = setup.github();
        Self {
            _redrawn: redrawn_by(shown.clone(), cx),
            setup,
            shown,
            copied: Copied::default(),
            is_stopped: false,
        }
    }

    fn connect(&mut self, by: Method, cx: &mut Context<Self>) {
        self.is_stopped = false;
        self.setup.connect_github(by);
        cx.notify();
    }

    fn oauth(
        &self,
        waits_for: Option<Method>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_enabled = waits_for.is_none();
        let [mut fill, mut text] = lit(palette);
        if waits_for == Some(Method::Cli) {
            [fill, text] = [fill, text].map(|color| off(color, palette));
        }
        let mark = if waits_for == Some(Method::Oauth) {
            loader(14.0, text).into_any_element()
        } else {
            icon(Icon::Github, 14.0).into_any_element()
        };
        big("Connect with GitHub", is_enabled, window, cx)
            .bg(fill)
            .border_color(gpui::transparent_black())
            .text_color(text)
            .child(at_left(mark))
            .child(label("Connect with GitHub"))
            .when(is_enabled, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.connect(Method::Oauth, cx)))
            })
    }

    fn cli(
        &self,
        shown: &Shown,
        waits_for: Option<Method>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_there = matches!(shown.cli, Cli::SignedIn(_) | Cli::SignedOut);
        let is_enabled = is_there && waits_for.is_none();
        let is_off = !is_there || waits_for == Some(Method::Oauth);
        let shown_as = |color: Hsla| if is_off { off(color, palette) } else { color };
        let says = match &shown.cli {
            Cli::SignedIn(login) => format!("Use GitHub CLI · @{login}"),
            _ => "Use GitHub CLI".to_owned(),
        };
        let color = &palette.theme.color.surface;
        let hover = Hover::of("cli", window, cx);
        let fill = if is_enabled && hover.is_on(cx) {
            color.secondary
        } else {
            color.page
        };
        let fill = faded(
            "cli fill",
            shown_as(hsla(fill)),
            Duration::from_millis(120),
            window,
            cx,
        );
        let mark = if waits_for == Some(Method::Cli) || shown.cli == Cli::Unknown {
            loader(14.0, shown_as(palette.high())).into_any_element()
        } else {
            icon(Icon::Terminal, 14.0).into_any_element()
        };
        let badge = (shown.cli == Cli::Missing).then(|| {
            div()
                .absolute()
                .right(px(10.0))
                .py(px(3.0))
                .px(px(7.0))
                .rounded(px(4.0))
                .bg(shown_as(white(0.10)))
                .text_size(px(10.0))
                .line_height(relative(1.5))
                .text_color(shown_as(white(0.75)))
                .child(label("NOT INSTALLED").spacing(0.04))
        });
        big("Use GitHub CLI", is_enabled, window, cx)
            .on_hover(hover.listen())
            .bg(fill)
            .border_color(shown_as(strong_line(palette)))
            .text_color(shown_as(palette.high()))
            .child(at_left(mark))
            .child(label(says))
            .children(badge)
            .when(is_enabled, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.connect(Method::Cli, cx)))
            })
    }

    /// The browser is open for the sign-in.
    fn waiting(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let text = &palette.theme.color.text;
        let cancel = quiet("Cancel", [24.0, 9.0, 11.0], 0.12, palette, window, cx)
            .on_click(cx.listener(|this, _, _, _| this.setup.stop_connecting_github()));
        let hint = "Complete the flow in your browser, or cancel to try again.";
        let says = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.3))
                    .text_color(palette.high())
                    .child(label("Waiting for GitHub authorization…")),
            )
            .child(
                div()
                    .mt(px(2.0))
                    .text_size(px(11.0))
                    .line_height(relative(1.5))
                    .text_color(hsla(text.page_tertiary))
                    .child(paragraph(hint)),
            );
        inset()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(loader(13.0, hsla(text.page_secondary)))
            .child(says)
            .child(cancel)
    }

    /// The CLI waits for its code to be typed on GitHub's page.
    fn code(
        &self,
        attempt: &Attempt,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let text = &palette.theme.color.text;
        let (dim, soft) = (hsla(text.page_tertiary), hsla(text.page_secondary));
        let head = |says: &str| {
            div()
                .mb(px(6.0))
                .text_size(px(11.0))
                .line_height(relative(1.5))
                .text_color(dim)
                .child(label(says.to_uppercase()).spacing(0.06))
        };
        let Some(code) = attempt.code.clone() else {
            return inset().child(head("Starting gh auth…")).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .line_height(relative(1.5))
                    .text_color(soft)
                    .child(loader(13.0, soft))
                    .child(label("Waiting for the device code…")),
            );
        };
        let shown = div()
            .py(px(4.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .bg(white(0.06))
            .font_family(mono(cx))
            .font_weight(FontWeight::BOLD)
            .text_size(px(18.0))
            .line_height(relative(1.5))
            .text_color(palette.high())
            .child(label(code.clone()).spacing(0.18));
        let says = if self.copied.is_on() {
            "Copied"
        } else {
            "Copy"
        };
        let copy = quiet(says, [24.0, 9.0, 11.0], 0.12, palette, window, cx).on_click(cx.listener(
            move |this, _, _, cx| {
                this.copied
                    .copy(code.clone(), COPIED, |this| &mut this.copied, cx);
            },
        ));
        let page = attempt.page.clone().map(|page| {
            quiet("Open browser", [24.0, 9.0, 11.0], 0.12, palette, window, cx)
                .role(Role::Link)
                .child(icon(Icon::ExternalLink, 10.0))
                .on_click(move |_, _, cx| {
                    open_page(&page, cx);
                })
        });
        let hint = "Paste this code into the GitHub tab that just opened, then come back here \
                    — we'll continue automatically once you authorize.";
        inset()
            .child(head("One-time code"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(shown)
                    .child(copy)
                    .children(page),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(hsla(text.page_tertiary))
                    .child(paragraph(hint)),
            )
    }
}

/// One of the two ways to sign in.
fn big(
    name: &'static str,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut Context<GitHub>,
) -> Stateful<Div> {
    ringed(pressable(name, name), name, 8.0, window, cx)
        .relative()
        .justify_center()
        .h(px(40.0))
        .px(px(13.0))
        .rounded(px(8.0))
        .border_1()
        .text_size(px(13.0))
        .line_height(relative(1.5))
        .font_weight(FontWeight::SEMIBOLD)
        .when(!is_enabled, |button| button.cursor_not_allowed())
}

/// `color` in a button that can't be pressed. The button fades as a whole, so
/// what is in it does so over the page and not over the button.
fn off(color: Hsla, palette: Palette) -> Hsla {
    let page = Rgba::from(hsla(palette.theme.color.surface.page));
    let color = Rgba::from(color);
    let part = |under: f32, over: f32| under + (over - under) * color.a * 0.55;
    Rgba {
        r: part(page.r, color.r),
        g: part(page.g, color.g),
        b: part(page.b, color.b),
        a: 1.0,
    }
    .into()
}

fn at_left(mark: gpui::AnyElement) -> Div {
    // The place is counted from inside the border.
    div().absolute().left(px(13.0)).child(mark)
}

/// The box of a sign-in that waits.
fn inset() -> Div {
    div()
        .mx(px(12.0))
        .mb(px(11.0))
        .py(px(11.0))
        .px(px(12.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(white(0.08))
        .bg(white(0.03))
}

impl Render for GitHub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let text = &palette.theme.color.text;
        let shown = self.shown.borrow().clone();
        let waits_for = shown.attempt.as_ref().map(|attempt| attempt.by);
        let head = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .py(px(11.0))
            .px(px(12.0))
            .line_height(relative(1.5))
            .child(
                div()
                    .text_color(hsla(text.page))
                    .child(icon(Icon::Github, 14.0)),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label("GitHub")),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .relative()
                    .top(px(-1.0))
                    .text_color(hsla(text.page_tertiary))
                    .child(label("Pick one")),
            );
        let ways = div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .px(px(12.0))
            .pb(px(11.0))
            .child(self.oauth(waits_for, palette, window, cx))
            .child(self.cli(&shown, waits_for, palette, window, cx));
        let waiting = shown.attempt.as_ref().map(|attempt| match attempt.by {
            Method::Oauth => self.waiting(palette, window, cx),
            Method::Cli => self.code(attempt, palette, window, cx),
        });
        let stopped = self.is_stopped.then(|| SharedString::from(STOPPED));
        let error = shown.error.clone().map(SharedString::from).or(stopped);
        let error = error.filter(|_| waits_for.is_none()).map(|error| {
            div()
                .px(px(12.0))
                .pb(px(10.0))
                .text_size(px(11.0))
                .line_height(relative(1.5))
                .text_color(Hsla::from(gpui::rgb(RED)).opacity(0.92))
                .child(paragraph(error))
        });
        let can_skip = waits_for.is_none();
        let skip = words("Skip — pick later", 11.5, palette, window, cx)
            .h(px(26.0))
            .px(px(11.0))
            .relative()
            .top(px(-1.0))
            .when(!can_skip, |button| button.opacity(0.5).cursor_not_allowed())
            .when(can_skip, |button| {
                button.on_click(cx.listener(|this, _, _, _| this.setup.skip_github()))
            });
        let stop = (waits_for == Some(Method::Cli)).then(|| {
            quiet(
                "Stop waiting",
                [26.0, 11.0, 11.5],
                0.10,
                palette,
                window,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.is_stopped = true;
                this.setup.stop_connecting_github();
                cx.notify();
            }))
        });
        let foot = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .py(px(8.0))
            .px(px(10.0))
            .border_t_1()
            .border_color(white(0.05))
            .bg(gpui::black().opacity(0.18))
            // What it is in doesn't cut it at its corners.
            .rounded_b(px(9.0))
            .child(skip)
            .children(stop);
        placed(
            panel()
                .child(head)
                .child(ways)
                .children(waiting)
                .children(error)
                .child(foot),
        )
    }
}

/// What came of it.
pub fn settled(connected: Option<&Connected>, palette: Palette) -> Div {
    const GOOD: u32 = 0x4a_de_80;
    let text = &palette.theme.color.text;
    let dim = hsla(text.page_tertiary);
    let login = connected.and_then(|connected| connected.login.as_ref());
    let end = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(11.0))
        .text_color(hsla(text.page_secondary));
    let end = match (login, connected) {
        (Some(login), _) => {
            let mark = icon(Icon::Check, 11.0).stroke(2.6);
            let good = Hsla::from(gpui::rgb(GOOD)).opacity(0.92);
            end.child(div().text_color(good).child(mark))
                .child(label(format!("@{login}")))
        }
        (None, None) => end.text_color(dim).child(label("Skipped")),
        (None, Some(_)) => end.text_color(dim).child(label("—")),
    };
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .mt(px(12.0))
        .py(px(10.0))
        .px(px(12.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(white(0.08))
        .bg(white(0.02))
        .line_height(relative(1.5))
        .child(
            div()
                .text_color(hsla(text.page_secondary))
                .child(icon(Icon::Github, 13.0)),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(label("GitHub")),
        )
        .child(end)
}
