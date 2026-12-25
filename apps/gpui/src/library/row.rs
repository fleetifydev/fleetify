//! An item of the library, and a plugin that brings some
//! (`library-page.tsx`).

use std::sync::Arc;

use fleetify_client::protocol::{LibraryItem, PluginInstall};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::library::{agent_title, origin, rule_place};
use fleetify_viewmodel::plugins::title;
use gpui::{
    div, img, prelude::*, px, relative, Context, Div, FontWeight, Hsla, Image, ObjectFit,
    SharedString, Stateful, Window,
};

use super::kit::{high, DANGER};
use super::LibraryPage;
use crate::assets::{mono, Icon};
use crate::settings::parts::{line, strong_line};
use crate::settings::tools::press;
use crate::theme::{hsla, palette, Palette};
use crate::ui::actions::{Act, Item, Look};
use crate::ui::button::faded;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// `transition: border-color 0.12s`
const FADES: std::time::Duration = std::time::Duration::from_millis(120);

/// How an item's menu looks.
pub const LOOK: Look = Look {
    width: 190.0,
    size: 12.5,
    gap: 9.0,
    y: 7.0,
    x: 9.0,
    radius: 6.0,
    mark: [13.0, 13.0],
    red: DANGER,
    shadows: [0.45, 0.3],
    from: 3.0,
    along: easing::EASE_OUT,
};

/// What can be done with an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Reveal,
    Open,
    Copy,
    Edit,
    Delete,
}

impl Pick {
    fn item(self) -> Item<Self> {
        let (name, mark) = match self {
            Self::Reveal => ("Open file location", Icon::FolderOpen),
            Self::Open => ("Open raw file", Icon::FileText),
            Self::Copy => ("Copy path", Icon::Copy),
            Self::Edit => ("Edit", Icon::Pencil),
            Self::Delete => ("Delete", Icon::Trash2),
        };
        Item::Act(Act {
            what: self,
            name,
            mark,
            is_dangerous: self == Self::Delete,
        })
    }

    /// What can be done with `item`: with its file, if it has one, and with
    /// itself, if it is the user's.
    pub fn items(item: &LibraryItem) -> Vec<Item<Self>> {
        let has_file = item.primary_path.is_some();
        let mut items = Vec::new();
        if has_file {
            items.extend([Self::Reveal, Self::Open, Self::Copy].map(Self::item));
        }
        if has_file && item.editable {
            items.push(Item::Separator);
        }
        if item.editable {
            items.extend([Self::Edit, Self::Delete].map(Self::item));
        }
        items
    }
}

/// A box of the list, whose edge is stronger under the pointer.
fn frame(
    id: impl Into<SharedString>,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<LibraryPage>,
) -> Stateful<Div> {
    let hover = Hover::of("hover", window, cx);
    let edge = if hover.is_on(cx) {
        strong_line(palette)
    } else {
        line(palette)
    };
    let edge = faded("edge", edge, FADES, window, cx);
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(14.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(edge)
        .bg(hsla(palette.theme.color.surface.card))
        .on_hover(hover.listen())
}

fn dot(palette: Palette) -> Div {
    div().flex().text_color(palette.ghost()).child(label("·"))
}

fn small(size: f32, color: Hsla) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .text_size(px(size))
        .text_color(color)
}

/// The agents that an item is written for.
fn agents(item: &LibraryItem, palette: Palette) -> Option<Div> {
    let all = item.providers.iter().enumerate();
    let all = all.map(|(nth, agent)| {
        let agent = div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .child(logo(agent.clone(), 12.0))
            .child(label(agent_title(agent)));
        [(nth > 0).then(|| dot(palette)), Some(agent)]
    });
    let all = all.flatten().flatten();
    let all: Vec<_> = all.map(|part| high(16.5, part, palette)).collect();
    (!all.is_empty()).then(|| small(11.0, palette.med()).mt(px(6.0)).children(all))
}

impl LibraryPage {
    /// Where a rule goes.
    fn rule(item: &LibraryItem, palette: Palette, cx: &Context<Self>) -> Option<Div> {
        let rule = item.rule_spec.as_ref()?;
        let (format, place) = rule_place(rule);
        let globs = rule.globs.clone().filter(|globs| !globs.is_empty());
        let globs = globs.map(|globs| {
            div()
                .flex()
                .min_w_0()
                .font_family(mono(cx))
                .text_color(palette.ghost())
                .child(label(globs).cut())
        });
        let words = |words: String| div().flex().min_w_0().child(label(words).cut());
        let parts = [words(format.to_owned()), dot(palette), words(place)];
        let parts = parts.into_iter().chain(globs);
        let parts = parts.map(|part| high(15.75, part, palette));
        Some(
            small(10.5, palette.low())
                .mt(px(5.0))
                .children(parts.collect::<Vec<_>>()),
        )
    }

    fn menu_button(
        &mut self,
        item: &LibraryItem,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !item.editable && item.primary_path.is_none() {
            return None;
        }
        let menu = self.menus.entry(item.id.clone()).or_default();
        let (place, is_open) = (menu.place(), menu.is_open());
        let id = item.id.clone();
        let button = press("actions", [6.0, 0.0], true, window, cx)
            .aria_label(format!("Actions for {}", item.name))
            .justify_center()
            .size(px(28.0))
            .when(is_open, |button| button.bg(palette.srf()))
            .text_color(palette.dim())
            .child(icon(Icon::Ellipsis, 15.0))
            .child(place)
            .on_click(cx.listener(move |this, _, window, cx| this.turn_menu(&id, window, cx)));
        Some(titled(button, "Actions"))
    }

    pub(super) fn row(
        &mut self,
        item: &LibraryItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = palette(window, cx);
        let badge = div()
            .flex()
            .flex_none()
            .py(px(1.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .bg(palette.srf())
            .text_size(px(9.5))
            .line_height(px(14.0))
            .font_weight(FontWeight::BOLD)
            .text_color(palette.med())
            .child(label(origin(item).to_uppercase()).spacing(0.04));
        let slug = div()
            .flex()
            .flex_none()
            .font_family(mono(cx))
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.ghost())
            .child(label(item.slug.clone()));
        let name = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(div().flex().min_w_0().child(label(item.name.clone()).cut()))
            .child(slug)
            .child(badge);
        let about = item.description.clone().filter(|about| !about.is_empty());
        let about = about.map(|about| {
            div()
                .flex()
                .text_size(px(11.5))
                .text_color(palette.dim())
                .child(label(about).cut())
        });
        let about = about.map(|about| high(17.25, about, palette).mt(px(2.0)));
        window.with_id(SharedString::from(&item.id), |window| {
            let menu = self.menu_button(item, palette, window, cx);
            let words = div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(high(19.5, name, palette))
                .children(about)
                .children(agents(item, palette))
                .children(Self::rule(item, palette, cx));
            frame(&item.id, palette, window, cx)
                .py(px(11.0))
                .child(words)
                .children(menu)
        })
    }

    /// A plugin that brings `count` things to the section.
    pub(super) fn plugin(
        &self,
        plugin: &PluginInstall,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = palette(window, cx);
        let about = &plugin.manifest;
        let picture = self.icons.get(&plugin.id);
        let tile = tile(picture.cloned(), palette);
        let version = div()
            .flex()
            .flex_none()
            .ml(px(8.0))
            .font_family(mono(cx))
            .text_size(px(11.0))
            .text_color(palette.ghost())
            .child(label(format!("v{}", about.version)));
        let name = div()
            .flex()
            .items_baseline()
            .text_size(px(13.0))
            .line_height(relative(1.3))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .child(label(title(about).to_owned()).cut()),
            )
            .child(version);
        let says = about.description.clone().filter(|says| !says.is_empty());
        let says = says.map(|says| {
            div()
                .flex()
                .mt(px(2.0))
                .text_size(px(11.5))
                .line_height(relative(1.4))
                .text_color(palette.dim())
                .child(label(says).cut())
        });
        let items = if count == 1 { "item" } else { "items" };
        let count = div()
            .flex()
            .flex_none()
            .py(px(3.0))
            .px(px(10.0))
            .rounded(px(99.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.med())
            .child(label(format!("{count} {items}")));
        window.with_id(SharedString::from(&plugin.id), |window| {
            let words = div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(name)
                .children(says);
            frame(&plugin.id, palette, window, cx)
                .py(px(12.0))
                .child(tile)
                .child(words)
                .child(count)
        })
    }
}

/// The white tile with a plugin's icon.
fn tile(picture: Option<Arc<Image>>, palette: Palette) -> Div {
    const DARK: u32 = 0x33_33_33;
    // Its white lies on its edge: under a border it would show at the corners.
    let white = div()
        .flex()
        .size_full()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(gpui::white())
        .text_color(gpui::rgb(DARK))
        .child(match picture {
            Some(picture) => img(picture)
                .size(px(18.0))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => icon(Icon::Package, 14.0).into_any_element(),
        });
    div()
        .flex_none()
        .size(px(32.0))
        .p(px(1.0))
        .rounded(px(7.0))
        .bg(hsla(palette.theme.color.border.sidebar))
        .child(white)
}
