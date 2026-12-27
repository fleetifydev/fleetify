//! The page of one plugin (`detail/PluginDetailPage.tsx`).

use std::cell::Cell;

use fleetify_client::protocol::{PluginDetail, PluginInstall, PluginScopeKind};
use fleetify_content::markdown::Content;
use fleetify_viewmodel::plugins::{self, provider_rows, Address, ProviderRow, Update, Wanted};
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Context, Div, Entity, EventEmitter,
    FocusHandle, FontWeight, Role, SharedString, Toggled, Window,
};

use super::changelog::{on_card, Changelog};
use super::connections::{controls, primary, quiet_frame, Connections};
use super::info::{info, WIDTH};
use super::install_dialog::Offer;
use super::kit::{button, card, words, wrong_line, Skin, TURNS};
use super::prose::{prose, read, Paper, Pictures};
use super::review::notices;
use super::secrets::SecretsEditor;
use super::store::PluginStore;
use super::{open_offer, open_uninstall, tell_failure};
use crate::assets::{mono, Icon};
use crate::overlays::Overlays;
use crate::settings::parts::{line, small_text, GREEN};
use crate::settings::providers::kit::check_box;
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::{is_ringed, own_focus, own_ring, pressable};
use crate::ui::icon::icon;
use crate::ui::logo::{logo, logo_height};
use crate::ui::mark::turning;
use crate::ui::page::{coming, page, Column};
use crate::ui::picture::{tile, PluginIcon};
use crate::ui::rich::{rich, Look, Wrap};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;
use crate::workspace::selecting::Selecting;

/// The user goes back to where they came from.
pub struct Back;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Overview,
    Components,
    Scopes,
    Settings,
    Changelog,
}

impl Tab {
    const ALL: [Self; 5] = [
        Self::Overview,
        Self::Components,
        Self::Scopes,
        Self::Settings,
        Self::Changelog,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Components => "Components",
            Self::Scopes => "Scopes",
            Self::Settings => "Settings",
            Self::Changelog => "Changelog",
        }
    }
}

/// What is known of the plugin.
enum Known {
    Reading,
    Missing(SharedString),
    Here(Box<Shown>),
}

struct Shown {
    detail: PluginDetail,
    /// Whether it is only what is installed that tells of it.
    is_local: bool,
    icon: Option<PluginIcon>,
    readme: Option<Content>,
    changelog: Changelog,
}

/// The parts of the page that the keyboard goes to, from the top.
#[derive(Clone, Copy)]
enum Part {
    Back,
    Head,
    Tabs,
    Updates,
}
/// How wide the reason is at the most that something failed for.
const WHY: f32 = 260.0;
const COLUMN: Column = Column {
    widest: 920.0,
    beside: 24.0,
    below: 40.0,
};

pub struct DetailPage {
    state: Entity<AppState>,
    store: Entity<PluginStore>,
    connections: Entity<Connections>,
    over: Entity<Overlays>,
    address: Address,
    known: Known,
    tab: Tab,
    /// The install, with its version, that the servers were looked at for.
    looked_at: Option<(String, String)>,
    /// Whether the plugin was to be installed, as Fleetify does itself with
    /// some.
    has_set_up: bool,
    /// The secrets of that one, from when they are first shown.
    secrets: Option<((String, String), Entity<SecretsEditor>)>,
    pub(super) pictures: Pictures,
    scroll: SmoothScroll,
    selecting: Selecting,
    around: [FocusHandle; 4],
}

impl EventEmitter<Back> for DetailPage {}

impl DetailPage {
    pub fn new(
        state: Entity<AppState>,
        connections: Entity<Connections>,
        over: Entity<Overlays>,
        address: Address,
        cx: &mut Context<Self>,
    ) -> Self {
        let (store, runtime) = {
            let state = state.read(cx);
            (state.plugins.clone(), state.runtime.clone())
        };
        let asked = address.has_source().then(|| {
            let (source, path) = (address.source_id.clone(), address.path.clone());
            store.read(cx).detail(source, path)
        });
        cx.spawn(async move |this, cx| {
            let answer = match asked {
                Some(asked) => asked.await,
                None => Err(NOT_FOUND.to_owned()),
            };
            let _ = this.update(cx, |this, cx| this.read(answer, cx));
        })
        .detach();
        cx.observe(&store, |this, _, cx| this.follow(cx)).detach();
        cx.observe(&connections, |_, _, cx| cx.notify()).detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        cx.on_release(|this, cx| {
            this.pictures.forget(cx);
            if let Known::Here(shown) = &this.known {
                if let Some(icon) = &shown.icon {
                    icon.forget(cx);
                }
            }
        })
        .detach();
        Self {
            state,
            store,
            connections,
            over,
            address,
            known: Known::Reading,
            tab: Tab::default(),
            looked_at: None,
            has_set_up: false,
            secrets: None,
            pictures: Pictures::new(runtime),
            scroll: SmoothScroll::default(),
            selecting: Selecting::new(cx),
            around: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    /// Shows what a source says of the plugin, or else what is installed of it.
    fn read(&mut self, answer: Result<PluginDetail, String>, cx: &mut Context<Self>) {
        let (detail, is_local) = match answer {
            Ok(detail) => (detail, false),
            Err(why) => {
                let known = self.store.read(cx).known();
                match known.local_detail(&self.address) {
                    Some(detail) => (detail, true),
                    None => {
                        self.known = Known::Missing(why.into());
                        return cx.notify();
                    }
                }
            }
        };
        let readme = detail.readme_md.as_deref();
        let readme = readme.filter(|text| !text.trim().is_empty()).map(read);
        let changelog = Changelog::of(detail.changelog_md.as_deref());
        for text in readme.iter().chain(changelog.texts()) {
            self.pictures.load_known(text, cx);
        }
        self.known = Known::Here(Box::new(Shown {
            icon: detail.manifest.icon.as_deref().and_then(PluginIcon::read),
            detail,
            is_local,
            readme,
            changelog,
        }));
        self.follow(cx);
    }

    /// Keeps up with what is installed.
    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Known::Here(shown) = &mut self.known else {
            return;
        };
        let known = self.store.read(cx).known();
        if shown.is_local {
            match known.local_detail(&self.address) {
                Some(detail) => shown.detail = detail,
                None => {
                    self.known = Known::Missing(NOT_FOUND.into());
                    return;
                }
            }
        }
        let install = known.install_of_detail(&shown.detail);
        let at = install.map(|install| (install.id.clone(), install.version.clone()));
        let servers = install.map(|install| install.mcp_servers.clone());
        let is_missing = install.is_none() && known.is_detail_built_in(&shown.detail);
        if is_missing && !self.has_set_up {
            self.has_set_up = true;
            // One that failed waits for the user.
            if self.store.read(cx).github_failure().is_none() {
                self.store.update(cx, PluginStore::set_up_github);
            }
        }
        if self.looked_at == at {
            return;
        }
        self.looked_at = at;
        if let Some(servers) = servers {
            self.connections.update(cx, |connections, cx| {
                connections.look(&servers, Wanted::All, cx);
            });
        }
    }

    /// A part of the page, which comes in sight when the keyboard goes there.
    fn around(&self, part: Part, content: impl IntoElement, window: &Window, cx: &App) -> Div {
        let focus = &self.around[part as usize];
        div()
            .relative()
            .track_focus(focus)
            .child(content)
            .children(self.scroll.follow(focus, None, window, cx))
    }

    fn back(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const SAYS: &str = "Back to Plugins";
        let skin = Skin::choice(false, false, 5.0, palette);
        let back = button(SAYS, skin, true, window, cx)
            .gap(px(6.0))
            .py(px(5.0))
            .pl(px(6.0))
            .pr(px(8.0))
            .child(icon(Icon::ArrowLeft, 13.0));
        let back = words(back, SAYS, 12.5, FontWeight::MEDIUM)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Back)));
        let back = self.around(Part::Back, back, window, cx);
        div().flex().mb(px(16.0)).child(back)
    }

    fn head(
        &self,
        shown: &Shown,
        install: Option<&PluginInstall>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let controls = self.controls(&shown.detail, install, palette, window, cx);
        let controls = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_end()
            .gap(px(6.0))
            .children(controls);
        // The card's own sides, the icon and the gaps.
        const TAKEN: f32 = 38.0 + 48.0 + 32.0;
        let store = self.store.read(cx);
        let failed = match install {
            Some(install) => store.known().failure(&install.id).is_some(),
            None => {
                store.known().is_detail_built_in(&shown.detail) && store.github_failure().is_some()
            }
        };
        // The controls are at the most about this wide.
        let beside = if failed { WHY } else { 150.0 };
        let room = f32::from(COLUMN.room(&self.state, window, cx)) - TAKEN - beside;
        let head = card(palette)
            .flex()
            .items_start()
            .gap(px(16.0))
            .py(px(16.0))
            .px(px(18.0))
            .child(tile(shown.icon.as_ref(), [48.0, 10.0, 31.0, 19.0], palette))
            .child(about(&shown.detail, room, palette, cx))
            .child(controls);
        self.around(Part::Head, head, window, cx).mb(px(18.0))
    }

    /// What the user can do with the plugin.
    fn controls(
        &self,
        detail: &PluginDetail,
        install: Option<&PluginInstall>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let known = self.store.read(cx).known();
        let is_built_in = known.is_detail_built_in(detail);
        let Some(install) = install else {
            if is_built_in {
                let Some(why) = self.store.read(cx).github_failure() else {
                    let waits = primary("Setting up…", false, palette, window, cx);
                    return vec![waits.into_any_element()];
                };
                let retry = primary("Retry", true, palette, window, cx);
                let retry = retry.on_click(cx.listener(|this, _, _, cx| {
                    this.store.update(cx, PluginStore::set_up_github);
                }));
                let why = wrong_line(why, 11.5).max_w(px(WHY)).text_right();
                return vec![retry.into_any_element(), why.into_any_element()];
            }
            let offer = Offer {
                source_id: detail.source_id.clone(),
                source_name: detail.source_name.clone(),
                is_official: detail.source_is_official,
                path: detail.path.clone(),
                manifest: detail.manifest.clone(),
            };
            let get = primary("Get", true, palette, window, cx);
            let get = get.on_click(cx.listener(move |this, _, window, cx| {
                open_offer(&this.state, &this.over, offer.clone(), window, cx);
            }));
            return vec![get.into_any_element()];
        };
        let is_kept = is_built_in || known.is_kept(install);
        let failure = known.failure(&install.id).map(str::to_owned);
        let mut all = Vec::new();
        if let Some(update) = Update::between(install, &detail.manifest) {
            let says = format!("Update to v{}", update.to);
            let id = install.id.clone();
            let updates = primary(&says, true, palette, window, cx);
            let updates = updates.on_click(cx.listener(move |this, _, _, cx| {
                this.store
                    .update(cx, |store, cx| store.update(&id, None, cx));
            }));
            all.push(updates.into_any_element());
        }
        all.extend(failure.map(|why| {
            wrong_line(why, 11.5)
                .max_w(px(WHY))
                .text_right()
                .into_any_element()
        }));
        let servers = &install.mcp_servers;
        all.extend(controls(
            &self.connections,
            servers,
            &self.state,
            window,
            cx,
        ));
        if !is_kept {
            const SAYS: &str = "Uninstall";
            let removed = install.clone();
            let removes = quiet_frame(SAYS, true, palette, window, cx);
            let removes = removes.child(icon(Icon::Trash2, 11.0));
            let removes = words(removes, SAYS, 12.0, FontWeight::MEDIUM);
            let removes = removes.on_click(cx.listener(move |this, _, window, cx| {
                open_uninstall(&this.state, &this.over, &removed, window, cx);
            }));
            all.push(removes.into_any_element());
        }
        all
    }

    fn tabs(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut tabs = Vec::with_capacity(Tab::ALL.len());
        for tab in Tab::ALL {
            let is_on = self.tab == tab;
            let weight = if is_on {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            };
            let skin = Skin::choice(is_on, false, 5.0, palette);
            let shown = button(tab.name(), skin, true, window, cx)
                .role(Role::Tab)
                .aria_selected(is_on)
                .py(px(5.0))
                .px(px(10.0));
            let shown = words(shown, tab.name(), 12.0, weight);
            tabs.push(shown.on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                this.selecting.texts.clear();
                cx.notify();
            })));
        }
        let tabs = div().flex().gap(px(2.0)).pl(px(1.0)).children(tabs);
        self.around(Part::Tabs, tabs, window, cx).mb(px(14.0))
    }

    fn body(
        &mut self,
        install: Option<&PluginInstall>,
        width: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.tab == Tab::Settings {
            return self.settings(install, palette, window, cx);
        }
        let Known::Here(shown) = &self.known else {
            return div();
        };
        let drawn = Cell::new(0);
        let paper = Paper {
            pictures: &self.pictures,
            palette,
            width,
            leading: 1.6,
            texts: &self.selecting.texts,
            drawn: &drawn,
        };
        let selecting: fn(&mut Self) -> &mut Selecting = |this| &mut this.selecting;
        match self.tab {
            Tab::Overview => match &shown.readme {
                Some(text) => {
                    let text = on_card(&paper, |paper| {
                        prose("readme", text, paper, window, cx).into_any_element()
                    });
                    self.selecting.in_area(text, selecting, cx)
                }
                None => described(what(&shown.detail), palette),
            },
            Tab::Components => components(&provider_rows(&shown.detail.manifest), palette, cx),
            Tab::Scopes => scopes(install, palette, cx),
            Tab::Settings => div(),
            Tab::Changelog => {
                let installed = install.map(|install| install.version.as_str());
                let changelog = shown.changelog.show(installed, &paper, window, cx);
                self.selecting.in_area(changelog, selecting, cx)
            }
        }
    }

    fn settings(
        &mut self,
        install: Option<&PluginInstall>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(install) = install else {
            return empty(
                "Install this plugin to manage its secrets + scope.",
                palette,
            );
        };
        let of = (install.id.clone(), install.version.clone());
        let known = self.secrets.as_ref().filter(|(known, _)| *known == of);
        let secrets = match known {
            Some((_, secrets)) => secrets.clone(),
            None => {
                let (state, scroll) = (&self.state, self.scroll.clone());
                let asked = &install.manifest.requires_secrets;
                let id = install.id.clone();
                let secrets = cx.new(|cx| SecretsEditor::new(state, scroll, id, asked, window, cx));
                self.secrets = Some((of, secrets.clone()));
                secrets
            }
        };
        let updates = self.updates(install, palette, window, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(updates)
            .child(secrets)
    }

    /// Whether the plugin is updated without asking.
    fn updates(
        &self,
        install: &PluginInstall,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const SAYS: &str = "Auto-update this plugin (safe updates apply automatically)";
        let is_on = install.auto_update;
        let focus = own_focus("auto-update", window, cx).tab_stop(true);
        let ring = own_ring(is_ringed(&focus, window, cx), 2.5, 0.0);
        let (id, name) = (
            install.id.clone(),
            plugins::title(&install.manifest).to_owned(),
        );
        let row = pressable("auto-update", SAYS)
            .role(Role::CheckBox)
            .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
            .track_focus(&focus)
            .gap(px(8.0))
            .child(div().relative().child(check_box(is_on)).children(ring))
            .child(small_text(SAYS, palette.med()).text_size(px(12.5)))
            .on_click(cx.listener(move |this, _, window, cx| {
                let id = id.clone();
                let done = this
                    .store
                    .update(cx, |store, cx| store.let_update(&id, !is_on, cx));
                let title = format!("Couldn't change how {name} is updated");
                tell_failure(&this.state, title, done, window, cx);
            }));
        self.around(Part::Updates, row, window, cx)
    }
}

const NOT_FOUND: &str = "Plugin not found";

impl Render for DetailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const GAP: f32 = 18.0;
        self.selecting.texts.begin();
        let palette = palette(window, cx);
        let mut parts = vec![self.back(palette, window, cx).into_any_element()];
        let install = match &self.known {
            Known::Here(shown) => {
                let known = self.store.read(cx).known();
                known.install_of_detail(&shown.detail).cloned()
            }
            _ => None,
        };
        match &self.known {
            Known::Reading => parts.push(reading(palette).into_any_element()),
            Known::Missing(why) => {
                let why = wrong_line(why.clone(), 12.5).mt(px(16.0)).px(px(24.0));
                parts.push(why.into_any_element());
            }
            Known::Here(shown) => {
                let head = self.head(shown, install.as_ref(), palette, window, cx);
                let info = info(&shown.detail, palette, window, cx);
                parts.push(head.into_any_element());
                parts.push(self.tabs(palette, window, cx).into_any_element());
                let room = f32::from(COLUMN.room(&self.state, window, cx));
                let width = room - WIDTH - GAP;
                let body = self.body(install.as_ref(), width, palette, window, cx);
                let body = div()
                    .flex()
                    .items_start()
                    .gap(px(GAP))
                    .child(div().flex_1().min_w_0().child(body))
                    .child(info);
                parts.push(body.into_any_element());
                let notices = notices(&self.store, palette, window, cx);
                parts.extend(notices.map(IntoElement::into_any_element));
            }
        }
        let content = COLUMN.show(parts);
        let page = page("plugin", &self.scroll, content, palette, window, cx);
        coming("enter", 6.0, page)
    }
}

fn reading(palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .p(px(60.0))
        .text_size(px(12.5))
        .text_color(palette.low())
        .child(turning(Icon::LoaderCircle, 13.0, palette.low(), TURNS))
        .child(label("Loading…"))
}

/// A plugin's name, who makes it, and what it is, in at least this much `room`.
fn about(detail: &PluginDetail, room: f32, palette: Palette, cx: &App) -> Div {
    const OFFICIAL: &str = "Fleetify Official — verified source";
    let plugin = &detail.manifest;
    let is_official = detail.source_is_official;
    let green = hsla(palette.theme.color.official);
    let name = div()
        .flex()
        .min_w_0()
        .text_size(px(18.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        // 0.1 px less.
        .child(
            label(plugins::title(plugin).to_owned())
                .spacing(-0.1 / 18.0)
                .cut(),
        );
    let version = div()
        .flex_none()
        .font_family(mono(cx))
        .text_size(px(11.5))
        .text_color(palette.ghost())
        .child(label(format!("v{}", plugin.version)));
    let mark = is_official.then(|| {
        let mark = div()
            .id("official")
            .flex_none()
            .ml(px(-2.0))
            .text_color(green)
            .child(icon(Icon::ShieldCheck, 13.0).stroke(2.2));
        titled(mark, OFFICIAL)
    });
    let name = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(name)
        .child(version)
        .children(mark);
    let author = plugin.author.as_ref().map(|author| author.name.as_str());
    let author = author.unwrap_or("anonymous");
    let (from, color) = if is_official {
        ("Fleetify Official".to_owned(), green)
    } else {
        (format!("from {}", detail.source_name), palette.dim())
    };
    let from = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .mt(px(4.0))
        .text_size(px(12.0))
        .text_color(palette.dim())
        .child(label(format!("by {author}")))
        .child(div().text_color(palette.ghost()).child(label("·")))
        .child(
            div()
                .flex()
                .min_w_0()
                .text_color(color)
                .child(label(from).cut()),
        );
    let what = div()
        .mt(px(8.0))
        .text_size(px(12.5))
        .line_height(relative(1.55))
        .text_color(palette.med())
        .child(paragraph(what(detail).to_owned()).in_room_of(room));
    div().flex_1().min_w_0().child(name).child(from).child(what)
}

/// What its maker says it is.
fn what(detail: &PluginDetail) -> &str {
    detail.manifest.description.as_deref().unwrap_or_default()
}

/// What a plugin is, in place of a README.
fn described(text: &str, palette: Palette) -> Div {
    card(palette).py(px(13.0)).px(px(14.0)).child(
        small_text(text.to_owned(), palette.med())
            .text_size(px(12.5))
            .line_height(relative(1.6)),
    )
}

/// A card that says why there is nothing in it.
pub fn empty(text: &'static str, palette: Palette) -> Div {
    note(text, palette.low(), palette)
}

fn note(text: &'static str, color: gpui::Hsla, palette: Palette) -> Div {
    card(palette).py(px(16.0)).px(px(18.0)).child(
        small_text(text, color)
            .text_size(px(12.5))
            .line_height(relative(1.55)),
    )
}

/// What each agent gets of the plugin.
fn components(rows: &[ProviderRow], palette: Palette, cx: &App) -> Div {
    if rows.is_empty() {
        return empty("This plugin doesn't declare any components yet.", palette);
    }
    let shown = rows.iter().enumerate().map(|(nth, row)| {
        let mark = match &row.agent {
            Some(agent) => div()
                .flex()
                .items_center()
                .h(px(logo_height(agent, 18.0)))
                .child(logo(agent.clone(), 18.0))
                .into_any_element(),
            None => div()
                .text_color(palette.dim())
                .child(icon(Icon::Package, 16.0))
                .into_any_element(),
        };
        let agent = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .min_w(px(152.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(mark)
            .child(label(row.title));
        let last = row.counts.len().saturating_sub(1);
        let counts = row.counts.iter().enumerate().map(|(nth, (count, name))| {
            let number = Look {
                family: Some(mono(cx)),
                weight: Some(FontWeight::SEMIBOLD),
                color: Some(palette.med()),
                ..Look::default()
            };
            let text = vec![
                (count.to_string().into(), number),
                (format!(" {name}").into(), Look::default()),
            ];
            let dot = div()
                .ml(px(6.0))
                .text_color(palette.ghost())
                .child(label("·"));
            div()
                .flex()
                .items_baseline()
                .child(rich(text).wrap(Wrap::Never))
                .children((nth < last).then_some(dot))
        });
        let counts = div()
            .flex()
            .flex_1()
            .flex_wrap()
            .min_w_0()
            .items_baseline()
            .gap_x(px(6.0))
            .gap_y(px(3.0))
            .text_size(px(12.0))
            .text_color(palette.dim())
            .children(counts);
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .py(px(12.0))
            .px(px(14.0))
            .when(nth + 1 < rows.len(), |row| {
                row.border_b_1().border_color(line(palette))
            })
            .child(agent)
            .child(counts)
    });
    card(palette).children(shown)
}

/// Where the plugin is active.
fn scopes(install: Option<&PluginInstall>, palette: Palette, cx: &App) -> Div {
    const FIRST: &str =
        "Install this plugin first — scopes are layered on top of an active install.";
    const NONE: &str = "No scopes recorded. An enabled plugin is active in every project: \
                        per-project scopes aren't enforced yet.";
    const FOOT: &str =
        "Active in every project: per-project scopes are recorded but not enforced yet.";
    let Some(install) = install else {
        return empty(FIRST, palette);
    };
    let on = install.enablements.iter().filter(|scope| scope.is_enabled);
    let on: Vec<_> = on.collect();
    if on.is_empty() {
        return note(NONE, palette.med(), palette);
    }
    let count = on.len();
    let rows = on.into_iter().enumerate().map(|(nth, scope)| {
        let is_all = scope.kind == PluginScopeKind::User;
        scope_row(is_all, scope.folder.as_deref(), palette, cx).when(nth + 1 < count, |row| {
            row.border_b_1().border_color(line(palette))
        })
    });
    let foot = div()
        .py(px(10.0))
        .px(px(14.0))
        // The card's corners, inside its border.
        .rounded_b(px(9.0))
        .border_t_1()
        .border_color(line(palette))
        .bg(palette.srf())
        .child(small_text(FOOT, palette.dim()).text_size(px(11.5)));
    card(palette).children(rows).child(foot)
}

fn scope_row(is_all: bool, folder: Option<&str>, palette: Palette, cx: &App) -> Div {
    const MEANS: &str = "Materialised once at the user tier; every Fleet session inherits it.";
    let green: gpui::Hsla = gpui::rgb(GREEN).into();
    let (letter, name, color, fill, border) = if is_all {
        let (fill, border) = (green.opacity(0.14), green.opacity(0.40));
        ("G", "Global — all my projects", green, fill, border)
    } else {
        let (fill, border) = (palette.srf(), line(palette));
        ("P", "Project", palette.dim(), fill, border)
    };
    let mark = div()
        .flex()
        .flex_none()
        .size(px(20.0))
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .border_1()
        .border_color(border)
        .bg(fill)
        .text_size(px(10.0))
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .child(label(letter));
    let name = div()
        .flex()
        .text_size(px(12.5))
        .line_height(relative(1.3))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .child(label(name));
    let more = div()
        .mt(px(2.0))
        .text_size(px(11.0))
        .line_height(relative(1.4))
        .text_color(palette.dim());
    let more = if is_all {
        Some(more.child(rich(vec![(MEANS.into(), Look::default())])))
    } else {
        folder.map(|folder| {
            let folder = vec![(folder.to_owned().into(), Look::default())];
            more.font_family(mono(cx))
                .child(rich(folder).wrap(Wrap::Letters))
        })
    };
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .py(px(11.0))
        .px(px(14.0))
        .child(mark)
        .child(div().flex_1().min_w_0().child(name).children(more))
}
