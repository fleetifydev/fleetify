//! The settings (`settings-page.tsx`), which take the whole window: their
//! pages' names beside the page that shows.

mod account;
mod appearance;
mod bypass;
mod devices;
mod diagnostics;
mod general;
mod parts;
mod plugins;
mod providers;
mod remote;
mod routers;
mod rules;
mod voice;

use gpui::{div, prelude::*, px, relative, AnyView, App, Context, Entity, FontWeight, Window};

use self::account::AccountPage;
use self::appearance::Appearance;
use self::diagnostics::Diagnostics;
use self::general::General;
use self::plugins::Plugins;
use self::providers::Providers;
use self::remote::Remote;
use self::routers::RoutersPage;
use self::rules::Rules;
use self::voice::Voice;
pub use self::voice::VoiceModels;
use crate::assets::Icon;
use crate::sidebar::footer::{ask_for_feedback, footer, open_docs, AccountRow};
use crate::sidebar::{panel, SideRow};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::icon::icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};
use crate::ui::{in_turn, nudged};

/// A page of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Account,
    General,
    Theme,
    Providers,
    Plugins,
    Remote,
    Voice,
    Routers,
    Rules,
    Tools,
    Diagnostics,
}

impl Tab {
    /// In the order they are listed.
    const ALL: [Self; 11] = [
        Self::Account,
        Self::General,
        Self::Theme,
        Self::Providers,
        Self::Plugins,
        Self::Remote,
        Self::Voice,
        Self::Routers,
        Self::Rules,
        Self::Tools,
        Self::Diagnostics,
    ];

    fn look(self) -> (&'static str, Icon) {
        match self {
            Self::Account => ("Account", Icon::User),
            Self::General => ("General", Icon::Settings),
            Self::Theme => ("Theme", Icon::Palette),
            Self::Providers => ("Providers", Icon::Cpu),
            Self::Plugins => ("Plugins", Icon::Plug),
            Self::Remote => ("Remote", Icon::Server),
            Self::Voice => ("Voice", Icon::Mic),
            Self::Routers => ("Routers", Icon::Route),
            Self::Rules => ("Rules", Icon::FileCode),
            Self::Tools => ("Tools & MCPs", Icon::Webhook),
            Self::Diagnostics => ("Diagnostics", Icon::Bug),
        }
    }
}

pub struct SettingsPage {
    state: Entity<AppState>,
    shows: Tab,
    /// What is under the page's name. Nothing for a page that isn't written.
    section: Option<AnyView>,
    names: SmoothScroll,
    scroll: SmoothScroll,
    account: Entity<AccountRow>,
}

impl SettingsPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&state, window, Self::follow).detach();
        let shows = state.read(cx).settings.unwrap_or(Tab::General);
        let mut page = Self {
            account: cx.new(|_| AccountRow::new(state.clone(), true)),
            state,
            shows,
            section: None,
            names: SmoothScroll::default(),
            scroll: SmoothScroll::default(),
        };
        page.section = page.section(window, cx);
        page
    }

    /// Shows the page that the state names.
    fn follow(&mut self, state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = state.read(cx).settings;
        if let Some(tab) = tab.filter(|tab| *tab != self.shows) {
            self.shows = tab;
            self.scroll = SmoothScroll::default();
            self.section = self.section(window, cx);
        }
        cx.notify();
    }

    fn section(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        let state = self.state.clone();
        let section = match self.shows {
            Tab::Account => cx.new(|cx| AccountPage::new(state, window, cx)).into(),
            Tab::General => {
                let scroll = self.scroll.clone();
                cx.new(|cx| General::new(state, scroll, cx)).into()
            }
            Tab::Theme => cx.new(|_| Appearance::new(state)).into(),
            Tab::Plugins => cx.new(|_| Plugins::new(state)).into(),
            Tab::Rules => cx.new(|cx| Rules::new(state, cx)).into(),
            Tab::Diagnostics => cx.new(|_| Diagnostics::new(state)).into(),
            Tab::Providers => cx.new(|cx| Providers::new(state, window, cx)).into(),
            Tab::Routers => cx.new(|cx| RoutersPage::new(state, window, cx)).into(),
            Tab::Voice => cx.new(|cx| Voice::new(state, window, cx)).into(),
            Tab::Remote => cx.new(|cx| Remote::new(state, cx)).into(),
            Tab::Tools => return None,
        };
        Some(section)
    }

    fn sidebar(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tabs = Tab::ALL.map(|tab| {
            let (name, shown) = tab.look();
            let state = self.state.clone();
            SideRow::new(name, icon(shown, 16.0).into_any_element())
                .active(tab == self.shows)
                .show(palette, window, cx)
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| state.open_settings(tab, cx));
                })
        });
        type Leads = fn(&Entity<AppState>, &mut Window, &mut App);
        let help: [(&'static str, Icon, Leads); 2] = [
            ("Get Help", Icon::Help, open_docs),
            ("Give Feedback", Icon::MessageCircle, ask_for_feedback),
        ];
        let help = help.map(|(name, shown, leads)| {
            let state = self.state.clone();
            SideRow::new(name, icon(shown, 16.0).into_any_element())
                .show(palette, window, cx)
                .on_click(move |_, window, cx| leads(&state, window, cx))
                .into_any_element()
        });
        let width = self.state.read(cx).sidebar_width;
        let names = self
            .names
            .area("names", window, cx)
            .child(div().px(px(6.0)).children(tabs));
        let title = div()
            .flex_none()
            .flex()
            .pt(px(12.0 + 6.0))
            .px(px(16.0))
            .pb(px(10.0))
            .text_size(px(15.0))
            .line_height(relative(1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label("Settings").spacing(-0.01));
        let names = self.names.with_thumb("names", names, palette);
        let account = footer(help.into(), self.account.clone(), palette);
        panel(width, palette).child(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(title)
                .child(names.flex_1().min_h_0().w_full())
                .child(account),
        )
    }

    fn page(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (name, _) = self.shows.look();
        let title = div()
            .flex()
            .mb(px(24.0))
            .text_size(px(24.0))
            .line_height(relative(1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label(name).spacing(-0.022));
        let content = div()
            .w_full()
            .max_w(px(760.0))
            .mx_auto()
            .pt(px(8.0))
            .px(px(40.0))
            .pb(px(56.0))
            .child(title)
            .map(|page| match &self.section {
                Some(section) => page.child(section.clone()),
                None => page.child(
                    div()
                        .text_size(px(12.5))
                        .line_height(relative(1.6))
                        .text_color(palette.low())
                        .child(paragraph("This page isn't here yet.")),
                ),
            });
        let area = self.scroll.area(name, window, cx).child(content);
        self.scroll
            .with_thumb("settings", area, palette)
            .flex_1()
            .min_w_0()
            .h_full()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let sidebar = self.sidebar(palette, window, cx);
        let page = self.page(palette, window, cx);
        nudged().flex().child(sidebar).child(
            in_turn(1)
                .flex_1()
                .min_w_0()
                .h_full()
                .pr(px(8.0))
                .flex()
                .child(page),
        )
    }
}
