//! What the agent's commands can reach (`chat/sandbox-control.tsx`), and the
//! rules for its tools (`chat/tool-matrix-editor.tsx`), for an agent that can be
//! told either.

use std::time::Duration;

use fleetify_client::protocol::SessionChange;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::agents::reach::{self, Sandbox, ToolRule, ToolRules, NO_RULES};
use gpui::{
    deferred, div, prelude::*, px, rgb, Animation, AnimationExt as _, AnyElement, App, Context,
    Div, Font, FontWeight, Hsla, MouseButton, MouseDownEvent, SharedString, Stateful, Window,
};

use super::menus::Menu;
use super::{noted, Composer};
use crate::assets::{mono, Icon};
use crate::fleet::colored;
use crate::settings::parts::line;
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, lettered, width_of};
use crate::ui::tooltip::titled;

const TOOLS: &str = "Tools";
const SIZE: f32 = 12.0;
const QUICK: Duration = Duration::from_millis(120);
const COMES: Duration = Duration::from_millis(140);
/// The dot of a sandbox that is on.
const ON: u32 = 0x40_b4_78;
/// "Tools", once one of them isn't as usual.
const SET: u32 = 0x60_a5_fa;

/// A button of the row, as it is drawn.
struct Look {
    says: String,
    hint: String,
    weight: FontWeight,
    beside: f32,
    /// The colour of the dot before it, if it has one.
    dot: Option<Hsla>,
    /// The colour of its words, where that isn't the usual one.
    color: Option<Hsla>,
}

impl Look {
    fn of_sandbox(sandbox: &Sandbox, palette: Palette) -> Self {
        let dot = sandbox
            .is_on
            .map(|is_on| if is_on { colored(ON) } else { palette.low() });
        Self {
            says: sandbox.says.clone(),
            hint: sandbox.hint.clone(),
            weight: if dot.is_some() {
                FontWeight::MEDIUM
            } else {
                FontWeight::SEMIBOLD
            },
            beside: if dot.is_some() { 8.0 } else { 7.0 },
            dot,
            color: None,
        }
    }

    fn of_tools(rules: &ToolRules) -> Self {
        Self {
            says: TOOLS.to_owned(),
            hint: "Per-tool permissions".to_owned(),
            weight: FontWeight::SEMIBOLD,
            beside: 7.0,
            dot: None,
            color: rules.is_any_set.then(|| Hsla::from(rgb(SET)).opacity(0.95)),
        }
    }

    /// How much of the row it takes, with the gap after it.
    fn width(&self, window: &Window) -> f32 {
        let font = Font {
            weight: self.weight,
            ..window.text_style().font()
        };
        let words = width_of(&self.says, font, SIZE, window) + 0.06 * self.says.len() as f32;
        let dot = if self.dot.is_some() { 5.0 + 6.0 } else { 0.0 };
        words + dot + 2.0 * self.beside + 1.0 + 2.0
    }
}

impl Composer {
    fn sandbox(&self) -> Option<Sandbox> {
        let session = self.choices.session().filter(|_| self.hub.is_none())?;
        reach::sandbox(self.choices.agents(), session)
    }

    fn tool_rules(&self) -> Option<ToolRules> {
        let session = self.choices.session().filter(|_| self.hub.is_none())?;
        reach::tool_rules(self.choices.agents(), session)
    }

    /// How much of the row the two buttons take.
    pub(super) fn reach_width(&self, palette: Palette, window: &Window) -> f32 {
        let sandbox = self.sandbox();
        let sandbox = sandbox.map(|sandbox| Look::of_sandbox(&sandbox, palette).width(window));
        let tools = self.tool_rules();
        let tools = tools.map(|rules| Look::of_tools(&rules).width(window));
        sandbox.unwrap_or_default() + tools.unwrap_or_default()
    }

    fn set_sandbox(&self, id: &str, cx: &mut Context<Self>) {
        let change = SessionChange {
            sandbox: Some(Some(id.to_owned())),
            ..SessionChange::default()
        };
        self.change(change, cx);
    }

    fn set_rules(&self, rules: String, cx: &mut Context<Self>) {
        let change = SessionChange {
            tool_overrides: Some(rules),
            ..SessionChange::default()
        };
        self.change(change, cx);
    }

    pub(super) fn sandbox_button(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let sandbox = self.sandbox()?;
        let look = Look::of_sandbox(&sandbox, palette);
        let is_open = sandbox.is_on.is_none() && self.is_menu_open(Menu::Sandbox);
        let turned = sandbox.turned();
        let button = row_button("sandbox", look, is_open, palette, window, cx).on_click(
            cx.listener(move |this, _, _, cx| match turned {
                Some(turned) => this.set_sandbox(turned, cx),
                None => this.toggle_menu(Menu::Sandbox, cx),
            }),
        );
        Some(self.anchored(button, is_open))
    }

    pub(super) fn tools_button(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rules = self.tool_rules()?;
        let look = Look::of_tools(&rules);
        let is_open = self.is_menu_open(Menu::Tools);
        let button = row_button("tools", look, is_open, palette, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Tools, cx)));
        let menu = is_open.then(|| self.tools_menu(&rules, palette, window, cx));
        Some(self.anchored(button, is_open).children(menu))
    }

    fn anchored(&self, button: Stateful<Div>, is_open: bool) -> Div {
        div()
            .relative()
            .flex_none()
            .children(is_open.then(|| noted(&self.opener)))
            .child(button)
    }

    /// What the sandbox can be, over the composer.
    pub(super) fn sandbox_menu(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.is_menu_open(Menu::Sandbox) {
            return None;
        }
        let sandbox = self.sandbox().filter(|sandbox| sandbox.is_on.is_none())?;
        let rows: Vec<_> = sandbox
            .options
            .into_iter()
            .map(|option| {
                let id = SharedString::from(option.id.clone());
                let hover = window.with_id(id.clone(), |window| Hover::of("hover", window, cx));
                let is_lit = option.is_on || hover.is_on(cx);
                pressable(id, option.label.clone())
                    .w_full()
                    .justify_between()
                    .py(px(5.0))
                    .px(px(10.0))
                    .rounded(px(5.0))
                    .bg(palette.srf().opacity(if is_lit { 1.0 } else { 0.0 }))
                    .text_size(px(12.5))
                    .font_weight(if option.is_on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(palette.high())
                    .on_hover(hover.listen())
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .child(label(option.label))
                    .children(option.is_on.then(|| {
                        div()
                            .flex_none()
                            .text_color(palette.dim())
                            .child(icon(Icon::Check, 10.0))
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_sandbox(&option.id, cx);
                        this.close_menu(cx);
                    }))
            })
            .collect();
        let menu = self
            .float("sandbox-menu", 200.0, palette, cx)
            .child(head("Sandbox", palette))
            .children(rows);
        Some(self.comes(menu, cx))
    }

    /// The rules for the agent's tools, over their button.
    fn tools_menu(
        &self,
        rules: &ToolRules,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reset = rules.is_any_set.then(|| {
            let hover = Hover::of("reset hover", window, cx);
            let color = if hover.is_on(cx) {
                palette.high()
            } else {
                palette.dim()
            };
            let under = div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(1.0))
                .bg(color);
            pressable("reset", "Reset all")
                .flex_none()
                .px(px(2.0))
                .text_size(px(10.5))
                .text_color(color)
                .on_hover(hover.listen())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(div().relative().child(label("Reset all")).child(under))
                .on_click(cx.listener(|this, _, _, cx| this.set_rules(NO_RULES.to_owned(), cx)))
        });
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .pt(px(5.0))
            .px(px(9.0))
            .pb(px(6.0))
            .mb(px(2.0))
            .border_b_1()
            .border_color(line(palette))
            .child(small("Per-tool permissions", palette).font_weight(FontWeight::MEDIUM))
            .children(reset);
        let rows: Vec<_> = rules
            .tools
            .iter()
            .map(|rule| self.rule_row(rule, palette, window, cx))
            .collect();
        let note = rules.note.clone().map(|note| {
            div()
                .mt(px(4.0))
                .pt(px(5.0))
                .px(px(9.0))
                .pb(px(3.0))
                .border_t_1()
                .border_color(line(palette))
                .child(small(note, palette).italic())
        });
        let menu = self
            .float("tools-menu", 300.0, palette, cx)
            .bottom_full()
            .child(head)
            .children(rows)
            .children(note);
        // The button is in the row, and the menu over that.
        let menu = div().absolute().left_0().bottom_full().child(menu);
        self.comes_as(menu, cx)
    }

    fn rule_row(
        &self,
        rule: &ToolRule,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let options: Vec<_> = rule
            .options
            .iter()
            .map(|option| {
                let id = SharedString::from(format!("{} {}", rule.tool, option.label));
                let hover = window.with_id(id.clone(), |window| Hover::of("hover", window, cx));
                let is_hovered = hover.is_on(cx);
                let (color, wash) = match (option.is_on, is_hovered) {
                    (true, _) => (palette.high(), palette.srf()),
                    (false, true) => (palette.high(), palette.fg(0.08)),
                    (false, false) => (palette.dim(), Hsla::transparent_black()),
                };
                let (tool, decision) = (rule.tool.clone(), option.decision.clone());
                pressable(id, format!("{}: {}", rule.tool, option.label))
                    .flex_none()
                    .py(px(2.0))
                    .px(px(7.0))
                    .rounded(px(4.0))
                    .bg(wash)
                    .text_size(px(11.0))
                    .font_weight(if option.is_on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(color)
                    .on_hover(hover.listen())
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .child(label(option.label.clone()).spacing(0.01))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let session = this.choices.session();
                        let had = session.and_then(|session| session.tool_overrides.as_deref());
                        let rules = reach::with_rule(had, &tool, decision.as_deref());
                        this.set_rules(rules, cx);
                    }))
            })
            .collect();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .py(px(4.0))
            .px(px(9.0))
            .child(
                div()
                    .flex_none()
                    .min_w(px(80.0))
                    .font_family(mono(cx))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(rule.tool.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(2.0))
                    .p(px(2.0))
                    .rounded(px(5.0))
                    .bg(palette.fg(0.06))
                    .children(options),
            )
    }

    /// The surface of either menu.
    fn float(
        &self,
        id: &'static str,
        width: f32,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let shadow = cast(gpui::black().opacity(0.42), [0.0, -8.0], 28.0, 0.0);
        lettered(div(), palette)
            .id(id)
            .occlude()
            .mb(px(6.0))
            .w(px(width))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Its own button closes it itself.
                let is_one = this.is_menu_open(Menu::Sandbox) || this.is_menu_open(Menu::Tools);
                if is_one && !this.opener.get().contains(&event.position) {
                    this.close_menu(cx);
                }
            }))
    }

    fn comes(&self, menu: Stateful<Div>, cx: &App) -> AnyElement {
        self.comes_as(div().absolute().left_0().bottom_0().child(menu), cx)
    }

    fn comes_as(&self, menu: Div, cx: &App) -> AnyElement {
        let comes = Animation::new(COMES).with_easing(curve(easing::EASE_OUT));
        let menu = menu.with_animation("in", comes, |menu, time| {
            menu.opacity(time).mb(px(-4.0 * (1.0 - time)))
        });
        // Over what a new session offers above its row, but under a dialog.
        if self.state.read(cx).overlays.read(cx).is_busy() {
            menu.into_any_element()
        } else {
            deferred(menu).with_priority(1).into_any_element()
        }
    }
}

fn head(name: &'static str, palette: Palette) -> Div {
    div()
        .pt(px(5.0))
        .px(px(9.0))
        .pb(px(4.0))
        .child(small(name, palette).font_weight(FontWeight::MEDIUM))
}

fn small(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(10.5))
        .text_color(palette.dim())
        .child(label(text))
}

fn row_button(
    id: &'static str,
    look: Look,
    is_open: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    window.with_id(id, |window| {
        let hover = Hover::of("hover", window, cx);
        let is_lit = hover.is_on(cx);
        // Only that with a dot gets stronger under the pointer.
        let color = match look.color {
            Some(color) => color,
            None if is_lit && look.dot.is_some() => palette.high(),
            None => palette.low(),
        };
        let color = faded("color", color, QUICK, window, cx);
        let wash = palette.fg(if is_open || is_lit { 0.05 } else { 0.0 });
        let wash = faded("wash", wash, QUICK, window, cx);
        let button = pressable(id, look.says.clone());
        let button = if is_open {
            button
        } else {
            titled(button, look.hint)
        };
        button
            .flex_none()
            .gap(px(6.0))
            .mr(px(1.0))
            .py(px(3.0))
            .px(px(look.beside))
            .rounded(px(5.0))
            .bg(wash)
            .text_size(px(SIZE))
            .font_weight(look.weight)
            .text_color(color)
            .on_hover(hover.listen())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .children(
                look.dot
                    .map(|dot| div().flex_none().size(px(5.0)).rounded_full().bg(dot)),
            )
            .child(label(look.says).spacing(0.005))
    })
}
