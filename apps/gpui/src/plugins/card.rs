//! The cards of the plugins to discover (`browse/ListCard.tsx`,
//! `NarrowCard.tsx`, `WideCard.tsx`, `HeroCard.tsx`).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use fleetify_client::protocol::CatalogPlugin;
use fleetify_viewmodel::plugins::{self, is_built_in, Address, Plugins};
use gpui::{
    canvas, div, linear_color_stop, linear_gradient, prelude::*, px, relative, App, Context,
    Corners, Div, FontWeight, Hsla, Pixels, RenderImage, ScrollHandle, SharedString, Stateful,
    Window,
};
use image::{Frame, RgbaImage};

use super::kit::{button, edge, surface, words, Skin};
use super::PluginsPage;
use crate::settings::parts::line;
use crate::theme::{cast, Palette};
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable};
use crate::ui::high;
use crate::ui::motion::Hover;
use crate::ui::picture::{tile, PluginIcon};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};

/// The plugins' icons, each read once.
#[derive(Default)]
pub struct Icons(HashMap<u64, Option<PluginIcon>>);

impl Icons {
    pub fn of(&mut self, address: Option<&str>) -> Option<PluginIcon> {
        let address = address?;
        let mut hasher = DefaultHasher::new();
        address.hash(&mut hasher);
        let known = self.0.entry(hasher.finish());
        known.or_insert_with(|| PluginIcon::read(address)).clone()
    }

    /// Lets go of what GPUI made of them.
    pub fn forget(&mut self, cx: &mut App) {
        for (_, icon) in self.0.drain() {
            if let Some(icon) = icon {
                icon.forget(cx);
            }
        }
    }
}

/// What the button on a card does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lead {
    /// Fleetify brings it: there is nothing to add, only to connect.
    Connect,
    Installed,
    Get,
}

/// Where cards are drawn.
pub struct Sheet<'a> {
    pub palette: Palette,
    /// What the page scrolls in, and what a row of cards does, sideways.
    pub scroll: &'a SmoothScroll,
    pub row: Option<&'a ScrollHandle>,
}

/// What a card says of a plugin.
pub struct Card {
    pub address: Address,
    /// What no other card has.
    id: SharedString,
    title: SharedString,
    about: SharedString,
    version: SharedString,
    tag: Option<SharedString>,
    source: SharedString,
    picture: Option<PluginIcon>,
    lead: Lead,
    is_installed: bool,
}

impl Card {
    pub fn of(entry: &CatalogPlugin, known: &Plugins, icons: &mut Icons) -> Self {
        let plugin = &entry.manifest;
        let is_installed = known.install_of(entry).is_some();
        let lead = if is_built_in(&plugin.name, entry.source_is_official) {
            Lead::Connect
        } else if is_installed {
            Lead::Installed
        } else {
            Lead::Get
        };
        let source = known.source(&entry.source_id);
        let source = source.map_or(&entry.source_name, |source| &source.name);
        Self {
            address: Address::of_entry(entry),
            id: format!("{}:{}:{}", entry.source_id, entry.path, plugin.name).into(),
            title: plugins::title(plugin).to_owned().into(),
            about: plugin.description.clone().unwrap_or_default().into(),
            version: format!("v{}", plugin.version).into(),
            tag: plugin.tags.first().map(|tag| tag.clone().into()),
            source: source.clone().into(),
            picture: icons.of(plugin.icon.as_deref()),
            lead,
            is_installed,
        }
    }

    fn press(&self) -> impl Fn(&mut PluginsPage, &mut Window, &mut Context<PluginsPage>) + 'static {
        let (address, lead) = (self.address.clone(), self.lead);
        move |page, window, cx| match lead {
            Lead::Get => page.offer(&address, window, cx),
            Lead::Connect | Lead::Installed => page.open(address.clone(), cx),
        }
    }

    /// The button. `pad` is what it has beside its words, if the plugin isn't
    /// installed yet.
    fn lead(
        &self,
        pad: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<PluginsPage>,
    ) -> Stateful<Div> {
        let says = match self.lead {
            Lead::Connect => "Connect",
            Lead::Installed => "Installed",
            Lead::Get => "Get",
        };
        let pad = if self.is_installed { 9.0 } else { pad };
        let press = self.press();
        let button = button(says, Skin::solid(5.0, palette), true, window, cx)
            .aria_label(format!("{says}: {}", self.title))
            .py(px(3.0))
            .px(px(pad));
        words(button, says, 11.0, FontWeight::SEMIBOLD).on_click(cx.listener(
            move |page, _, window, cx| {
                cx.stop_propagation();
                press(page, window, cx);
            },
        ))
    }

    /// The version and the first tag, under a card.
    fn foot(&self, gap: f32, palette: Palette) -> Div {
        let tag = self.tag.clone().map(|tag| {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .gap(px(gap))
                .child(div().opacity(0.5).child(label("·")))
                .child(label(tag).cut())
        });
        div()
            .flex()
            .items_center()
            .gap(px(gap))
            .mt(px(10.0))
            .text_size(px(10.5))
            .text_color(palette.ghost())
            .child(label(self.version.clone()).tabular())
            .children(tag)
    }

    fn about(&self, leading: f32, palette: Palette) -> Div {
        const LINES: usize = 2;
        div()
            .flex_1()
            .text_size(px(11.5))
            .line_height(relative(leading))
            .text_color(palette.dim())
            .child(paragraph(self.about.clone()).most(LINES))
    }

    /// A card whose words are beside its icon.
    pub fn list(
        &self,
        on: &Sheet,
        window: &mut Window,
        cx: &mut Context<PluginsPage>,
    ) -> impl IntoElement {
        let palette = on.palette;
        window.with_id(self.id.clone(), |window| {
            let name = div()
                .flex()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(label(self.title.clone()).cut());
            let about = div()
                .flex()
                .text_size(px(11.5))
                .text_color(palette.dim())
                .child(label(self.about.clone()).cut());
            let words = div()
                .flex_1()
                .min_w_0()
                .child(high(16.25, name, palette).mb(px(2.0)))
                .child(high(16.1, about, palette));
            let lead = self.lead(12.0, palette, window, cx);
            self.frame(9.0, true, on, window, cx)
                .items_center()
                .gap(px(10.0))
                .py(px(10.0))
                .px(px(12.0))
                .child(tile(
                    self.picture.as_ref(),
                    [28.0, 6.0, 17.0, 13.0],
                    palette,
                ))
                .child(words)
                .child(lead)
        })
    }

    /// A card among many beside each other.
    pub fn narrow(
        &self,
        on: &Sheet,
        window: &mut Window,
        cx: &mut Context<PluginsPage>,
    ) -> impl IntoElement {
        let palette = on.palette;
        window.with_id(self.id.clone(), |window| {
            let name = div()
                .flex()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(label(self.title.clone()).cut());
            let source = div()
                .flex()
                .text_size(px(10.5))
                .text_color(palette.ghost())
                .child(label(format!("by {}", self.source)).cut());
            let words = div()
                .flex_1()
                .min_w_0()
                .child(high(15.0, name, palette))
                .child(high(13.65, source, palette).mt(px(1.0)));
            let lead = self.lead(11.0, palette, window, cx);
            let head = div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mb(px(8.0))
                .child(tile(
                    self.picture.as_ref(),
                    [28.0, 6.0, 17.0, 13.0],
                    palette,
                ))
                .child(words)
                .child(lead);
            self.frame(10.0, true, on, window, cx)
                .flex_col()
                .items_stretch()
                .size_full()
                .min_h(px(132.0))
                .p(px(12.0))
                .child(head)
                .child(self.about(1.45, palette))
                .child(self.foot(10.0, palette))
        })
    }

    /// A card with more room, three in a row.
    pub fn wide(
        &self,
        on: &Sheet,
        window: &mut Window,
        cx: &mut Context<PluginsPage>,
    ) -> impl IntoElement {
        let palette = on.palette;
        window.with_id(self.id.clone(), |window| {
            let lead = self.lead(12.0, palette, window, cx);
            let head = div()
                .flex()
                .items_start()
                .justify_between()
                .mb(px(12.0))
                .child(tile(
                    self.picture.as_ref(),
                    [36.0, 8.0, 22.0, 17.0],
                    palette,
                ))
                .child(lead);
            let name = div()
                .flex()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(label(self.title.clone()).cut());
            self.frame(10.0, true, on, window, cx)
                .flex_col()
                .items_stretch()
                .size_full()
                .min_h(px(140.0))
                .p(px(14.0))
                .child(head)
                .child(high(16.9, name, palette).mb(px(4.0)))
                .child(self.about(1.45, palette))
                .child(self.foot(8.0, palette))
        })
    }

    /// The one card over the others. The page has `room` for it.
    pub fn hero(
        &self,
        room: Pixels,
        on: &Sheet,
        window: &mut Window,
        cx: &mut Context<PluginsPage>,
    ) -> impl IntoElement {
        let palette = on.palette;
        /// `#a78bfa`
        const TAG: u32 = 0xa7_8b_fa;
        const WIDEST: f32 = 540.0;
        // The card's padding and edges, the gap and the icon.
        const BESIDE: f32 = 2.0 * 31.0 + 24.0 + 104.0;
        window.with_id(self.id.clone(), |window| {
            let tag = self.tag.as_ref().map(|tag| {
                let tag = label(tag.to_uppercase()).spacing(0.12);
                [
                    div().opacity(0.4).child(label("·")),
                    div().text_color(gpui::rgb(TAG)).child(tag),
                ]
            });
            let over = div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mb(px(10.0))
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.ghost())
                .child(label("SPOTLIGHT").spacing(0.12))
                .children(tag.into_iter().flatten());
            let name = div()
                .mb(px(10.0))
                .text_size(px(26.0))
                .line_height(relative(1.15))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(paragraph(self.title.clone()).spacing(-0.015));
            let width = (room - px(BESIDE)).min(px(WIDEST));
            let about = div()
                .mb(px(18.0))
                .text_size(px(13.0))
                .line_height(relative(1.55))
                .text_color(palette.dim())
                .child(paragraph(self.about.clone()).within(width).most(3));
            let words = div()
                .flex_1()
                .min_w_0()
                .child(over)
                .child(name)
                .child(about)
                .child(self.hero_buttons(palette, window, cx));
            let shadow = cast(gpui::black().opacity(0.25), [0.0, 10.0], 30.0, 0.0);
            let picture = tile(self.picture.as_ref(), [104.0, 22.0, 60.0, 44.0], palette)
                .shadow(vec![shadow]);
            let across = linear_gradient(
                135.0,
                linear_color_stop(surface(palette), 0.0),
                linear_color_stop(surface(palette).blend(palette.srf()), 1.0),
            );
            self.frame(14.0, false, on, window, cx)
                .items_center()
                .gap(px(24.0))
                .py(px(28.0))
                .px(px(30.0))
                .bg(across)
                .child(div().absolute().inset_0().overflow_hidden().child(glow()))
                .child(words)
                .child(picture)
        })
    }

    fn hero_buttons(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<PluginsPage>,
    ) -> Div {
        let says = match self.lead {
            Lead::Connect => "Connect",
            Lead::Installed => "Installed",
            Lead::Get => "Install",
        };
        let ground = surface(palette);
        let skin = Skin::glassy(palette.high(), super::kit::ground(palette), true, ground);
        let press = self.press();
        let lead = button(says, skin, true, window, cx)
            .py(px(8.0))
            .px(px(16.0));
        let lead = words(lead, says, 12.0, FontWeight::SEMIBOLD).on_click(cx.listener(
            move |page, _, window, cx| {
                cx.stop_propagation();
                press(page, window, cx);
            },
        ));
        let address = self.address.clone();
        let skin = Skin::quiet(palette.med(), true, 7.0, palette);
        let more = button("View details", skin, true, window, cx)
            .py(px(7.0))
            .px(px(14.0));
        let more = words(more, "View details →", 12.0, FontWeight::MEDIUM).on_click(cx.listener(
            move |page, _, _, cx| {
                cx.stop_propagation();
                page.open(address.clone(), cx);
            },
        ));
        div().flex().gap(px(8.0)).child(lead).child(more)
    }

    /// The card itself, which opens the plugin's page. `is_filling` says whether
    /// it also fills in under the pointer, and not only at its edge.
    fn frame(
        &self,
        radius: f32,
        is_filling: bool,
        on: &Sheet,
        window: &mut Window,
        cx: &mut Context<PluginsPage>,
    ) -> Stateful<Div> {
        const FILLS: Duration = Duration::from_millis(100);
        const ALONE: Duration = Duration::from_millis(120);
        let palette = on.palette;
        let hover = Hover::of("hover", window, cx);
        let is_over = hover.is_on(cx);
        let takes = if is_filling { FILLS } else { ALONE };
        let shown: Hsla = if is_over {
            line(palette)
        } else {
            edge(palette)
        };
        let shown = faded("edge", shown, takes, window, cx);
        let fill = if is_over {
            palette.srf()
        } else {
            surface(palette)
        };
        let fill = faded("fill", fill, takes, window, cx);
        let focus = own_focus("focus", window, cx).tab_stop(true);
        let ring = own_ring(is_ringed(&focus, window, cx), radius, 1.0);
        let sight = on.scroll.follow(&focus, on.row, window, cx);
        let address = self.address.clone();
        pressable(self.id.clone(), self.title.clone())
            .track_focus(&focus)
            .relative()
            .min_w_0()
            .rounded(px(radius))
            .border_1()
            .border_color(shown)
            .when(is_filling, |card| card.bg(fill))
            .on_hover(hover.listen())
            .on_click(cx.listener(move |page, _, _, cx| {
                page.open(address.clone(), cx);
            }))
            .children(sight)
            .children(ring)
    }
}

/// How large the light in the corner of a card is.
const GLOW: u16 = 280;

/// `radial-gradient(circle, rgba(124,93,255,0.18) 0%, transparent 70%)`
static LIGHT: LazyLock<Arc<RenderImage>> = LazyLock::new(|| {
    const STRONGEST: f32 = 0.18;
    // To the corners of its square, and gone at 70% of that.
    const REACH: f32 = GLOW as f32 / 2.0 * std::f32::consts::SQRT_2 * 0.7;
    let middle = f32::from(GLOW) / 2.0;
    let image = RgbaImage::from_fn(GLOW.into(), GLOW.into(), |x, y| {
        let (across, down) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
        let faint = (1.0 - across.hypot(down) / REACH).max(0.0);
        // GPUI takes its images as BGRA.
        image::Rgba([255, 93, 124, (STRONGEST * faint * 255.0).round() as u8])
    });
    Arc::new(RenderImage::new(vec![Frame::new(image)]))
});

/// The light, over the corner of the card.
fn glow() -> impl IntoElement {
    const OUT: f32 = -40.0;
    let paint = |bounds, (), window: &mut Window, _: &mut App| {
        let light = LIGHT.clone();
        if let Err(error) = window.paint_image(bounds, bounds, Corners::default(), light, 0, false)
        {
            tracing::debug!(%error, "couldn't draw the light");
        }
    };
    canvas(|_, _, _| (), paint)
        .absolute()
        .top(px(OUT))
        .right(px(OUT))
        .size(px(GLOW.into()))
}
