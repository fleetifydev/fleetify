//! The agents and providers to pick from (`ProvidersWidget`).

use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use fleetify_host::first_setup::FirstSetup;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::first_setup::{Chat, Offered, OFFERED};
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, Context, Div,
    FontWeight, Role, Toggled, Window,
};
use tokio::sync::watch;

use super::kit::{go_on, lit, panel, placed, unlit, white, Shape};
use crate::assets::Icon;
use crate::settings::parts::{line, strong_line};
use crate::theme::{curve, hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

/// How much of the window's height the list takes.
const PART: f32 = 0.46;
/// The rows come in one after the other.
const FIRST: f32 = 0.08;
const APART: f32 = 0.055;
const COMES: f32 = 0.22;
const QUICK: Duration = Duration::from_millis(120);

/// Where a row is listed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Installed,
    Installable,
    Api,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Installed => "Installed on this device",
            Self::Installable => "Installable",
            Self::Api => "API",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Installed => Icon::Check,
            Self::Installable => Icon::Download,
            Self::Api => Icon::KeyRound,
        }
    }

    /// What will have to be done about its rows.
    fn action(self) -> Option<&'static str> {
        match self {
            Self::Installed => None,
            Self::Installable => Some("Install"),
            Self::Api => Some("Add key"),
        }
    }

    fn of(one: &Offered, chat: &Chat) -> Self {
        let has = chat.found.as_ref().is_some_and(|found| found.has(one));
        match one.is_program() {
            true if has => Self::Installed,
            true => Self::Installable,
            false => Self::Api,
        }
    }
}

pub struct Picker {
    setup: Rc<FirstSetup>,
    chat: watch::Receiver<Chat>,
    picked: HashSet<&'static str>,
    scroll: SmoothScroll,
}

impl Picker {
    pub fn new(setup: Rc<FirstSetup>) -> Self {
        Self {
            chat: setup.chat(),
            setup,
            picked: HashSet::new(),
            scroll: SmoothScroll::default(),
        }
    }

    fn section(
        &self,
        section: Section,
        chat: &Chat,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rows = OFFERED.iter().enumerate();
        let rows: Vec<_> = rows
            .filter(|(_, one)| Section::of(one, chat) == section)
            .collect();
        if rows.is_empty() {
            return Vec::new();
        }
        let dim = hsla(palette.theme.color.text.page_tertiary);
        let all = (section == Section::Installed).then(|| {
            let ids: Vec<_> = rows.iter().map(|(_, one)| one.id).collect();
            ringed(
                pressable("all", "Select all installed"),
                "all",
                2.0,
                window,
                cx,
            )
            .ml_auto()
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(palette.theme.color.text.page_secondary))
            .child(label("Select all"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.picked.extend(&ids);
                cx.notify();
            }))
        });
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.0))
            .pt(px(12.0))
            .px(px(8.0))
            .pb(px(6.0))
            .line_height(relative(1.5))
            .text_color(dim)
            .child(icon(section.icon(), 11.0).stroke(2.4))
            .child(
                div()
                    .text_size(px(9.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label(section.title().to_uppercase()).spacing(0.08)),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(rows.len().to_string())),
            )
            .children(all);
        let rows = rows
            .into_iter()
            .map(|(nth, one)| self.row(nth, one, section, palette, window, cx));
        let mut shown = vec![head.into_any_element()];
        shown.extend(rows);
        shown
    }

    fn row(
        &self,
        nth: usize,
        one: &'static Offered,
        section: Section,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_picked = self.picked.contains(one.id);
        let is_card = section == Section::Installed;
        let color = &palette.theme.color;
        let dim = hsla(color.text.page_tertiary);
        let row = window.with_id(one.id, |window| {
            let hover = Hover::of("hover", window, cx);
            let secondary = hsla(color.surface.secondary);
            let fill = if is_picked {
                palette.fg(0.06)
            } else if is_card || hover.is_on(cx) {
                secondary
            } else {
                secondary.opacity(0.0)
            };
            let edge = if is_picked {
                strong_line(palette)
            } else if is_card {
                line(palette)
            } else {
                line(palette).opacity(0.0)
            };
            let (y, radius) = if is_card { (6.0, 7.0) } else { (5.0, 6.0) };
            let fill = faded("fill", fill, QUICK, window, cx);
            let edge = faded("edge", edge, QUICK, window, cx);
            ringed(pressable(one.id, one.name), one.id, radius, window, cx)
                .role(Role::CheckBox)
                .aria_toggled(if is_picked {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .on_hover(hover.listen())
                .relative()
                .flex_none()
                .w_full()
                .gap(px(9.0))
                .py(px(y))
                .px(px(9.0))
                .when(is_card, |row| row.my(px(2.0)))
                .rounded(px(radius))
                .border_1()
                .border_color(edge)
                .bg(fill)
                .child(tick(is_picked, palette, window, cx))
                .text_color(palette.high())
        });
        let names = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(1.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label(one.name)),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .text_size(px(10.5))
                    .line_height(px(12.6))
                    .text_color(dim)
                    .child(label(one.about).cut()),
            );
        let action = section.action().map(|says| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .text_size(px(10.5))
                .line_height(relative(1.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(dim)
                .child(icon(section.icon(), 11.0))
                .child(label(says))
        });
        let begins = FIRST + APART * nth as f32;
        let whole = begins + COMES;
        row.child(logo(one.logo, 16.0))
            .child(names)
            .children(action)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.picked.remove(one.id) {
                    this.picked.insert(one.id);
                }
                cx.notify();
            }))
            .with_animation(
                ("comes", nth),
                Animation::new(Duration::from_secs_f32(whole)),
                move |row, time| {
                    let time = (time * whole - begins) / COMES;
                    let come = curve(easing::EASE)(time.clamp(0.0, 1.0));
                    row.opacity(come).top(px(2.0 * (1.0 - come)))
                },
            )
            .into_any_element()
    }
}

/// The box that says whether a row is picked.
fn tick(
    is_picked: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Picker>,
) -> impl IntoElement {
    let (fill, edge) = if is_picked {
        (palette.high(), palette.high())
    } else {
        (palette.high().opacity(0.0), palette.fg(0.18))
    };
    let fill = faded("tick", fill, QUICK, window, cx);
    let edge = faded("tick edge", edge, QUICK, window, cx);
    // On whole pixels: 14 less the check's 9.5 would leave quarters.
    let check = is_picked.then(|| {
        div()
            .text_color(hsla(palette.theme.color.surface.page))
            .child(icon(Icon::Check, 9.5).stroke(3.2))
    });
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(edge)
        .bg(fill)
        .children(check)
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const GOES_ON: Shape = Shape {
            height: 26.0,
            x: 11.0,
            radius: 5.0,
            gap: 5.0,
            size: 11.5,
        };
        let palette = palette(window, cx);
        let chat = self.chat.borrow().clone();
        let sections = [Section::Installed, Section::Installable, Section::Api];
        let sections: Vec<_> = sections
            .into_iter()
            .flat_map(|section| self.section(section, &chat, palette, window, cx))
            .collect();
        let height = (window.viewport_size().height * PART).round();
        let list = self
            .scroll
            .area("offered", window, cx)
            .flex()
            .flex_col()
            .pt(px(4.0))
            .px(px(8.0))
            .children(sections)
            // A row that scrolls ends with its last child.
            .child(div().flex_none().h(px(8.0)));
        let list = self
            .scroll
            .with_thumb_like("offered", list, palette, |thumb| {
                let color = palette.fg(0.16);
                thumb.w(px(6.0)).rounded(px(99.0)).bg(color)
            });
        let count = self.picked.len();
        let says = match count {
            0 => "None selected".to_owned(),
            many => format!("{many} selected"),
        };
        let can_go_on = count > 0;
        let colors = if can_go_on {
            lit(palette)
        } else {
            unlit(palette)
        };
        let foot = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .py(px(7.0))
            .px(px(10.0))
            .border_t_1()
            .border_color(white(0.05))
            .bg(gpui::black().opacity(0.18))
            // What it is in doesn't cut it at its corners.
            .rounded_b(px(9.0))
            .child(foot_text(says, palette))
            .child(
                go_on(GOES_ON, 10.0, colors, window, cx)
                    .when(!can_go_on, |button| button.cursor_not_allowed())
                    .when(can_go_on, |button| {
                        button.on_click(cx.listener(|this, _, _, _| {
                            this.setup.pick(|id| this.picked.contains(id));
                        }))
                    }),
            );
        placed(panel().child(list.h(height)).child(foot))
    }
}

fn foot_text(says: String, palette: Palette) -> Div {
    div()
        .flex_1()
        .text_size(px(11.0))
        .line_height(relative(1.5))
        .text_color(hsla(palette.theme.color.text.page_tertiary))
        .child(label(says))
}
