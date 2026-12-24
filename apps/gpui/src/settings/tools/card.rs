//! A saved MCP server (`settings/mcp-card.tsx`).

use std::cell::Cell;
use std::rc::Rc;

use fleetify_client::protocol::{McpProbe, McpServer, McpStatus};
use fleetify_viewmodel::mcp::{standing, summary, takes_sign_in};
use fleetify_viewmodel::settings::providers::Tone;
use gpui::{
    canvas, div, prelude::*, px, Bounds, Context, DismissEvent, Div, Entity, FontWeight, Hsla,
    Pixels, SharedString, Window,
};

use super::kit::press;
use super::menu::{Pick, ServerMenu};
use super::Tools;
use crate::assets::{mono, Icon};
use crate::settings::parts::{filled, RED};
use crate::settings::providers::kit::{card, dot_drawing, prose, waving_dot, words, AMBER, GREEN};
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::faded;
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// The menu of a server's card.
#[derive(Default)]
pub struct CardMenu {
    at: Rc<Cell<Bounds<Pixels>>>,
    open: Option<Entity<ServerMenu>>,
}

impl Tools {
    fn turn_menu(&mut self, server: &McpServer, window: &mut Window, cx: &mut Context<Self>) {
        let name = server.name.clone();
        let menu = self.menus.entry(name.clone()).or_default();
        if let Some(menu) = menu.open.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let at = menu.at.clone();
        let does_sign_in = takes_sign_in(server);
        let status = server.status.status;
        let mut items = vec![Pick::Edit, Pick::Probe];
        items.extend((does_sign_in && status == McpStatus::AuthNeeded).then_some(Pick::SignIn));
        items.extend((does_sign_in && status == McpStatus::Connected).then_some(Pick::SignOut));
        items.push(Pick::Delete);
        let this = cx.weak_entity();
        let of = name.clone();
        let run = move |pick, window: &mut Window, cx: &mut gpui::App| {
            let _ = this.update(cx, |this, cx| match pick {
                Pick::Edit => this.edit(&of, window, cx),
                Pick::Probe => this.probe(&of, cx),
                Pick::SignIn => this.sign_in(&of, window, cx),
                Pick::SignOut => this.ask_to_sign_out(&of, window, cx),
                Pick::Delete => this.ask_to_delete(&of, window, cx),
            });
        };
        let menu = cx.new(|cx| ServerMenu::new(items, at, run, cx));
        let of = name.clone();
        cx.subscribe(&menu, move |this, closed, _: &DismissEvent, cx| {
            if let Some(menu) = this.menus.get_mut(&of) {
                menu.open.take_if(|open| *open == closed);
            }
            cx.notify();
        })
        .detach();
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        self.menus.entry(name).or_default().open = Some(menu);
        cx.notify();
    }

    fn menu_button(
        &mut self,
        server: &McpServer,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu = self.menus.entry(server.name.clone()).or_default();
        let (at, is_open) = (menu.at.clone(), menu.open.is_some());
        let places = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ());
        let server = server.clone();
        press("actions", [6.0, 0.0], true, window, cx)
            .aria_label(format!("Actions for {}", server.name))
            .justify_center()
            .size(px(28.0))
            .when(is_open, |button| button.bg(filled(palette)))
            .text_color(palette.dim())
            .child(icon(Icon::Ellipsis, 15.0))
            .child(places.absolute().inset_0())
            .on_click(cx.listener(move |this, _, window, cx| this.turn_menu(&server, window, cx)))
    }

    /// `server` as it is to be shown.
    pub(super) fn card(
        &mut self,
        server: &McpServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = palette(window, cx);
        let needs_sign_in = takes_sign_in(server) && server.status.status == McpStatus::AuthNeeded;
        let name = words(server.name.clone(), 13.5, palette.high());
        let title = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(name.font_weight(FontWeight::SEMIBOLD))
            .child(pill(&server.status, palette));
        let summary = div()
            .flex()
            .mt(px(4.0))
            .font_family(mono(cx))
            .text_size(px(12.0))
            .text_color(palette.low())
            .child(label(summary(&server.config)).cut());
        let warning = server.warning.clone();
        let warning = warning.map(|why| prose(why, 11.5, gpui::rgb(AMBER).into()).mt(px(4.0)));
        let signs_in = needs_sign_in.then(|| self.sign_in_button(server, palette, window, cx));
        let menu = self.menu_button(server, palette, window, cx);
        card(palette)
            .flex()
            .items_center()
            .gap(px(14.0))
            .py(px(14.0))
            .px(px(16.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .child(summary)
                    .children(warning),
            )
            .children(signs_in)
            .child(menu)
    }

    fn sign_in_button(
        &self,
        server: &McpServer,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const FADES: std::time::Duration = std::time::Duration::from_millis(120);
        const DARK: u32 = 0x0a_0a_0a;
        let of = server.name.clone();
        let (fill, text, hover) = window.with_id("sign in", |window| {
            let hover = Hover::of("hover", window, cx);
            let shown = if hover.is_on(cx) { 0.9 } else { 1.0 };
            // It fades as a whole.
            let card = hsla(palette.theme.color.surface.card);
            let seen = |color: u32| card.blend(Hsla::from(gpui::rgb(color)).opacity(shown));
            let fill = faded("fill", seen(AMBER), FADES, window, cx);
            (fill, faded("text", seen(DARK), FADES, window, cx), hover)
        });
        press("Authenticate", [7.0, 0.0], true, window, cx)
            .gap(px(5.0))
            .py(px(5.0))
            .px(px(11.0))
            .bg(fill)
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text)
            .on_hover(hover.listen())
            .child(icon(Icon::LogIn, 12.0))
            .child(label("Authenticate"))
            .on_click(cx.listener(move |this, _, window, cx| this.sign_in(&of, window, cx)))
    }
}

fn pill(probe: &McpProbe, palette: Palette) -> impl IntoElement {
    let standing = standing(probe);
    let color = match standing.tone {
        Tone::Good => gpui::rgb(GREEN).into(),
        Tone::Idle => palette.ghost(),
        Tone::Bad => gpui::rgb(RED).into(),
        Tone::Pending => gpui::rgb(AMBER).into(),
    };
    let dot = if standing.is_busy {
        waving_dot(color).into_any_element()
    } else {
        dot_drawing().text_color(color).into_any_element()
    };
    let says = words(standing.text, 12.0, palette.med());
    let pill = div()
        .id("status")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .child(dot)
        .child(says.font_weight(FontWeight::MEDIUM));
    let why = probe.error.clone().filter(|why| !why.is_empty());
    match why.filter(|_| probe.status == McpStatus::Failed) {
        Some(why) => titled(pill, SharedString::from(why)),
        None => pill,
    }
}
