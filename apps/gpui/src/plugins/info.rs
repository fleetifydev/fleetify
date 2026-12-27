//! The card with what else there is to know of a plugin, beside the rest of
//! its page (`InfoCard` in `detail/PluginDetailPage.tsx`).

use fleetify_client::protocol::PluginDetail;
use fleetify_viewmodel::library::agent_title;
use fleetify_viewmodel::plugins::{short_address, web_address};
use gpui::{div, prelude::*, px, relative, AnyElement, App, Div, SharedString, Window};

use super::kit::{card, over_part, web_link};
use crate::assets::{mono, Icon};
use crate::settings::parts::{filled, line};
use crate::theme::Palette;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::rich::{rich, Frame, Look, Wrap};
use crate::ui::text::label;

/// How wide it is.
pub const WIDTH: f32 = 240.0;

pub fn info(detail: &PluginDetail, palette: Palette, window: &mut Window, cx: &mut App) -> Div {
    let plugin = &detail.manifest;
    let mut rows = Vec::new();
    let repository = short_address(&detail.repo_url, true);
    let at = web_address(&detail.repo_url);
    // Nothing tells of one that is only installed.
    if !repository.is_empty() {
        let shown = place("Repository", repository, at, palette, window, cx);
        rows.push(row("Repository", shown, palette));
    }
    let homepage = plugin.homepage.as_deref().and_then(web_address);
    if let Some(at) = homepage {
        let text = short_address(&at, false).to_owned();
        let shown = place("Homepage", &text, Some(at), palette, window, cx);
        rows.push(row("Homepage", shown, palette));
    }
    let license = plugin.license.as_deref().filter(|text| !text.is_empty());
    rows.extend(license.map(|license| row("License", words(license), palette)));
    rows.push(row(
        "Providers",
        agents(&plugin.providers, palette),
        palette,
    ));
    if !plugin.tags.is_empty() {
        rows.push(row("Tags", tags(&plugin.tags, palette), palette));
    }
    if !plugin.requires_secrets.is_empty() {
        rows.push(row("Secrets", secrets(detail, palette, cx), palette));
    }
    let least = plugin.min_fleetify_version.as_deref();
    let least = least.filter(|version| !version.is_empty());
    rows.extend(least.map(|least| {
        let least = words(&format!("{least}+"));
        row("Requires Fleetify", least, palette)
    }));
    card(palette)
        .flex_none()
        .w(px(WIDTH))
        .pt(px(14.0))
        .px(px(14.0))
        .pb(px(10.0))
        .children(rows)
}

fn row(name: &str, shown: AnyElement, palette: Palette) -> Div {
    div()
        .mb(px(12.0))
        .child(over_part(name, 10.5, palette.dim()).mb(px(5.0)))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(relative(1.5))
                .text_color(palette.med())
                .child(shown),
        )
}

/// Text that breaks anywhere rather than leave the card.
fn words(text: &str) -> AnyElement {
    let text = SharedString::from(text.to_owned());
    rich(vec![(text, Look::default())])
        .wrap(Wrap::Letters)
        .into_any_element()
}

/// An address, with a link where it leads somewhere.
fn place(
    name: &'static str,
    text: &str,
    at: Option<String>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(at) = at else {
        return words(text);
    };
    let link = web_link(name, at, window, cx)
        .aria_label(text.to_owned())
        .max_w_full()
        .gap(px(4.0))
        .text_color(palette.med())
        .child(div().min_w_0().child(words(text)))
        .child(icon(Icon::ExternalLink, 10.0));
    div().flex().child(link).into_any_element()
}

fn agents(all: &[String], palette: Palette) -> AnyElement {
    let ghost = |text| div().text_color(palette.ghost()).child(label(text));
    if all.is_empty() {
        return ghost("—").into_any_element();
    }
    let mut shown = div().flex().flex_wrap().items_center().gap(px(6.0));
    for (nth, id) in all.iter().enumerate() {
        if nth > 0 {
            shown = shown.child(ghost("·"));
        }
        shown = shown.child(
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(logo(id.clone(), 12.0))
                .child(label(agent_title(id).to_owned())),
        );
    }
    shown.into_any_element()
}

fn tags(all: &[String], palette: Palette) -> AnyElement {
    let tags = all.iter().map(|tag| {
        div()
            .flex()
            .min_w_0()
            .max_w_full()
            .py(px(2.0))
            .px(px(7.0))
            .rounded_full()
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(11.0))
            .text_color(palette.low())
            .child(label(tag.clone()).cut())
    });
    let tags = div().flex().flex_wrap().gap(px(4.0)).children(tags);
    tags.into_any_element()
}

fn secrets(detail: &PluginDetail, palette: Palette, cx: &App) -> AnyElement {
    let key = Look {
        family: Some(mono(cx)),
        scale: Some(0.92),
        color: Some(palette.high()),
        framed: Some(Frame {
            background: filled(palette),
            border: None,
            radius: 3.0,
            beside: 5.0,
            above: 1.0,
        }),
        ..Look::default()
    };
    let all = detail.manifest.requires_secrets.iter().map(|secret| {
        let name = rich(vec![(secret.key.clone().into(), key.clone())]).wrap(Wrap::Letters);
        let about = (!secret.label.is_empty()).then(|| {
            div()
                .mt(px(2.0))
                .text_size(px(11.0))
                .text_color(palette.dim())
                .child(words(&secret.label))
        });
        div()
            .mb(px(4.0))
            .text_size(px(11.5))
            .child(name)
            .children(about)
    });
    div().children(all).into_any_element()
}
