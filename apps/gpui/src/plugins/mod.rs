//! The plugins (`marketplace/MarketplacePage.tsx`): what there is to install,
//! what is installed, and where plugins come from.

mod browse;
mod card;
mod changelog;
mod connections;
mod detail;
mod info;
mod install_dialog;
mod installed;
pub(crate) mod kit;
mod prose;
mod review;
mod secrets;
mod source_dialog;
mod sources;
mod store;
mod uninstall_dialog;

use std::rc::Rc;
use std::time::Duration;

use fleetify_client::protocol::PluginInstall;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::plugins::{Address, Search};
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, App, Context, Div,
    Entity, FontWeight, Pixels, SharedString, Subscription, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};

use self::browse::Catalog;
use self::card::Icons;
use self::connections::{Connections, Wanted};
use self::detail::{Back, DetailPage};
use self::install_dialog::{InstallDialog, Offer};
use self::installed::Installed;
use self::kit::{button, ground, words, Skin};
use self::review::ReviewDialog;
pub use self::store::PluginStore;
use self::uninstall_dialog::UninstallDialog;
use crate::assets::Icon;
use crate::overlays::Overlays;
use crate::state::{AppState, PAGE_GAP};
use crate::theme::{curve, palette, Palette};
use crate::ui::field::field;
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

/// What the page shows.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Discover,
    Installed,
    Sources,
}

impl View {
    fn title(self) -> &'static str {
        match self {
            Self::Discover => "Discover",
            Self::Installed => "Installed",
            Self::Sources => "Sources",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Discover => "Plugins, skills, MCPs and hooks for your agents.",
            Self::Installed => "What's currently active across your agents.",
            Self::Sources => "Plugin catalogs Fleet pulls plugins from.",
        }
    }
}

pub struct PluginsPage {
    state: Entity<AppState>,
    store: Entity<PluginStore>,
    connections: Entity<Connections>,
    view: View,
    /// The plugin whose own page is open over the view.
    detail: Option<(Entity<DetailPage>, Subscription)>,
    /// The dialogs over the page.
    over: Entity<Overlays>,
    query: Entity<InputState>,
    search: Search,
    catalog: Catalog,
    installed: Vec<Rc<Installed>>,
    icons: Icons,
    scroll: SmoothScroll,
}

impl PluginsPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (store, mcp, overlays) = {
            let state = state.read(cx);
            (
                state.plugins.clone(),
                state.mcp.clone(),
                state.overlays.clone(),
            )
        };
        store.update(cx, PluginStore::look).detach();
        let query = field("Search plugins, skills, MCPs…", window, cx);
        cx.subscribe(&query, |this, query, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.search.query = query.read(cx).value().into();
                this.follow(cx);
            }
        })
        .detach();
        cx.observe_in(&store, window, |this, _, window, cx| {
            this.follow(cx);
            this.ask(window, cx);
        })
        .detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.ask(window, cx);
            cx.notify();
        })
        .detach();
        // An update waits while something else is open over the page.
        let over = cx.new(|_| Overlays::on_page());
        for over in [&overlays, &over] {
            cx.observe_in(over, window, |this, _, window, cx| this.ask(window, cx))
                .detach();
        }
        let connections = cx.new(|cx| Connections::new(mcp, cx));
        cx.observe(&connections, |_, _, cx| cx.notify()).detach();
        cx.on_release(|this, cx| {
            this.icons.forget(cx);
            // Nobody sees any more what didn't work.
            this.store.update(cx, |store, cx| store.forget_failures(cx));
        })
        .detach();
        let mut page = Self {
            state,
            store,
            connections,
            view: View::default(),
            detail: None,
            over,
            query,
            search: Search::default(),
            catalog: Catalog::default(),
            installed: Vec::new(),
            icons: Icons::default(),
            scroll: SmoothScroll::default(),
        };
        page.follow(cx);
        page
    }

    /// The dialogs over the page.
    pub fn over(&self) -> &Entity<Overlays> {
        &self.over
    }

    /// Lays out what is known by now.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let known = store.known();
        self.catalog.follow(store, &self.search, &mut self.icons);
        let installs = known.installs().iter();
        self.installed = installs
            .map(|install| Rc::new(Installed::of(install, known, &mut self.icons)))
            .collect();
        self.look_at_servers(cx);
        cx.notify();
    }

    /// Has the servers looked at that nobody has looked at yet, where the rows
    /// have a button to connect them.
    fn look_at_servers(&self, cx: &mut Context<Self>) {
        if self.view != View::Installed || self.detail.is_some() {
            return;
        }
        let rows = self.installed.iter().filter(|row| row.is_on);
        let servers: Vec<String> = rows.flat_map(|row| row.servers.iter().cloned()).collect();
        self.connections.update(cx, |connections, cx| {
            connections.look(&servers, Wanted::Unknown, cx);
        });
    }

    /// Goes to a view, or back to what there is to discover from the one that
    /// shows.
    fn show(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = if self.view == view {
            View::default()
        } else {
            view
        };
        self.scroll.reset();
        self.store.update(cx, |store, cx| {
            store.forget_failures(cx);
            if self.view == View::Installed {
                store.read_backups(cx);
            }
        });
        self.look_at_servers(cx);
        cx.notify();
    }

    /// Opens the page of a plugin.
    fn open(&mut self, address: Address, cx: &mut Context<Self>) {
        let (state, connections) = (self.state.clone(), self.connections.clone());
        let over = self.over.clone();
        let page = cx.new(|cx| DetailPage::new(state, connections, over, address, cx));
        let back = cx.subscribe(&page, |this, _, _: &Back, cx| {
            this.detail = None;
            this.store.update(cx, |store, cx| store.forget_failures(cx));
            this.look_at_servers(cx);
            cx.notify();
        });
        self.detail = Some((page, back));
        self.store.update(cx, |store, cx| store.forget_failures(cx));
        cx.notify();
    }

    /// Asks whether to install the plugin at `address`.
    fn offer(&self, address: &Address, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let mut catalog = store.known().catalog().iter();
        let Some(entry) = catalog.find(|entry| Address::of_entry(entry) == *address) else {
            return;
        };
        let offer = Offer {
            source_id: entry.source_id.clone(),
            source_name: entry.source_name.clone(),
            is_official: entry.source_is_official,
            path: entry.path.clone(),
            manifest: entry.manifest.clone(),
        };
        open_offer(&self.state, &self.over, offer, window, cx);
    }

    /// Has the user look at an update that brings more than it says, where
    /// updates show and nothing is over them.
    fn ask(&self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let shows_updates = self.view == View::Installed || self.detail.is_some();
        let is_busy = state.overlays.read(cx).is_busy() || self.over.read(cx).is_busy();
        if !shows_updates || state.is_covered() || is_busy {
            return;
        }
        if let Some(dialog) = ReviewDialog::new(self.state.clone(), cx) {
            self.over.update(cx, |over, cx| {
                over.open_dialog(&dialog, window, cx);
            });
        }
    }

    /// Goes to the field that plugins are looked for in. False where there is
    /// none.
    pub fn search(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let has_field = self.view == View::Discover
            && self.detail.is_none()
            && !self.store.read(cx).known().sources().is_empty();
        if has_field {
            self.query.update(cx, |query, cx| query.focus(window, cx));
        }
        has_field
    }

    fn head(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let title = div()
            .flex()
            .text_size(px(22.0))
            .line_height(relative(1.1))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label(self.view.title()).spacing(-0.01));
        let about = div()
            .flex()
            .text_size(px(12.0))
            .text_color(palette.dim())
            .child(label(self.view.about()).cut());
        let count = self.store.read(cx).known().installs().len();
        let installed = match count {
            0 => "Installed".to_owned(),
            count => format!("Installed {count}"),
        };
        let mut pills = Vec::with_capacity(2);
        for (view, mark, says) in [
            (View::Installed, Icon::Check, installed),
            (View::Sources, Icon::Settings, "Sources".to_owned()),
        ] {
            let is_on = self.view == view;
            let skin = Skin::choice(is_on, true, 7.0, palette);
            // The same button whatever the count is, so that it keeps the
            // keyboard.
            let pill = button(view.title(), skin, true, window, cx)
                .aria_label(says.clone())
                .aria_selected(is_on)
                .gap(px(5.0))
                .py(px(5.0))
                .px(px(10.0))
                .child(icon(mark, 11.0));
            let pill = words(pill, says, 11.5, FontWeight::MEDIUM);
            pills.push(pill.on_click(cx.listener(move |this, _, _, cx| this.show(view, cx))));
        }
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .mb(px(18.0))
            .child(
                div()
                    .min_w_0()
                    .child(high(24.2, title, palette))
                    .child(high(17.4, about, palette).mt(px(4.0))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .children(pills),
            )
    }
}

impl Render for PluginsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let place = div().relative().flex_1().min_w_0().h_full();
        if let Some((detail, _)) = &self.detail {
            return place.child(detail.clone()).child(self.over.clone());
        }
        let palette = palette(window, cx);
        let column = Column {
            widest: 1080.0,
            beside: 32.0,
            below: 56.0,
        };
        let room = column.room(&self.state, window, cx);
        let head = self.head(palette, window, cx);
        let content = match self.view {
            View::Discover => self.browse(room, palette, window, cx),
            View::Installed => self.installed(palette, window, cx),
            View::Sources => self.sources(palette, window, cx),
        };
        let content = column.show(vec![head.into_any_element(), content.into_any_element()]);
        let page = page("plugins", &self.scroll, content, palette, window, cx);
        place
            .child(coming("enter", 8.0, page))
            .child(self.over.clone())
    }
}

/// How wide the whole page is.
fn page_width(state: &Entity<AppState>, window: &Window, cx: &App) -> Pixels {
    let state = state.read(cx);
    let sidebar = if state.sidebar_open {
        state.sidebar_width
    } else {
        0.0
    };
    window.viewport_size().width - px(sidebar + PAGE_GAP)
}

/// The column in the middle of a page.
struct Column {
    widest: f32,
    beside: f32,
    below: f32,
}

impl Column {
    /// How wide what is in it is.
    fn room(&self, state: &Entity<AppState>, window: &Window, cx: &App) -> Pixels {
        page_width(state, window, cx).min(px(self.widest)) - px(2.0 * self.beside)
    }

    fn show(&self, parts: Vec<AnyElement>) -> Div {
        div()
            .w_full()
            .max_w(px(self.widest))
            .mx_auto()
            .pt(px(4.0))
            .px(px(self.beside))
            .pb(px(self.below))
            .children(parts)
    }
}

/// A page that scrolls, under the strip that the window is moved by.
fn page(
    name: &'static str,
    scroll: &SmoothScroll,
    content: Div,
    palette: Palette,
    window: &mut Window,
    cx: &App,
) -> Div {
    const STRIP: f32 = 44.0;
    let area = scroll
        .area(name, window, cx)
        .child(content)
        // Its own padding is not in what scrolls.
        .child(div());
    let area = scroll.with_thumb(name, area, palette);
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .bg(ground(palette))
        .text_color(palette.high())
        .child(div().flex_none().h(px(STRIP)))
        .child(area.flex_1().min_h_0().w_full())
}

/// Has a page come up from `below`.
fn coming(name: &'static str, below: f32, page: Div) -> impl IntoElement {
    const COMES: Duration = Duration::from_millis(260);
    let comes = Animation::new(COMES).with_easing(curve(easing::ARRIVE));
    page.with_animation(name, comes, move |page, time| {
        page.opacity(time).top(px(below * (1.0 - time)))
    })
}

/// Asks whether to install a plugin.
fn open_offer(
    state: &Entity<AppState>,
    over: &Entity<Overlays>,
    offer: Offer,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog = cx.new(|cx| InstallDialog::new(state.clone(), offer, window, cx));
    over.update(cx, |over, cx| over.open_dialog(&dialog, window, cx));
}

/// Asks whether to take a plugin away.
fn open_uninstall(
    state: &Entity<AppState>,
    over: &Entity<Overlays>,
    install: &PluginInstall,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog = cx.new(|cx| UninstallDialog::new(state.clone(), install, cx));
    over.update(cx, |over, cx| over.open_dialog(&dialog, window, cx));
}

/// Tells the user what didn't work, also once the page is gone.
fn tell_failure(
    state: &Entity<AppState>,
    title: impl Into<SharedString>,
    call: Task<Result<(), String>>,
    window: &Window,
    cx: &App,
) {
    let (overlays, title) = (state.read(cx).overlays.clone(), title.into());
    let told = window.spawn(cx, async move |cx| {
        if let Err(why) = call.await {
            crate::overlays::tell(&overlays, title, why, cx);
        }
    });
    told.detach();
}
