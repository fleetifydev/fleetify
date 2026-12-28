//! What `/help` shows: the shortcuts and the slash commands
//! (`help-dialog.tsx`).

use fleetify_viewmodel::help::{Help, HelpCommand, HelpCommands, HelpShortcuts, TABS};
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Role, SharedString, Stateful, Window,
};

use crate::assets::{mono, Icon};
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};

const WIDTH: f32 = 600.0;
/// The most it takes of the window's height.
const SHARE: f32 = 0.72;

pub struct HelpDialog {
    help: Help,
    tab: usize,
    scroll: SmoothScroll,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for HelpDialog {}

impl Focusable for HelpDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens it over the window.
pub(super) fn open(state: &Entity<AppState>, help: Help, window: &mut Window, cx: &mut App) {
    let dialog = cx.new(|cx| HelpDialog {
        help,
        tab: 0,
        scroll: SmoothScroll::default(),
        focus: cx.focus_handle(),
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |over, cx| over.open_dialog(&dialog, window, cx));
}

/// The card of a dialog that opens under the window's top, at most `width` wide
/// and `share` of the window high.
pub(super) fn card(
    name: &'static str,
    width: f32,
    share: f32,
    palette: Palette,
    window: &Window,
) -> Stateful<Div> {
    let view = window.viewport_size();
    let shadow = cast(gpui::black().opacity(0.4), [0.0, 20.0], 60.0, 0.0);
    div()
        .id(name)
        .role(Role::Dialog)
        .aria_label(name)
        .occlude()
        .flex()
        .flex_col()
        .w(px((f32::from(view.width) - 48.0).min(width)))
        .max_h(view.height * share)
        .rounded(px(12.0))
        .border_1()
        .border_color(hsla(palette.theme.color.border.subtle))
        .bg(hsla(palette.theme.color.surface.card))
        .shadow(vec![shadow])
        // A press on it isn't one on what is around it.
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// What is behind such a card: a press on it closes the dialog.
pub(super) fn behind<T: EventEmitter<DismissEvent>>(
    card: impl IntoElement,
    window: &Window,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    div()
        .id("scrim")
        .occlude()
        .absolute()
        .inset_0()
        .flex()
        .items_start()
        .justify_center()
        .pt(window.viewport_size().height * 0.12)
        .px(px(24.0))
        .bg(gpui::black().opacity(0.45))
        .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
        .child(card)
}

/// The X at the end of such a card's first row.
pub(super) fn close<T: EventEmitter<DismissEvent>>(
    palette: Palette,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    pressable("close", "Close")
        .flex_none()
        .text_color(palette.dim())
        .child(icon(Icon::X, 15.0).stroke(2.0))
        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
}

impl HelpDialog {
    fn tabs(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let tab = |(nth, name): (usize, &'static str)| {
            let is_on = nth == self.tab;
            pressable(name, name)
                .role(Role::Tab)
                .aria_selected(is_on)
                .flex_none()
                .py(px(5.0))
                .px(px(11.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.low())
                .when(is_on, |tab| {
                    tab.bg(palette.srf())
                        .border_color(hsla(palette.theme.color.border.strong))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.high())
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = nth;
                    this.scroll.reset();
                    cx.notify();
                }))
                .child(label(name))
        };
        let tabs: Vec<_> = TABS.into_iter().enumerate().map(tab).collect();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .py(px(8.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .children(tabs)
            .child(div().flex_1())
            .child(close(palette, cx))
    }
}

/// What is over the rows of a group, with the logo of its agent.
fn title(text: String, tool: Option<String>, palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .pt(px(2.0))
        .px(px(2.0))
        .pb(px(4.0))
        .opacity(0.6)
        .text_size(px(9.5))
        .font_weight(FontWeight::BOLD)
        .text_color(palette.ghost())
        .children(tool.map(|tool| logo(tool, 13.0)))
        .child(label(text).spacing(0.06))
}

fn shortcuts(group: HelpShortcuts, width: f32, mono: &SharedString, palette: Palette) -> Div {
    let rows = group.rows.into_iter().map(|row| {
        let keys = div()
            .flex_none()
            .py(px(1.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.strong))
            .bg(palette.srf())
            .font_family(mono.clone())
            .text_size(px(10.0))
            .line_height(px(16.0))
            .text_color(palette.dim())
            .child(label(row.keys));
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .py(px(4.0))
            .px(px(2.0))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(12.5))
                    .text_color(palette.low())
                    .child(paragraph(row.does).within(px(width - 120.0))),
            )
            .child(keys)
    });
    div()
        .mb(px(10.0))
        .child(title(group.title, None, palette))
        .children(rows)
}

fn command(command: HelpCommand, mono: &SharedString, palette: Palette) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap(px(8.0))
        .py(px(4.0))
        .px(px(2.0))
        .child(
            div()
                .flex_none()
                .font_family(mono.clone())
                .text_size(px(12.0))
                .text_color(palette.med())
                .child(label(command.name)),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(label(command.about).cut()),
        )
}

fn commands(group: HelpCommands, mono: &SharedString, palette: Palette) -> Div {
    let rows = group.rows.into_iter();
    div()
        .mb(px(10.0))
        .child(title(group.title, group.tool, palette))
        .children(rows.map(|row| command(row, mono, palette)))
}

impl Render for HelpDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let mono = mono(cx);
        let Help {
            shortcuts: keys,
            fleet,
            session,
        } = self.help.clone();
        let rows: Vec<Div> = match self.tab {
            0 => keys
                .into_iter()
                .map(|group| shortcuts(group, WIDTH, &mono, palette))
                .collect(),
            1 => fleet
                .into_iter()
                .map(|row| command(row, &mono, palette))
                .collect(),
            _ => session
                .into_iter()
                .map(|group| commands(group, &mono, palette))
                .collect(),
        };
        let area = self
            .scroll
            .area("help list", window, cx)
            .min_h_0()
            .child(div().py(px(12.0)).px(px(14.0)).children(rows));
        let area = self
            .scroll
            .with_thumb("help list", area, palette)
            .flex()
            .flex_col()
            .min_h_0();
        let card = card("Help", WIDTH, SHARE, palette, window)
            .child(self.tabs(palette, cx))
            .child(area);
        behind(card, window, cx).track_focus(&self.focus)
    }
}
