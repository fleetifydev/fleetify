//! What the control centre tells of the picked row, part by part.

use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::fleet::control::{
    Bar, Block, Chip, Choice, Fact, Label, Mini, Part, PartKind, Server, Share, Sign, Stat, Text,
    Tone, Took,
};
use fleetify_viewmodel::fleet::layout::NodeState;
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Div, ElementId, FontWeight, Hsla, Pixels,
    SharedString, Stateful, Window,
};
use gpui_base::motion::transition;

use super::parts::{alarm, error, key_chip, sign, state_sign, Place};
use crate::fleet::{colored, AMBER, GREEN};
use crate::settings::parts::filled;
use crate::theme::Palette;
use crate::ui::button::{pressable, ringed};
use crate::ui::motion::over;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// How long a bar takes to its new length.
const GROWS: Duration = Duration::from_millis(400);
/// The size that names inherit, and that of small figures.
const NAME: f32 = 13.0;
const FIGURE: f32 = 10.5;
/// How wide a letter of them is, about.
const LETTER: f32 = 6.4;
/// The columns of a bar's row: its name, its value and its note.
const COLUMNS: (f32, f32, f32) = (92.0, 40.0, 82.0);

type Goes = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Draws the details of a row.
pub struct Sheet {
    pub palette: Palette,
    pub mono: SharedString,
    /// How wide the details are.
    pub room: f32,
    /// Shows an agent on the map.
    pub goes: Goes,
    /// Where `FLEET.md` is edited, and how the agent works.
    pub rules: Option<AnyElement>,
    pub tiles: Option<AnyElement>,
}

/// What a block is in, which a few of them look different by.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Around {
    kind: Option<PartKind>,
    is_bad: bool,
}

fn tall(height: f32) -> Div {
    div().flex().flex_none().h(px(height))
}

fn track(height: f32, palette: Palette) -> Div {
    div()
        .relative()
        .w_full()
        .h(px(height))
        .rounded(px(height / 2.0))
        .bg(filled(palette))
}

impl Sheet {
    pub fn show(&mut self, blocks: &[Block], window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let around = Around {
            kind: None,
            is_bad: false,
        };
        self.all(blocks, around, window, cx)
    }

    fn all(
        &mut self,
        blocks: &[Block],
        around: Around,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut shown = Vec::with_capacity(blocks.len());
        for (nth, block) in blocks.iter().enumerate() {
            let name = SharedString::from(format!("block {nth}"));
            shown.push(window.with_id(name, |window| self.block(nth, block, around, window, cx)));
        }
        shown
    }

    fn block(
        &mut self,
        nth: usize,
        block: &Block,
        around: Around,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let room = self.room;
        let element = match block {
            Block::Head {
                sign: which,
                title,
                chip,
                key,
            } => {
                // Figures are the only ones that say of when they are.
                let is_report = chip.is_some() && matches!(which, Sign::Fleet | Sign::Tool(_));
                let place = if is_report {
                    Place::Report
                } else {
                    Place::Head
                };
                let sign = sign(which, place, self.palette, cx);
                let key = key.as_deref().map(|key| key_chip(key, self.palette, cx));
                self.head(sign, title, chip.as_ref(), key)
            }
            Block::Facts(facts) => {
                // They stand close under a head, and apart under a text.
                let up = match around.kind {
                    None | Some(PartKind::Sheet | PartKind::Spaced) => -6.0,
                    Some(PartKind::Plain) => {
                        if nth == 0 {
                            -6.0
                        } else {
                            4.0
                        }
                    }
                    Some(_) => 0.0,
                };
                self.facts(facts).mt(px(up))
            }
            Block::Text { text, look } => self.text(text, *look),
            Block::Code { text, is_bad } => self.code(text, *is_bad || around.is_bad, room),
            Block::Stats(stats) => self.stats(stats),
            Block::States(states) => self.states(states, cx),
            Block::Bar(bar) => self.bar(nth, bar, window, cx),
            Block::Progress(part) => {
                let fill = self.fill(*part, 3.0, self.palette.low(), window, cx);
                div()
                    .mt(px(2.0))
                    .mb(px(6.0))
                    .child(track(3.0, self.palette).child(fill))
            }
            Block::Split(shares) => self.split(shares),
            Block::Pace {
                at,
                usual,
                long,
                is_slow,
            } => self.pace(*at, [*usual, *long], *is_slow, window, cx),
            Block::Model { name, figures } => self.model(name, figures),
            Block::Servers(servers) => self.servers(servers),
            Block::Agents(agents) => self.agents(agents, window, cx),
            Block::Choices(choices) => self.choices(choices),
            Block::Rules => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .children(self.rules.take()),
            Block::Controls(_) => div().children(self.tiles.take()),
            Block::Part(part) => self.part(part, window, cx),
        };
        element.into_any_element()
    }

    fn figure(&self, text: impl Into<SharedString>, color: Hsla) -> Div {
        tall(15.75)
            .font_family(self.mono.clone())
            .text_size(px(FIGURE))
            .text_color(color)
            .child(label(text))
    }

    fn head(&self, sign: AnyElement, title: &str, chip: Option<&Chip>, key: Option<Div>) -> Div {
        let palette = self.palette;
        let chip = chip.map(|chip| {
            let color = alarm(chip.tone, palette).unwrap_or(match chip.tone {
                Tone::Active => palette.med(),
                _ => palette.dim(),
            });
            tall(16.5)
                .ml_auto()
                .text_size(px(11.0))
                .text_color(color)
                .child(label(chip.text.clone()))
        });
        tall(21.0)
            .items_center()
            .min_w_0()
            .gap(px(8.0))
            .text_color(palette.med())
            .child(sign)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(title.to_owned()).cut()),
            )
            .children(key.map(|key| key.bg(palette.srf())))
            .children(chip)
    }

    fn facts(&self, facts: &[Fact]) -> Div {
        let palette = self.palette;
        let color = |fact: &Fact| {
            if fact.is_bad {
                error(palette)
            } else {
                palette.ghost()
            }
        };
        let one = |fact: &Fact| {
            // A long one, such as a folder, goes on in the next line.
            let is_long = fact.text.chars().count() as f32 * LETTER > self.room;
            let text = paragraph(fact.text.clone());
            let text = if is_long {
                text.within(px(self.room))
            } else {
                text.in_room_of(self.room)
            };
            div()
                .font_family(self.mono.clone())
                .text_size(px(FIGURE))
                .text_color(color(fact))
                .child(text)
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap_x(px(10.0))
            .gap_y(px(4.0))
            .children(facts.iter().map(one))
    }

    fn text(&self, text: &str, look: Text) -> Div {
        let palette = self.palette;
        let (color, most) = match look {
            Text::Plain => (palette.med(), 4),
            Text::Dim => (palette.dim(), 2),
            Text::Warning => (colored(AMBER), 4),
            Text::Bad => (error(palette), 4),
        };
        div()
            .flex_none()
            .text_size(px(12.5))
            .text_color(color)
            .child(lines(text, px(self.room), most))
    }

    fn code(&self, text: &str, is_bad: bool, room: f32) -> Div {
        let palette = self.palette;
        let color = if is_bad {
            error(palette)
        } else {
            palette.high()
        };
        div()
            .flex_none()
            .py(px(7.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .bg(palette.srf())
            .font_family(self.mono.clone())
            .text_size(px(11.5))
            .text_color(color)
            .child(lines(text, px(room - 18.0), 3))
    }

    fn stats(&self, stats: &[Stat]) -> Div {
        const GAP: f32 = 6.0;
        let palette = self.palette;
        let wide = (self.room - 2.0 * GAP) / 3.0;
        let tile = |(nth, stat): (usize, &Stat)| {
            let value = alarm(stat.tone, palette).unwrap_or(palette.high());
            let note = paragraph(stat.note.clone()).within(px((wide - 20.0).floor()));
            let tile = div()
                .id(("stat", nth))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .flex_1()
                .min_w_0()
                .py(px(8.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(palette.srf())
                .child(
                    tall(15.75)
                        .min_w_0()
                        .text_size(px(FIGURE))
                        .text_color(palette.ghost())
                        .child(label(stat.label.to_uppercase()).spacing(0.06).cut()),
                )
                .child(
                    tall(27.0)
                        .text_size(px(18.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(value)
                        .child(label(stat.value.clone()).tabular()),
                )
                .child(
                    div()
                        .font_family(self.mono.clone())
                        .text_size(px(FIGURE))
                        .line_height(relative(1.35))
                        .text_color(palette.ghost())
                        .child(note),
                );
            match &stat.title {
                Some(title) => titled(tile, title.clone()),
                None => tile,
            }
        };
        let rows = stats.chunks(3).enumerate().map(|(row, stats)| {
            let tiles = stats.iter().enumerate();
            let tiles = tiles.map(|(nth, stat)| tile((row * 3 + nth, stat)));
            div()
                .flex()
                .gap(px(GAP))
                .children(tiles.collect::<Vec<_>>())
        });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(GAP))
            .children(rows.collect::<Vec<_>>())
    }

    fn states(&self, states: &[(NodeState, usize); 4], cx: &App) -> Div {
        let palette = self.palette;
        let wide = (self.room - 10.0) / 2.0;
        let one = |(state, count): &(NodeState, usize)| {
            let (name, own) = match state {
                NodeState::Needs => ("Needs you", colored(AMBER)),
                NodeState::Failed => ("Failed", error(palette)),
                NodeState::Working => ("Working", palette.high()),
                NodeState::Done => ("Done", palette.high()),
            };
            let (text, number) = match count {
                0 => (palette.ghost(), palette.ghost()),
                _ => (palette.med(), own),
            };
            div()
                .flex()
                .items_center()
                .w(px(wide))
                .h(px(24.0))
                .gap(px(8.0))
                .text_size(px(12.0))
                .text_color(text)
                .child(state_sign(*state, 11.0, palette, cx))
                .child(label(name))
                .child(
                    div()
                        .ml_auto()
                        .font_family(self.mono.clone())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(11.5))
                        .text_color(number)
                        .child(label(count.to_string())),
                )
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap_x(px(10.0))
            .gap_y(px(2.0))
            .children(states.iter().map(one))
    }

    /// What fills a track of this height up to a `part`.
    fn fill(&self, part: f64, height: f32, color: Hsla, window: &mut Window, cx: &mut App) -> Div {
        let part = part.clamp(0.0, 1.0) as f32;
        let part = transition("fill", part, over(GROWS, easing::EASE), window, cx);
        div()
            .h_full()
            .w(relative(part))
            .rounded(px(height / 2.0))
            .bg(color)
    }

    fn bar(&self, nth: usize, bar: &Bar, window: &mut Window, cx: &mut App) -> Div {
        const GAP: f32 = 8.0;
        let palette = self.palette;
        let (name_wide, value_wide, note_wide) = COLUMNS;
        let alarm = alarm(bar.tone, palette);
        let fill = alarm.unwrap_or(palette.low());
        let fill = self.fill(f64::from(bar.share) / 100.0, 4.0, fill, window, cx);
        // The name of a part of its own is written as such.
        let name = if bar.is_named {
            div()
                .text_color(alarm.unwrap_or(palette.ghost()))
                .child(label(bar.name.to_uppercase()).spacing(0.06).cut())
        } else {
            div().child(label(bar.name.clone()).cut())
        };
        let figure = |wide: f32, size: f32, color: Hsla, text: &str| {
            div()
                .flex()
                .flex_none()
                .justify_end()
                .w(px(wide))
                .font_family(self.mono.clone())
                .text_size(px(size))
                .text_color(color)
                .child(label(text.to_owned()).tabular())
        };
        let row = div()
            .id(("bar", nth))
            .flex()
            .items_center()
            .h(px(18.0))
            .gap(px(GAP))
            .text_size(px(12.0))
            .text_color(palette.med())
            .child(name.flex().flex_none().w(px(name_wide)).min_w_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(track(4.0, palette).child(fill)),
            )
            .child(figure(
                value_wide,
                11.0,
                alarm.unwrap_or(palette.high()),
                &bar.value,
            ))
            .child(figure(note_wide, FIGURE, palette.ghost(), &bar.note));
        let row = match &bar.title {
            Some(title) => titled(row, title.clone()),
            None => row,
        };
        div().flex_none().child(row)
    }

    fn split(&self, shares: &[Share]) -> Div {
        let palette = self.palette;
        let color = |by: Took| match by {
            Took::Model => palette.med(),
            Took::Tools => palette.dim(),
            Took::Waiting => palette.ghost(),
        };
        // The gaps come off all of them alike.
        let gaps = 2.0 * shares.len().saturating_sub(1) as f32;
        let last = shares.len().saturating_sub(1);
        let parts = shares.iter().enumerate().map(|(nth, share)| {
            let wide = ((self.room - gaps) * share.share as f32).max(2.0);
            let round = |is_end: bool| px(if is_end { 3.0 } else { 0.0 });
            div()
                .h_full()
                .w(px(wide))
                .rounded_l(round(nth == 0))
                .rounded_r(round(nth == last))
                .bg(color(share.by))
        });
        let bar = div()
            .flex()
            .gap(px(2.0))
            .h(px(6.0))
            .rounded(px(3.0))
            .bg(filled(palette))
            .children(parts);
        let names = shares.iter().map(|share| {
            tall(17.25)
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_none()
                        .size(px(7.0))
                        .rounded(px(2.0))
                        .bg(color(share.by)),
                )
                .child(label(share.name))
                .child(self.figure(share.time.clone(), palette.ghost()))
        });
        let names = div()
            .flex()
            .flex_wrap()
            .gap_x(px(14.0))
            .gap_y(px(4.0))
            .text_size(px(11.5))
            .text_color(palette.med())
            .children(names);
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(6.0))
            .child(bar)
            .child(names)
    }

    fn pace(
        &self,
        at: f64,
        marks: [Option<f64>; 2],
        is_slow: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let palette = self.palette;
        let color = if is_slow {
            colored(AMBER)
        } else {
            palette.low()
        };
        let fill = self.fill(at, 4.0, color, window, cx);
        let looks = [(1.5, palette.med()), (1.0, palette.dim())];
        let marks = marks.into_iter().zip(looks);
        let marks = marks.filter_map(|(at, (wide, color))| {
            let mark = div()
                .absolute()
                .top(px(-3.0))
                .bottom(px(-3.0))
                .left(relative(at? as f32))
                .ml(px(-wide / 2.0))
                .w(px(wide))
                .bg(color);
            Some(mark)
        });
        let track = track(4.0, palette).child(fill).children(marks);
        div().flex_none().child(track)
    }

    fn model(&self, name: &str, figures: &[String]) -> Div {
        let palette = self.palette;
        let figures = figures.iter();
        let figures = figures.map(|text| self.figure(text.clone(), palette.ghost()));
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_baseline()
            .gap_x(px(10.0))
            .gap_y(px(4.0))
            .text_size(px(12.0))
            .child(
                tall(18.0)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(name.to_owned())),
            )
            .children(figures)
    }

    fn servers(&self, servers: &[Server]) -> Div {
        let palette = self.palette;
        let one = |(nth, server): (usize, &Server)| {
            let (dot, color) = match server.is_up {
                Some(true) => (colored(GREEN), palette.med()),
                Some(false) => (error(palette), error(palette)),
                None => (palette.ghost(), palette.med()),
            };
            let chip = div()
                .id(("server", nth))
                .flex()
                .flex_none()
                .items_center()
                .h(px(20.0))
                .px(px(7.0))
                .gap(px(5.0))
                .rounded(px(5.0))
                .bg(palette.srf())
                .text_size(px(11.0))
                .text_color(color)
                .child(div().flex_none().size(px(6.0)).rounded_full().bg(dot))
                .child(label(server.name.clone()));
            titled(chip, format!("{}: {}", server.name, server.status))
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(px(4.0))
            .children(servers.iter().enumerate().map(one))
    }

    fn agents(&self, agents: &[Mini], window: &mut Window, cx: &mut App) -> Div {
        let rows: Vec<_> = agents
            .iter()
            .map(|agent| self.agent(agent, window, cx))
            .collect();
        div().flex_none().children(rows)
    }

    fn agent(&self, agent: &Mini, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        let palette = self.palette;
        let (goes, id) = (self.goes.clone(), agent.id.clone());
        let name = ElementId::from(SharedString::from(agent.id.clone()));
        let row = pressable(name, agent.title.clone());
        let time = (!agent.time.is_empty()).then(|| {
            self.figure(agent.time.clone(), palette.ghost())
                .into_any_element()
        });
        ringed(row, agent.id.clone(), 6.0, window, cx)
            .w_full()
            .h(px(26.0))
            .px(px(6.0))
            .gap(px(8.0))
            .rounded(px(6.0))
            .text_size(px(NAME))
            .text_color(palette.med())
            .hover(|style| style.bg(palette.srf()).text_color(palette.high()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(14.0))
                    .child(state_sign(agent.state, 11.0, palette, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .max_w(relative(0.45))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(agent.title.clone()).cut()),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .text_color(palette.ghost())
                    .child(label(agent.sub.clone()).cut()),
            )
            .children(time)
            .on_click(move |_, window, cx| goes(&id, window, cx))
    }

    fn choices(&self, choices: &[Choice]) -> Div {
        let palette = self.palette;
        let one = |choice: &Choice| {
            let dot = div().flex_none().size(px(7.0)).rounded_full();
            let row = div()
                .flex()
                .items_center()
                .h(px(26.0))
                .px(px(8.0))
                .gap(px(9.0))
                .rounded(px(6.0))
                .text_size(px(12.5));
            let row = if choice.is_on {
                row.bg(palette.srf())
                    .text_color(palette.high())
                    .child(dot.bg(palette.high()))
            } else {
                row.text_color(palette.dim())
                    .child(dot.border_1().border_color(palette.ghost()))
            };
            let hint = choice.hint.map(|hint| {
                div()
                    .ml_auto()
                    .text_size(px(11.0))
                    .text_color(palette.ghost())
                    .child(label(hint))
            });
            row.child(label(choice.label)).children(hint)
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(2.0))
            .children(choices.iter().map(one))
    }

    fn part(&mut self, part: &Part, window: &mut Window, cx: &mut App) -> Div {
        let (gap, under) = match part.kind {
            PartKind::Plain => (0.0, 4.0),
            PartKind::Spaced => (5.0, 4.0),
            PartKind::Tight => (5.0, 0.0),
            PartKind::Split => (6.0, 0.0),
            PartKind::Windows => (4.0, 4.0),
            PartKind::Limits => (10.0, 4.0),
            PartKind::Sheet => (10.0, 0.0),
        };
        let name = part.label.as_ref();
        let is_bad = name.is_some_and(|name| name.tone == Tone::Bad);
        let name = name.map(|name| self.name(name, part.kind).mb(px(under)));
        let around = Around {
            kind: Some(part.kind),
            is_bad,
        };
        // The editor takes the room that is left.
        let fills = part.blocks.contains(&Block::Rules);
        let blocks = self.all(&part.blocks, around, window, cx);
        div()
            .flex()
            .flex_col()
            .map(|part| {
                if fills {
                    part.flex_1()
                } else {
                    part.flex_none()
                }
            })
            .gap(px(gap))
            .children(name)
            .children(blocks)
    }

    fn name(&self, name: &Label, kind: PartKind) -> Div {
        let palette = self.palette;
        let is_quiet = matches!(kind, PartKind::Tight | PartKind::Split);
        let color = alarm(name.tone, palette).unwrap_or(palette.ghost());
        let notes = name.notes.iter().map(|note| {
            let color = if note.is_bad {
                error(palette)
            } else {
                palette.low()
            };
            let (size, text) = if is_quiet {
                (FIGURE, note.text.clone())
            } else {
                (NAME, note.text.to_uppercase())
            };
            div()
                .flex()
                .min_w_0()
                .font_family(self.mono.clone())
                .text_size(px(size))
                .text_color(color)
                .child(label(text).cut())
        });
        tall(19.5)
            .items_center()
            .gap(px(6.0))
            .text_size(px(NAME))
            .text_color(color)
            .child(
                div()
                    .flex_none()
                    .child(label(name.text.to_uppercase()).spacing(0.06)),
            )
            .children(notes)
    }
}

/// A text of at most so many lines.
fn lines(text: &str, room: Pixels, most: usize) -> impl IntoElement {
    paragraph(text.to_owned()).within(room).most(most)
}
