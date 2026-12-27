//! How the control centre is drawn.

use std::rc::Rc;
use std::time::Duration;

use fleetify_viewmodel::fleet::control::{Act, ActLook, Deed, Group, Row, Section};
use fleetify_viewmodel::fleet::map::{CameraMode, ZOOM_STEP};
use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, Context, Div, Focusable as _, FontWeight,
    Hsla, KeyDownEvent, MouseButton, Render, Role, SharedString, Stateful, Window,
};
use gpui_base::input::{
    Enter, Escape, IndentInline, InputEditorStyle, MoveDown, MoveLeft, MoveRight, MoveUp,
    OutdentInline, Search,
};

use super::blocks::Sheet;
use super::parts::{alarm, error, key_chip, named, sign, Place};
use super::{Closed, Control};
use crate::assets::{mono, Icon};
use crate::fleet::{colored, AMBER};
use crate::settings::parts::{filled, line};
use crate::shell::{OpenNth, OpenPalette};
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::{fading, Fades};
use crate::ui::field::{show, show_area};
use crate::ui::icon::icon;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// As wide as the composer under the map.
pub const WIDTH: f32 = 638.0;
const TOP: f32 = 44.0;
const TABS: f32 = 33.0;
const BODY: f32 = 340.0;
const FOOT: f32 = 36.0;
pub const HEIGHT: f32 = TOP + TABS + BODY + FOOT;
/// What the list takes of the width, and what is free around the details.
const LIST: f32 = 0.46;
const DETAIL_PADDING: f32 = 14.0;
/// The size that names inherit, and that of small figures.
const NAME: f32 = 13.0;
const FIGURE: f32 = 10.5;
/// The text on the amber badge, in both themes.
const ON_AMBER: u32 = 0x001a_1a1a;

type Pressed = fn(&mut Control, &mut Window, &mut Context<Control>);

fn section_icon(section: Section) -> Icon {
    match section {
        Section::Overview => Icon::LayoutDashboard,
        Section::Agents => Icon::Users,
        Section::Projects => Icon::FolderGit,
        Section::Performance => Icon::Gauge,
        Section::Providers => Icon::KeyRound,
        Section::Settings => Icon::Settings2,
        Section::System => Icon::Server,
    }
}

impl Control {
    fn has_field(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.field.read(cx).focus_handle(cx).is_focused(window)
    }

    fn is_editing(&self, window: &Window, cx: &Context<Self>) -> bool {
        let editor = self.editor.as_ref();
        editor.is_some_and(|editor| editor.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Goes to its search field, with all that is in it picked.
    pub fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
    }

    /// Its keys, before the field has them.
    fn with_keys(&self, panel: Div, cx: &mut Context<Self>) -> Div {
        panel
            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                if this.has_field(window, cx) {
                    cx.stop_propagation();
                    this.enter(enter.secondary, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.has_field(window, cx) {
                    cx.stop_propagation();
                    this.go(this.section.step(1), window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                if this.has_field(window, cx) {
                    cx.stop_propagation();
                    this.go(this.section.step(-1), window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.has_field(window, cx) {
                    cx.stop_propagation();
                    this.step(-1, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.has_field(window, cx) {
                    cx.stop_propagation();
                    this.step(1, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveRight, window, cx| {
                if this.has_field(window, cx) && this.further(cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveLeft, window, cx| {
                if this.has_field(window, cx) && this.nearer(cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                if this.has_field(window, cx) {
                    this.step_back(window, cx);
                } else if this.is_editing(window, cx) {
                    // What is written stays.
                    this.focus(window, cx);
                } else {
                    cx.emit(Closed);
                }
            }))
            .capture_action(cx.listener(|this, _: &OpenPalette, window, cx| {
                cx.stop_propagation();
                this.search(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Search, window, cx| {
                cx.stop_propagation();
                this.search(window, cx);
            }))
            .capture_action(cx.listener(|this, OpenNth(nth), window, cx| {
                let section = Section::ALL.get(usize::from(*nth).wrapping_sub(1));
                if let Some(section) = section.filter(|_| this.has_field(window, cx)) {
                    cx.stop_propagation();
                    this.go(*section, window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                let saves = keystroke.key == "s" && keystroke.modifiers.secondary(cx);
                if saves && this.is_editing(window, cx) {
                    cx.stop_propagation();
                    this.save_rules(window, cx);
                }
            }))
    }

    // ── The top ──

    fn top(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("search")
            .flex()
            .flex_none()
            .items_center()
            .h(px(TOP))
            .pl(px(14.0))
            .pr(px(8.0))
            .gap(px(10.0))
            .cursor_text()
            .text_color(palette.ghost())
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .child(icon(Icon::Search, 14.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(NAME))
                    .text_color(palette.high())
                    .child(show(&self.field, palette, cx)),
            )
    }

    fn tab(
        &self,
        nth: usize,
        section: Section,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_on = self.section == section && self.query.is_empty();
        let badges = self.shown.badges;
        let ghost = palette.ghost();
        let badge = match section {
            Section::Overview => (badges.urgent > 0).then(|| (badges.urgent, colored(AMBER))),
            Section::Agents => Some((badges.agents, ghost)),
            Section::Projects => Some((badges.projects, ghost)),
            Section::System => (badges.troubles > 0).then(|| (badges.troubles, error(palette))),
            Section::Performance | Section::Providers | Section::Settings => None,
        };
        let badge = badge.map(|(count, color)| {
            div()
                .font_family(mono(cx))
                .text_size(px(FIGURE))
                .text_color(color)
                .child(label(count.to_string()))
        });
        let tab = div()
            .id(section.name())
            .role(Role::Tab)
            .flex()
            .flex_none()
            .items_center()
            .h(px(26.0))
            .px(px(7.0))
            .gap(px(5.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .text_size(px(NAME))
            .map(|tab| {
                if is_on {
                    tab.bg(filled(palette)).text_color(palette.high())
                } else {
                    tab.text_color(palette.dim())
                        .hover(|style| style.bg(palette.srf()).text_color(palette.high()))
                }
            })
            .child(icon(section_icon(section), 12.0))
            .child(label(section.name()))
            .children(badge)
            .on_click(cx.listener(move |this, _, window, cx| this.go(section, window, cx)));
        let keys = named(&format!("⌘{}", nth + 1));
        titled(tab, format!("{} ({keys})", section.name()))
    }

    fn tabs(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let sections = Section::ALL.into_iter().enumerate();
        let tabs: Vec<_> = sections
            .map(|(nth, section)| self.tab(nth, section, palette, cx))
            .collect();
        let results = (!self.query.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(26.0))
                .px(px(7.0))
                .gap(px(5.0))
                .text_size(px(NAME))
                .text_color(palette.low())
                .child(icon(Icon::Search, 11.0))
                .child(label(format!("Results for “{}”", self.query.trim())))
        });
        div()
            .id("tabs")
            .flex()
            .flex_none()
            .h(px(TABS))
            .px(px(8.0))
            .gap(px(1.0))
            .overflow_x_scroll()
            .track_scroll(&self.tabs)
            .border_b_1()
            .border_color(line(palette))
            .children(tabs)
            .children(results)
            // What scrolls ends with its last child, not with the padding.
            .child(div().flex_none().w(px(7.0)))
    }

    // ── The list ──

    fn list(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let picked = self.row().map(|row| row.about.clone());
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut nth = 0;
        for (at, group) in self.shown.groups.iter().enumerate() {
            if !group.title.is_empty() {
                rows.push(self.heading(at, group, palette, cx).into_any_element());
            }
            for row in &group.rows {
                let is_on = picked.as_ref() == Some(&row.about);
                rows.push(self.listed(nth, row, is_on, palette, cx).into_any_element());
                nth += 1;
            }
        }
        if nth == 0 {
            let says = if self.query.is_empty() {
                self.section.nothing().to_owned()
            } else {
                format!("Nothing matches “{}”", self.query.trim())
            };
            rows.push(
                div()
                    .py(px(14.0))
                    .px(px(10.0))
                    .text_size(px(12.0))
                    .text_color(palette.ghost())
                    .child(label(says))
                    .into_any_element(),
            );
        }
        let area = self.list.area("list", window, cx);
        let area = area.pt(px(4.0)).px(px(6.0)).pb(px(8.0)).children(rows);
        self.list
            .with_thumb("control list", area, palette)
            .flex_none()
            .w(px(WIDTH * LIST))
            .h_full()
            .border_r_1()
            .border_color(line(palette))
    }

    fn heading(
        &self,
        nth: usize,
        group: &Group,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // They are 32.5 px high, of which only every other shows the half.
        let height = if nth.is_multiple_of(2) { 33.0 } else { 32.0 };
        let count = group.rows.len();
        let count = (count > 0).then(|| {
            div()
                .ml_auto()
                .font_family(mono(cx))
                .child(label(count.to_string()))
        });
        div()
            .flex()
            .items_center()
            .h(px(height))
            .pt(px(9.0))
            .pb(px(4.0))
            .px(px(8.0))
            .gap(px(6.0))
            .text_size(px(NAME))
            .text_color(palette.ghost())
            .child(label(group.title.to_uppercase()).spacing(0.06))
            .children(count)
    }

    fn listed(
        &self,
        nth: usize,
        row: &Row,
        is_on: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let color = if row.is_danger {
            error(palette)
        } else if is_on {
            palette.high()
        } else {
            palette.med()
        };
        let fill = is_on.then(|| {
            if self.act.is_none() {
                filled(palette)
            } else {
                palette.srf()
            }
        });
        let sub = (!row.sub.is_empty()).then(|| {
            let color = alarm(row.tone, palette).unwrap_or(palette.ghost());
            div()
                .flex()
                .min_w_0()
                .mt(px(1.0))
                .text_size(px(11.5))
                .text_color(color)
                .child(label(row.sub.clone()).cut())
        });
        let meta = (!row.meta.is_empty()).then(|| {
            div()
                .flex_none()
                .self_start()
                .mt(px(3.0))
                .font_family(mono(cx))
                .text_size(px(FIGURE))
                .text_color(palette.ghost())
                .child(label(row.meta.clone()))
        });
        let mark = div()
            .flex()
            .flex_none()
            .justify_center()
            .w(px(14.0))
            .self_start()
            .mt(px(3.0))
            .text_color(palette.dim())
            .child(sign(&row.sign, Place::Row, palette, cx));
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(row.title.clone()).cut()),
            )
            .children(sub);
        let (points, picks) = (row.about.clone(), row.about.clone());
        div()
            .id(("row", nth))
            .role(Role::ListBoxOption)
            .aria_selected(is_on)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(40.0))
            .py(px(4.0))
            .px(px(8.0))
            .gap(px(9.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .text_color(color)
            .when_some(fill, |row, fill| row.bg(fill))
            .when(is_on, |row| row.child(self.revealing(cx)))
            .when(!is_on, |row| {
                row.on_mouse_move(cx.listener(move |this, _, window, cx| {
                    this.pick(points.clone(), window, cx);
                }))
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    this.pick(picks.clone(), window, cx);
                    this.leave_acts();
                    this.focus(window, cx);
                    cx.notify();
                    if event.click_count() == 2 {
                        this.dive(window, cx);
                    }
                }),
            )
            .child(mark)
            .child(words)
            .children(meta)
    }

    /// Brings the picked row into view, once where it is is known.
    fn revealing(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (reveals, list, view) = (self.reveals.clone(), self.list.clone(), cx.entity());
        canvas(
            move |bounds, window, cx| {
                if reveals.take() && list.reveal(bounds) {
                    window.defer(cx, move |_, cx| view.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    // ── The details ──

    fn detail(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let room = WIDTH * (1.0 - LIST) - 2.0 * DETAIL_PADDING;
        let control = cx.weak_entity();
        let goes = move |id: &str, window: &mut Window, cx: &mut gpui::App| {
            let _ = control.update(cx, |this, cx| {
                this.carry_out(Deed::Go(id.to_owned()), window, cx);
            });
        };
        let mut sheet = Sheet {
            palette,
            mono: mono(cx),
            room,
            goes: Rc::new(goes),
            rules: self.editor(palette, window, cx),
            tiles: self.tiles.clone().map(IntoElement::into_any_element),
        };
        let blocks = sheet.show(&self.shown.blocks, window, cx);
        let area = self.details.area("details", window, cx);
        let area = area
            .flex()
            .flex_col()
            .gap(px(12.0))
            .pt(px(DETAIL_PADDING))
            .px(px(DETAIL_PADDING))
            .pb(px(10.0))
            .children(blocks);
        let details = self.details.with_thumb("control details", area, palette);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(details.flex_1().min_h_0().w_full())
            .children(self.actions(palette, cx))
    }

    fn editor(
        &self,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.editor.as_ref()?;
        editor.update(cx, |editor, _| {
            editor.set_editor_style(InputEditorStyle {
                foreground: palette.high(),
                muted_foreground: palette.dim(),
                caret: palette.high(),
                selection: palette.fg(0.2),
                ..InputEditorStyle::default()
            });
        });
        let edge = if self.is_editing(window, cx) {
            hsla(palette.theme.color.border.strong)
        } else {
            line(palette)
        };
        let editor = div()
            .flex_1()
            .min_h(px(180.0))
            .overflow_hidden()
            .py(px(9.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(edge)
            .bg(palette.srf())
            .font_family(mono(cx))
            .text_size(px(12.0))
            .line_height(relative(1.55))
            .text_color(palette.high())
            .cursor_text()
            // Beside its text it takes the keyboard too.
            .on_mouse_down(MouseButton::Left, {
                let editor = editor.clone();
                move |_, window, cx| editor.update(cx, |editor, cx| editor.focus(window, cx))
            })
            .child(show_area(editor));
        let whole = div().flex().flex_col().flex_1().min_h_0();
        Some(whole.child(editor).into_any_element())
    }

    fn actions(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let acts = self.acts();
        if acts.is_empty() {
            return None;
        }
        let row = self.row().map(|row| format!("{:?}", row.about));
        let row = row.unwrap_or_default();
        let acts: Vec<_> = acts
            .iter()
            .enumerate()
            .map(|(nth, act)| {
                // Its own for each action, so that a press that ends on what
                // came in its place meanwhile doesn't count.
                let id = SharedString::from(format!("{row} {} {nth}", act.label));
                self.action(nth, id, act, palette, cx)
            })
            .collect();
        let bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(px(4.0))
            .pt(px(8.0))
            .px(px(10.0))
            .pb(px(10.0))
            .border_t_1()
            .border_color(line(palette));
        let saves = self.acts().iter().any(|act| act.does == Deed::SaveRules);
        // Beside the button, as it is out of sight under the editor.
        let trouble = (saves && self.has_unsaved).then(|| {
            div()
                .self_center()
                .pl(px(4.0))
                .text_size(px(11.5))
                .text_color(error(palette))
                .child(label("FLEET.md couldn't be saved"))
        });
        Some(bar.children(acts).children(trouble))
    }

    fn action(
        &self,
        nth: usize,
        id: SharedString,
        act: &Act,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_on = self.act_at() == Some(nth);
        let asked = self.asked.as_ref();
        let asks = act.asks && asked.is_some_and(|asked| act.does.is_same(asked));
        let strong = hsla(palette.theme.color.border.strong);
        let bad = error(palette);
        let (color, fill, edge) = match act.look {
            _ if asks => (bad, Some(bad.opacity(0.14)), Some(bad.opacity(0.4))),
            ActLook::Primary => {
                let sidebar = hsla(palette.theme.color.surface.sidebar);
                (sidebar, Some(palette.high()), None)
            }
            _ if is_on => (palette.high(), Some(filled(palette)), Some(strong)),
            ActLook::Danger => (bad, None, Some(line(palette))),
            ActLook::Plain => (palette.med(), None, Some(line(palette))),
        };
        let words = if asks {
            format!("{}? Again to confirm", act.label)
        } else {
            act.label.clone()
        };
        let key = act.key.filter(|_| !asks);
        let has_ring = is_on && act.look == ActLook::Primary && !asks;
        // The ring of the solid one is around it, so it moves nothing.
        let ring = has_ring.then(|| {
            div()
                .absolute()
                .inset(px(-2.0))
                .rounded(px(8.0))
                .border_2()
                .border_color(strong)
        });
        let is_quiet = act.look != ActLook::Primary && !asks;
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(words.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(26.0))
            .px(px(9.0))
            .gap(px(6.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .text_size(px(NAME))
            .text_color(color)
            .when_some(fill, |act, fill| act.bg(fill))
            .when(is_quiet, |act| {
                act.hover(|style| style.bg(filled(palette)).text_color(palette.high()))
            })
            .children(edge.map(|edge| {
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(edge)
            }))
            .children(ring)
            .child(label(words))
            .children(key.map(|key| key_chip(key, palette, cx)))
            .when(self.act.is_some() && !is_on, |act| {
                act.on_mouse_move(cx.listener(move |this, _, _, cx| this.go_to_act(nth, cx)))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.press(nth, window, cx)))
    }

    // ── The foot ──

    fn hints(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let row = self.row();
        let mut hints: Vec<(&str, &str)> = Vec::new();
        if self.act.is_some() {
            hints.extend([("←→", "choose"), ("↵", "do it"), ("esc", "back")]);
        } else {
            hints.extend([("⇥", "section"), ("↑↓", "move")]);
            if let Some(row) = row {
                if !row.acts.is_empty() {
                    hints.push(("→", "actions"));
                }
                if row.primary.is_some() {
                    hints.push(("↵", "open"));
                } else if !row.acts.is_empty() {
                    hints.push(("↵", "do it"));
                }
                if row.dive.is_some() {
                    hints.push(("⌘↵", "dive in"));
                }
            }
        }
        // One that doesn't fit goes to the next line, which is cut off.
        let hints = hints.into_iter().map(|(key, does)| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(20.0))
                .gap(px(4.0))
                .child(key_chip(key, palette, cx).bg(palette.srf()))
                .child(label(does))
        });
        div()
            .flex()
            .flex_wrap()
            .flex_1()
            .min_w_0()
            .h(px(20.0))
            .overflow_hidden()
            .gap_x(px(12.0))
            .text_size(px(11.0))
            .text_color(palette.ghost())
            .children(hints)
    }

    fn foot(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let foot = self.foot;
        let (sign, says, title) = if foot.mode == CameraMode::Still {
            let title = "The camera stays where you put it. Click to let it follow what needs you.";
            (Icon::EyeOff, "Still", title)
        } else if foot.is_steered {
            let title = "You are steering. Click to let the camera take over again.";
            (Icon::Crosshair, "Re-center", title)
        } else {
            let title = "The camera follows what needs you. Click to keep it still.";
            (Icon::Eye, "Following", title)
        };
        let is_following = foot.mode != CameraMode::Still && !foot.is_steered;
        let rest = if is_following {
            palette.high()
        } else {
            palette.dim()
        };
        let mode = shaped("camera", title, rest, palette, window, cx)
            .px(px(7.0))
            .gap(px(5.0))
            .child(icon(sign, 12.0))
            .child(label(says))
            .on_click(cx.listener(|this, _, window, cx| this.turn_camera(window, cx)));
        let zoom = shaped(
            "full size",
            "Full size (1)",
            palette.dim(),
            palette,
            window,
            cx,
        )
        .px(px(7.0))
        .min_w(px(40.0))
        .font_family(mono(cx))
        .child(label(format!("{}%", foot.zoom)).tabular())
        .on_click(cx.listener(|this, _, window, cx| {
            this.on_map(window, cx, |scene, now| scene.stage.map.zoom_full(now));
        }));
        let mut small = |id, title, sign, size, pressed: Pressed| {
            shaped(id, title, palette.dim(), palette, window, cx)
                .w(px(24.0))
                .child(icon(sign, size))
                .on_click(cx.listener(move |this, _, window, cx| pressed(this, window, cx)))
        };
        let out = small(
            "zoom out",
            "Zoom out (−)",
            Icon::Minus,
            11.0,
            |this, window, cx| {
                this.on_map(window, cx, |scene, now| {
                    scene.stage.map.zoom_by(1.0 / ZOOM_STEP, now);
                });
            },
        );
        let closer = small(
            "zoom in",
            "Zoom in (+)",
            Icon::Plus,
            11.0,
            |this, window, cx| {
                this.on_map(window, cx, |scene, now| {
                    scene.stage.map.zoom_by(ZOOM_STEP, now)
                });
            },
        );
        let fit = small(
            "fit",
            "Fit everything (0)",
            Icon::Maximize,
            11.0,
            |this, window, cx| this.on_map(window, cx, |scene, now| scene.stage.map.fit(now)),
        );
        let (cards, cards_title) = if foot.has_open_card {
            (Icon::ChevronsDownUp, "Close every card (C)")
        } else {
            (Icon::ChevronsUpDown, "Open what needs you (C)")
        };
        let cards = small("cards", cards_title, cards, 12.0, |this, window, cx| {
            this.scene
                .update(cx, |scene, cx| scene.toggle_all(window, cx));
        });
        let activity = small(
            "activity",
            "Activity (L)",
            Icon::Activity,
            12.0,
            |this, _, cx| {
                cx.emit(Closed);
                this.scene.update(cx, |scene, cx| scene.toggle_feed(cx));
            },
        );
        let keys = small(
            "keys",
            "Shortcuts (?)",
            Icon::Keyboard,
            12.0,
            |this, _, cx| {
                cx.emit(Closed);
                this.scene.update(cx, |scene, cx| scene.toggle_help(cx));
            },
        );
        let unread = (foot.unread > 0).then(|| {
            let count = match foot.unread {
                10.. => "9+".to_owned(),
                count => count.to_string(),
            };
            // 15 px, drawn at .85 around its middle.
            div()
                .absolute()
                .top(px(-0.9))
                .right(px(-1.9))
                .flex()
                .items_center()
                .justify_center()
                .min_w(px(12.75))
                .h(px(12.75))
                .px(px(3.4))
                .rounded(px(3.4))
                .bg(colored(AMBER))
                .text_size(px(8.5))
                .line_height(relative(1.0))
                .text_color(colored(ON_AMBER))
                .child(label(count))
        });
        let divider = div()
            .flex_none()
            .w(px(1.0))
            .h(px(14.0))
            .mx(px(4.0))
            .bg(line(palette));
        let camera = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(1.0))
            .children([mode, out, zoom, closer, fit, cards])
            .child(divider)
            .child(activity.children(unread))
            .child(keys);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(FOOT))
            .pl(px(14.0))
            .pr(px(8.0))
            .gap(px(10.0))
            .border_t_1()
            .border_color(line(palette))
            .child(self.hints(palette, cx))
            .child(camera)
    }

    fn on_map(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        does: impl FnOnce(&mut crate::fleet::scene::Scene, f64),
    ) {
        self.scene.update(cx, |scene, cx| {
            let now = scene.stage.now();
            does(scene, now);
            scene.wake(window, cx);
            cx.notify();
        });
    }

    fn turn_camera(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let foot = self.foot;
        self.scene.update(cx, |scene, cx| {
            if foot.mode == CameraMode::Still {
                scene.set_camera_mode(CameraMode::Follow, window, cx);
                scene.recenter(window, cx);
            } else if foot.is_steered {
                scene.recenter(window, cx);
            } else {
                scene.set_camera_mode(CameraMode::Still, window, cx);
            }
        });
    }
}

/// A button of the foot.
fn shaped(
    id: &'static str,
    title: &'static str,
    rest: Hsla,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Control>,
) -> Stateful<Div> {
    let fades = Fades {
        rest,
        hovered: palette.high(),
        background: filled(palette),
        duration: Duration::ZERO,
    };
    fading(id, title, &fades, window, cx)
        .h(px(24.0))
        .rounded(px(5.0))
        .text_size(px(NAME))
}

impl Render for Control {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let body = div()
            .flex()
            .flex_none()
            .h(px(BODY))
            .child(self.list(palette, window, cx))
            .child(self.detail(palette, window, cx));
        let foot = self.foot(palette, window, cx);
        let panel = div()
            .flex()
            .flex_col()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .text_color(palette.high())
            // A press on it leaves the keyboard to its search, unless another of
            // its fields takes it.
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                if !this.has_field(window, cx) {
                    this.focus(window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        self.with_keys(panel, cx)
            .child(self.top(palette, cx))
            .child(self.tabs(palette, cx))
            .child(body)
            .child(foot)
    }
}
