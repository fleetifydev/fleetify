//! The page to discover plugins (`browse/BrowseTab.tsx`).

use std::rc::Rc;
use std::time::Duration;

use fleetify_viewmodel::plugins::{Provides, Search, Shelves};
use gpui::{
    div, prelude::*, px, relative, AnyElement, Context, Div, FontWeight, Hsla, MouseButton, Pixels,
    ScrollHandle, SharedString, Stateful, Window,
};

use super::card::{Card, Icons, Sheet};
use super::kit::{button, edge, ground, hint, loading, surface, words, Skin};
use super::store::PluginStore;
use super::PluginsPage;
use crate::assets::{mono, Icon};
use crate::settings::parts::{line, small_text, Tone, Tones, RED};
use crate::theme::Palette;
use crate::ui::dashes::dashed;
use crate::ui::field::hinted;
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::scroll::wide_thumb;
use crate::ui::text::label;

/// The plugins as the page lays them out, until the store or what the user
/// looks for changes.
#[derive(Default)]
pub struct Catalog {
    /// How many plugins have some of each kind.
    counts: [usize; Provides::ALL.len()],
    shown: Shown,
    /// How far the row of picks is scrolled.
    row: ScrollHandle,
}

enum Shown {
    Shelves(Rows),
    Found(Vec<Rc<Card>>),
}

#[derive(Default)]
struct Rows {
    built_in: Vec<Rc<Card>>,
    connectors: Vec<Rc<Card>>,
    hero: Option<Rc<Card>>,
    picks: Vec<Rc<Card>>,
    code: Vec<Rc<Card>>,
    rest: Vec<Rc<Card>>,
}

impl Default for Shown {
    fn default() -> Self {
        Self::Shelves(Rows::default())
    }
}

impl Catalog {
    /// Lays out what the `store` knows by now.
    pub fn follow(&mut self, store: &PluginStore, search: &Search, icons: &mut Icons) {
        let known = store.known();
        let all = known.catalog();
        self.counts = Provides::ALL.map(|kind| kind.count(all));
        let mut card = |entry: &_| Rc::new(Card::of(entry, known, icons));
        if search.is_on() {
            let found = search.found(all);
            self.shown = Shown::Found(found.into_iter().map(card).collect());
            return;
        }
        let shelves = Shelves::of(all);
        let mut cards = |entries: Vec<_>| entries.into_iter().map(&mut card).collect();
        self.shown = Shown::Shelves(Rows {
            built_in: cards(shelves.built_in),
            connectors: cards(shelves.connectors),
            picks: cards(shelves.picks),
            code: cards(shelves.code),
            rest: cards(shelves.rest),
            hero: shelves.hero.map(card),
        });
    }
}

/// How the cards of a part are laid out.
#[derive(Clone, Copy)]
enum Layout {
    /// Two beside each other.
    List,
    /// In a row that scrolls sideways.
    Row,
    /// Three beside each other.
    Wide,
}

/// The gap between cards.
const GAP: f32 = 10.0;

impl PluginsPage {
    /// The page, which has `room` beside its own padding.
    pub(super) fn browse(
        &self,
        room: Pixels,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const NO_SOURCES: &str =
            "Open Sources to add one — point it at any GitHub repo with a plugins.json.";
        let store = self.store.read(cx);
        let known = store.known();
        let error = store.sources_error().or_else(|| store.catalog_error());
        if known.sources().is_empty() {
            return match error {
                _ if known.has_sources() => {
                    hint(None, "No plugin sources yet.", Some(NO_SOURCES), palette)
                }
                Some(why) => div().child(self::error(why)),
                None => loading("Loading sources…", palette),
            };
        }
        let is_empty = known.catalog().is_empty();
        let is_reading = store.is_reading_catalog();
        let sheet = Sheet {
            palette,
            scroll: &self.scroll,
            row: None,
        };
        let nothing = (is_empty && is_reading).then(|| loading("Loading catalog…", palette));
        let content = match &self.catalog.shown {
            Shown::Found(cards) => self.found(cards, is_empty && is_reading, &sheet, window, cx),
            Shown::Shelves(rows) => self.shelves(rows, room, &sheet, window, cx),
        };
        div()
            .child(self.search_field(palette, window, cx))
            .child(self.kinds(palette, window, cx))
            .children(error.map(self::error))
            .children(nothing)
            .children(content)
    }

    fn search_field(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let keys = div()
            .flex()
            .flex_none()
            .py(px(1.0))
            .px(px(5.0))
            .rounded(px(3.0))
            .border_1()
            .border_color(edge(palette))
            .font_family(mono(cx))
            .text_size(px(10.0))
            .text_color(palette.ghost())
            .child(label("Ctrl+K"));
        let query = self.query.clone();
        let field = hinted(&self.query, palette.high().opacity(0.5), palette, cx);
        let _ = window;
        div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .mb(px(22.0))
            .py(px(8.0))
            .px(px(12.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_color(palette.dim())
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                query.update(cx, |query, cx| query.focus(window, cx));
            })
            .child(icon(Icon::Search, 12.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(palette.high())
                    .child(field),
            )
            .child(keys)
    }

    /// The kinds that narrow the list.
    fn kinds(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut kinds = Vec::with_capacity(Provides::ALL.len());
        for (kind, count) in Provides::ALL.into_iter().zip(self.catalog.counts) {
            let is_on = self.search.kinds.contains(&kind);
            // One that is on can be turned off, whatever became of the catalog.
            let is_enabled = count > 0 || is_on;
            let pill = kind_pill(kind, count, is_on, is_enabled, palette, window, cx);
            kinds.push(pill.when(is_enabled, |pill| {
                pill.on_click(cx.listener(move |this, _, _, cx| {
                    this.search.toggle(kind);
                    this.follow(cx);
                }))
            }));
        }
        let clear = (!self.search.kinds.is_empty()).then(|| {
            let skin = Skin::still(palette.dim(), None, None, 99.0);
            let clear = button("Clear", skin, true, window, cx)
                .ml(px(4.0))
                .py(px(3.0))
                .px(px(8.0));
            dashed(clear, 99.0, line(palette))
                .text_size(px(11.0))
                .child(label("Clear"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.search.kinds.clear();
                    this.follow(cx);
                }))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .mb(px(22.0))
            .children(kinds)
            .children(clear)
    }

    /// What the user looked for.
    fn found(
        &self,
        cards: &[Rc<Card>],
        is_loading: bool,
        on: &Sheet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let has_query = self.search.has_query();
        let name = if has_query { "Results" } else { "Filtered" };
        let head = head(name, None, Some(cards.len()), on.palette, cx);
        if !cards.is_empty() {
            return Some(self.part(head, cards, Layout::List, on, window, cx));
        }
        const NONE: &str = "No plugins match your filter.";
        let more = if has_query {
            "Try a different keyword or clear category filters."
        } else {
            "Try a different category combination or clear the filter."
        };
        let none = || hint(None, NONE, Some(more), on.palette);
        (!is_loading).then(|| div().child(head).child(none()))
    }

    /// All there is, while the user looks for nothing.
    fn shelves(
        &self,
        rows: &Rows,
        room: Pixels,
        on: &Sheet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let mut parts: Vec<AnyElement> = Vec::new();
        let own = [
            (
                "Built-in",
                "Part of Fleetify: connect your account, nothing to add.",
                &rows.built_in,
            ),
            (
                "Connectors",
                "Services your agents use with your own account: add one, then connect.",
                &rows.connectors,
            ),
        ];
        for (name, about, cards) in own {
            if !cards.is_empty() {
                let head = head(name, Some(about), None, on.palette, cx);
                let part = self.part(head, cards, Layout::List, on, window, cx);
                parts.push(part.into_any_element());
            }
        }
        if let Some(hero) = &rows.hero {
            let hero = hero.hero(room, on, window, cx);
            parts.push(div().mb(px(28.0)).child(hero).into_any_element());
        }
        let others = [
            (
                "Editor's picks",
                "Hand-picked plugins worth trying.",
                &rows.picks,
                Layout::Row,
            ),
            (
                "Build with code",
                "Streamline your development workflow.",
                &rows.code,
                Layout::Wide,
            ),
            (
                "Explore more",
                "Everything else in the catalog.",
                &rows.rest,
                Layout::List,
            ),
        ];
        for (name, about, cards, layout) in others {
            if !cards.is_empty() {
                let head = head(name, Some(about), None, on.palette, cx);
                let part = self.part(head, cards, layout, on, window, cx);
                parts.push(part.into_any_element());
            }
        }
        (!parts.is_empty()).then(|| div().children(parts))
    }

    /// Some of the cards under what they have in common.
    fn part(
        &self,
        head: Div,
        cards: &[Rc<Card>],
        layout: Layout,
        on: &Sheet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut shown: Vec<AnyElement> = Vec::with_capacity(cards.len());
        for card in cards {
            shown.push(match layout {
                Layout::List => card.list(on, window, cx).into_any_element(),
                Layout::Wide => card.wide(on, window, cx).into_any_element(),
                Layout::Row => {
                    let on = Sheet {
                        row: Some(&self.catalog.row),
                        ..*on
                    };
                    card.narrow(&on, window, cx).into_any_element()
                }
            });
        }
        let cards = match layout {
            Layout::List => div().grid().grid_cols(2).gap(px(GAP)).children(shown),
            Layout::Wide => div().grid().grid_cols(3).gap(px(GAP)).children(shown),
            Layout::Row => self.row(shown, on.palette),
        };
        div().mb(px(28.0)).child(head).child(cards)
    }

    fn row(&self, cards: Vec<AnyElement>, palette: Palette) -> Div {
        const NAME: &str = "picks";
        const WIDTH: f32 = 230.0;
        let cards = cards
            .into_iter()
            .map(|card| div().flex_none().w(px(WIDTH)).child(card));
        let row = div()
            .id(NAME)
            .flex()
            .gap(px(GAP))
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.catalog.row)
            .children(cards);
        div()
            .relative()
            .group(NAME)
            .pb(px(4.0))
            .child(row)
            .children(wide_thumb(NAME, &self.catalog.row, palette))
    }
}

fn kind_pill(
    kind: Provides,
    count: usize,
    is_on: bool,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<PluginsPage>,
) -> Stateful<Div> {
    const FADES: Duration = Duration::from_millis(100);
    let page = ground(palette);
    let clear = palette.srf().opacity(0.0);
    let tone = |text: Hsla, fill: Hsla, edge: Hsla| Tone { text, fill, edge };
    let tones = if !is_enabled {
        // `opacity: 0.45`
        let seen = |color: Hsla| page.blend(color.opacity(0.45));
        Tones::steady(tone(seen(palette.ghost()), clear, seen(edge(palette))))
    } else if is_on {
        Tones::steady(tone(page, palette.high(), palette.high()))
    } else {
        Tones {
            rest: tone(palette.high(), surface(palette), line(palette)),
            hovered: tone(palette.high(), palette.srf(), line(palette)),
        }
    };
    let many = match (is_enabled, is_on) {
        (false, _) => tones.rest.text,
        (true, true) => palette.high().blend(page.opacity(0.75)),
        (true, false) => palette.ghost(),
    };
    let skin = Skin {
        tones,
        radius: 99.0,
        has_border: true,
        fades: FADES,
    };
    let weight = if is_on {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::MEDIUM
    };
    let count = div()
        .font_family(mono(cx))
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(many)
        .child(label(count.to_string()));
    let pill = button(kind.name(), skin, is_enabled, window, cx)
        .aria_selected(is_on)
        .gap(px(6.0))
        .py(px(4.0))
        .px(px(10.0));
    words(pill, kind.name(), 11.5, weight).child(count)
}

/// What the cards under it have in common.
fn head(
    name: &'static str,
    about: Option<&'static str>,
    count: Option<usize>,
    palette: Palette,
    cx: &Context<PluginsPage>,
) -> Div {
    let count = count.map(|count| {
        div()
            .font_family(mono(cx))
            .font_weight(FontWeight::MEDIUM)
            .child(label(count.to_string()))
    });
    let name = div()
        .flex()
        .items_baseline()
        .gap(px(8.0))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.ghost())
        .child(label(name.to_uppercase()).spacing(0.10))
        .children(count);
    let about = about.map(|about| {
        let about = div()
            .text_size(px(11.5))
            .text_color(palette.low())
            .child(label(about));
        high(16.1, about, palette).mt(px(4.0))
    });
    div()
        .mb(px(12.0))
        .child(high(15.75, name, palette))
        .children(about)
}

fn error(why: SharedString) -> Div {
    let red: Hsla = gpui::rgb(RED).into();
    small_text(why, red)
        .mb(px(18.0))
        .py(px(9.0))
        .px(px(12.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(red.opacity(0.40))
        .bg(red.opacity(0.08))
        .line_height(relative(1.5))
}
