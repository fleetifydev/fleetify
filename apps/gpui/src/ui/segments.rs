//! A row of words of which one is picked: a faint fill behind it glides over
//! to the next (`Seg` in `chat/run-panel.tsx`).

use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use gpui::{
    div, prelude::*, px, App, Div, FontWeight, MouseButton, SharedString, Stateful, TextRun, Window,
};
use gpui_base::motion::transition;

use crate::assets::Icon;
use crate::theme::Palette;
use crate::ui::button::{faded, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const GLIDES: Duration = Duration::from_millis(320);
const FADES: Duration = Duration::from_millis(250);
const SIZE: f32 = sizes::S12;
/// What is beside a word, and what a lock before it takes.
const BESIDE: f32 = 6.0;
const LOCK: f32 = 15.0;

/// One of the words.
pub struct Segment {
    pub id: SharedString,
    pub name: SharedString,
    pub title: Option<SharedString>,
    pub is_picked: bool,
    pub is_locked: bool,
    /// Whether it is red once it is picked.
    pub is_red: bool,
}

impl Segment {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        is_picked: bool,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            title: None,
            is_picked,
            is_locked: false,
            is_red: false,
        }
    }
}

/// The words over `width`, with equal shares of it. `pick` gets the ID of the
/// one that is pressed, and whether it is locked.
pub fn segments(
    id: &'static str,
    options: Vec<Segment>,
    width: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(&SharedString, bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let needs: Vec<_> = options
        .iter()
        .map(|option| needed(option, window))
        .collect();
    let widths = shares(&needs, width);
    let picked = options.iter().position(|option| option.is_picked);
    let pick = Rc::new(pick);
    window.with_id(id, |window| {
        let thumb = picked.map(|picked| {
            let left: f32 = widths[..picked].iter().sum();
            let glides = || over(GLIDES, easing::GLIDE);
            let left = transition("left", left, glides(), window, cx);
            let width = transition("width", widths[picked], glides(), window, cx);
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(left))
                .w(px(width))
                .rounded(px(6.0))
                .bg(palette.pick(palette.fg(0.07), gpui::black().opacity(0.06)))
        });
        let words: Vec<_> = options
            .into_iter()
            .zip(widths)
            .enumerate()
            .map(|(nth, (option, width))| {
                let is_on = picked == Some(nth);
                let pick = pick.clone();
                let color = |hovered: bool| match (is_on, option.is_locked) {
                    (true, _) if option.is_red => gpui::rgb(0xf0_78_78).into(),
                    (true, _) => palette.high(),
                    (false, true) => palette.dim(),
                    (false, false) if hovered => palette.med(),
                    (false, false) => palette.dim(),
                };
                window.with_id(("segment", nth), |window| {
                    let hover = Hover::of("hover", window, cx);
                    let color = color(hover.is_on(cx));
                    let color = faded("color", color, FADES, window, cx);
                    let word = pressable(("segment", nth), option.name.clone())
                        .relative()
                        .justify_center()
                        .flex_none()
                        .gap(px(5.0))
                        .w(px(width))
                        .h(px(24.0))
                        .rounded(px(6.0))
                        .text_size(px(SIZE))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(color)
                        .when(option.is_locked, |word| word.opacity(0.7))
                        .on_hover(hover.listen())
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .children(option.is_locked.then(|| icon(Icon::Lock, 10.0).stroke(2.2)))
                        .child(label(option.name));
                    let word = match option.title {
                        Some(title) => titled(word, title),
                        None => word,
                    };
                    let (id, is_locked) = (option.id, option.is_locked);
                    word.on_click(move |_, window, cx| pick(&id, is_locked, window, cx))
                })
            })
            .collect();
        div()
            .id(id)
            .relative()
            .flex()
            .children(thumb)
            .children(words)
    })
}

/// How wide a segment is at the least.
fn needed(option: &Segment, window: &Window) -> f32 {
    let mut font = window.text_style().font();
    font.weight = FontWeight::NORMAL;
    let run = TextRun {
        len: option.name.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(option.name.clone(), px(SIZE), &[run], None);
    let lock = if option.is_locked { LOCK } else { 0.0 };
    f32::from(line.width) + 2.0 * BESIDE + lock
}

/// Shares `whole` among segments as `flex: 1` does: equally, but none gets
/// less than it needs.
fn shares(needs: &[f32], whole: f32) -> Vec<f32> {
    let mut is_fixed = vec![false; needs.len()];
    loop {
        let fixed = needs.iter().zip(&is_fixed).filter(|(_, fixed)| **fixed);
        let left = whole - fixed.map(|(need, _)| need).sum::<f32>();
        let among = is_fixed.iter().filter(|fixed| !**fixed).count();
        let share = left.max(0.0) / among.max(1) as f32;
        let is_short = |nth: usize| !is_fixed[nth] && needs[nth] > share;
        let short: Vec<_> = (0..needs.len()).filter(|nth| is_short(*nth)).collect();
        if short.is_empty() {
            let shared = needs.iter().zip(&is_fixed);
            return shared
                .map(|(need, fixed)| if *fixed { *need } else { share })
                .collect();
        }
        for nth in short {
            is_fixed[nth] = true;
        }
    }
}
