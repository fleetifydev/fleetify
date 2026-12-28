//! A message, whatever it is (`message-content.tsx`, `message/`).

use std::sync::Arc;
use std::time::Duration;

use fleetify_content::directives::{clean_user_text, strip_directives};
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::{message as own, size as sizes, weight};
use fleetify_viewmodel::chat::notes::{self, Input};
use fleetify_viewmodel::chat::reading::{agent_task, compact_summary, is_command, starts_agent};
use fleetify_viewmodel::chat::turns::{thoughts_of, Part, Thought};
use fleetify_viewmodel::chat::{Block, Message, Role, SubagentStatus, Transcript};
use fleetify_viewmodel::mentions::Mentions;
use fleetify_viewmodel::sessions::list::folder_name;
use fleetify_viewmodel::steps;
use gpui::{
    div, prelude::*, px, relative, rgb, svg, AnyElement, App, FontWeight, Hsla, SharedString,
    TextStyleRefinement, Window,
};
use gpui_base::motion::transition;

use crate::assets::Icon;
use crate::chat::given;
use crate::chat::ink::{folded, whole, CopyLook, Flow, Folding, Ink, Pictured};
use crate::chat::markdown::markdown;
use crate::chat::steps::{agent, call, group, AgentStatus, Call};
use crate::theme::hsla;
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::light::{glowing_mark, lit};
use crate::ui::motion::{over, Hover};
use crate::ui::picture::fitted;
use crate::ui::rich::{Frame, Look};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const FADE_IN: Duration = Duration::from_millis(120);

/// A message as the chat shows it. `None` when it shows nothing.
pub fn message(
    message: &Arc<Message>,
    transcript: &Transcript,
    mentions: &Mentions,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    match message.role {
        Role::User => match Input::of(message) {
            Some(Input::Message(from)) => Some(from_agent(message, &from, ink, window, cx)),
            Some(input) => note(message, &input, ink, window, cx),
            None => users(message, mentions, ink, window, cx),
        },
        Role::Assistant => Some(match compact_summary(message) {
            Some(summary) => compacted(message, summary, ink, window, cx),
            None => agents(message, transcript, ink, window, cx),
        }),
        Role::System => systems(message, transcript, ink, window, cx),
    }
}

/// Has a block fade in as `.fade-in` does.
fn fading_in(id: &str, body: gpui::Div, ink: &Ink, window: &Window, cx: &App) -> gpui::Div {
    let arrival = ink.arrival(id, FADE_IN, window, cx);
    body.relative()
        .top(px(3.0 * (1.0 - arrival)))
        .opacity(arrival)
}

/// Input that the app itself gave the agent, in a line.
fn note(
    message: &Message,
    input: &Input,
    ink: &Ink,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let shown = match input {
        Input::Histories { .. } => Icon::BookOpen,
        _ => Icon::Inbox,
    };
    let line = div()
        .mt(px(-6.0))
        .mb(px(14.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(sizes::S11_5))
        .text_color(ink.palette.ghost())
        .child(icon(shown, 11.0))
        .child(ink.text(vec![(input.note()?.into(), Look::default())], false));
    Some(fading_in(&message.id, line, ink, window, cx).into_any_element())
}

/// A message from another agent.
fn from_agent(
    message: &Message,
    from: &notes::AgentMessage,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let palette = ink.palette;
    let (name, folder) = {
        let sender = from.from_id.as_deref();
        let sender = sender.and_then(|id| ink.state.read(cx).session(id));
        let title = sender.map(|sender| sender.title.trim());
        let folder = sender.map(|sender| folder_name(&sender.project_path).to_owned());
        (
            title
                .filter(|title| !title.is_empty())
                .unwrap_or(&from.from_title)
                .to_owned(),
            folder.filter(|folder| !folder.is_empty()),
        )
    };
    let head = div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .px(px(12.0))
        .pt(px(8.0))
        .pb(px(7.0))
        .border_b_1()
        .border_color(ink.line())
        .text_size(px(sizes::S11_5))
        .text_color(palette.dim())
        .child(icon(Icon::MessagesSquare, 12.0))
        .child(label("Message from"))
        .child(
            div()
                .font_weight(FontWeight(f32::from(weight::SEMIBOLD)))
                .text_color(palette.high())
                .child(label(name)),
        )
        .children(folder.map(|folder| {
            div()
                .font_family(ink.mono.clone())
                .text_size(px(sizes::S11))
                .text_color(palette.ghost())
                .child(label(folder))
        }));
    let inside = ink.narrower(2.0 + 24.0);
    let text = markdown(&from.body.clone().into(), &inside, window, cx);
    let card = div()
        .mt(px(4.0))
        .mb(px(14.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(ink.line())
        .bg(palette.srf())
        .overflow_hidden()
        .child(head)
        .child(div().px(px(12.0)).pt(px(9.0)).pb(px(10.0)).child(whole(
            vec![text],
            0.0,
            palette.scale,
        )));
    fading_in(&message.id, card, ink, window, cx).into_any_element()
}

/// What the user wrote.
fn users(
    message: &Message,
    mentions: &Mentions,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let palette = ink.palette;
    let texts: Vec<_> = message.content.iter().filter_map(Block::text).collect();
    let text = clean_user_text(&texts.join("\n"));
    let pictures: Vec<_> = message
        .content
        .iter()
        .enumerate()
        .filter_map(|(nth, block)| {
            let Block::Image(image) = block else {
                return None;
            };
            let url = || {
                Some(match &image.preview {
                    Some(preview) => preview.into(),
                    None => format!("data:{};base64,{}", image.media_type, image.data).into(),
                })
            };
            match ink.kept.picture_of((&*message.id, nth), url) {
                Pictured::As(picture) => Some(picture),
                Pictured::Not | Pictured::Unreadable => None,
            }
        })
        .collect();
    if text.is_empty() && pictures.is_empty() {
        return None;
    }
    let most = ink.width * 0.82 - 2.0 * own::PADDING_X;
    let has_pictures = !pictures.is_empty();
    let gap = if text.is_empty() { 0.0 } else { 8.0 };
    let pictures = has_pictures.then(|| {
        div().flex().flex_wrap().gap(px(8.0)).mb(px(gap)).children(
            pictures
                .into_iter()
                .map(|picture| fitted(picture, most, Some(240.0), window, cx).rounded(px(7.0))),
        )
    });
    let is_command = is_command(&text);
    let parts = with_mentions(&text, mentions, is_command, ink);
    let text = (!text.is_empty()).then(|| {
        let style = TextStyleRefinement {
            font_size: Some(px(ink.measure.own_size).into()),
            line_height: Some(relative(own::LEADING)),
            ..TextStyleRefinement::default()
        };
        let text = ink.text(parts, true).spacing(-0.004);
        let text = window.with_text_style(Some(style.clone()), |window| {
            let (_, natural) = text.widths(window);
            // A box around text that wraps is as wide as it may be.
            text.within(natural.min(px(most)))
        });
        div()
            .text_size(px(ink.measure.own_size))
            .line_height(relative(own::LEADING))
            .child(text)
    });
    let arrival = ink.arrival(&message.id, Duration::from_millis(420), window, cx);
    let bubble = div()
        .flex()
        .flex_col()
        .max_w(relative(0.82))
        .px(px(own::PADDING_X))
        .py(px(own::PADDING_Y))
        .rounded(px(own::RADIUS))
        .overflow_hidden()
        .bg(hsla(palette.theme.color.surface.secondary))
        .children(pictures)
        .children(text);
    Some(
        div()
            .relative()
            .top(px(16.0 * (1.0 - arrival)))
            .opacity(arrival)
            .flex()
            .justify_end()
            .w_full()
            .mb(px(own::GAP))
            .child(bubble)
            .into_any_element(),
    )
}

fn with_mentions(
    text: &str,
    mentions: &Mentions,
    is_command: bool,
    ink: &Ink,
) -> Vec<(SharedString, Look)> {
    let look = Look {
        color: Some(if is_command {
            rgb(0x60_a5_fa).into()
        } else {
            ink.palette.high()
        }),
        family: is_command.then(|| ink.mono.clone()),
        weight: is_command.then_some(FontWeight::MEDIUM),
        ..Look::default()
    };
    let blue = |alpha: f32| Hsla::from(rgb(0x60_a5_fa)).opacity(alpha);
    let mention = Look {
        color: Some(blue(0.9)),
        weight: Some(FontWeight::MEDIUM),
        framed: Some(Frame {
            background: blue(0.12),
            border: None,
            radius: 4.0,
            beside: 3.0,
            above: 0.0,
        }),
        ..look.clone()
    };
    let mut parts = Vec::new();
    let mut from = 0;
    for range in mentions.of(text) {
        if from < range.start {
            parts.push((text[from..range.start].to_owned().into(), look.clone()));
        }
        from = range.end;
        parts.push((text[range].to_owned().into(), mention.clone()));
    }
    if from < text.len() {
        parts.push((text[from..].to_owned().into(), look));
    }
    parts
}

/// The results of the calls in `blocks`, by the calls' IDs.
fn result<'a>(blocks: &'a [Block], id: &str) -> Option<(&'a str, bool)> {
    // The last one counts, as in the React UI.
    blocks.iter().rev().find_map(|block| match block {
        Block::ToolResult {
            tool_id,
            output,
            is_error,
        } if tool_id == id && !id.is_empty() => Some((output.as_str(), *is_error)),
        _ => None,
    })
}

/// Lays text and rows below each other with the space CSS gives them where
/// they meet (`.step-wrap + .md-body`).
#[derive(Default)]
struct Body {
    flows: Vec<Flow>,
    last: Option<Last>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Text,
    Rows,
}

impl Body {
    fn text(&mut self, mut flow: Flow) {
        if self.last == Some(Last::Rows) {
            flow.top = flow.top.max(12.0);
        }
        self.flows.push(flow);
        self.last = Some(Last::Text);
    }

    fn row(&mut self, mut flow: Flow) {
        if self.last == Some(Last::Text) {
            flow.top = -2.0;
        }
        self.flows.push(flow);
        self.last = Some(Last::Rows);
    }
}

fn agent_row(
    tool_id: &str,
    input: &serde_json::Value,
    transcript: &Transcript,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Flow {
    let known = transcript
        .subagents
        .iter()
        .find(|known| known.tool_use_id.as_deref() == Some(tool_id));
    let title = known.map_or_else(|| agent_task(input), |known| known.description.clone());
    let status = known.map(|known| match known.status {
        SubagentStatus::Running => AgentStatus::Running,
        SubagentStatus::Completed => AgentStatus::Done,
        SubagentStatus::Failed => AgentStatus::Failed,
        SubagentStatus::Stopped => AgentStatus::Stopped,
    });
    let run = known.map(|known| known.id.clone());
    agent(tool_id, title, status, run, ink, window, cx)
}

/// A turn's work, folded, under its answer.
pub struct Fold<'a> {
    pub chip: AnyElement,
    pub panel: Option<AnyElement>,
    /// What the agent thought in it.
    pub thoughts: &'a [Thought],
}

/// What an agent wrote, and what it did.
pub fn agents(
    message: &Arc<Message>,
    transcript: &Transcript,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let whole = Part {
        message: message.clone(),
        blocks: 0..message.content.len(),
    };
    answer(&whole, None, transcript, ink, window, cx)
}

/// The blocks of `part`, without what is under a message.
pub fn slim(
    part: &Part,
    transcript: &Transcript,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Vec<Flow> {
    let blocks = &part.message.content;
    let mut body = Body::default();
    let mut run: Vec<Call<'_>> = Vec::new();
    for block in &blocks[part.blocks.clone()] {
        match block {
            Block::ToolUse {
                tool_id,
                tool_name,
                tool_kind,
                input,
            } => {
                if starts_agent(tool_name) {
                    rows(&mut run, &mut body, ink, window, cx);
                    body.row(agent_row(tool_id, input, transcript, ink, window, cx));
                } else {
                    run.push(Call {
                        id: tool_id,
                        tool: tool_name,
                        kind: tool_kind.as_deref(),
                        input,
                        result: result(blocks, tool_id),
                        running: false,
                    });
                }
            }
            Block::ToolResult { .. } => {}
            block => {
                rows(&mut run, &mut body, ink, window, cx);
                if let Some(text) = block.text() {
                    let text = strip_directives(text);
                    if !text.is_empty() {
                        body.text(markdown(&text.into(), ink, window, cx));
                    }
                } else if let Some(card) =
                    super::cards::card(&part.message.id, block, ink, window, cx)
                {
                    body.flows.push(card);
                    body.last = None;
                }
            }
        }
    }
    rows(&mut run, &mut body, ink, window, cx);
    body.flows
}

/// The blocks of `part`, and under them what the agent thought, the turn's
/// `fold` and what can be done with the text.
pub fn answer(
    part: &Part,
    fold: Option<Fold<'_>>,
    transcript: &Transcript,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let message = &part.message;
    let mut flows = slim(part, transcript, ink, window, cx);
    let texts = message.content.iter().filter_map(Block::text);
    let has_text = texts.into_iter().any(|text| !text.trim().is_empty());

    let hover = Hover::of("message", window, cx);
    let thoughts = if ink.reads.is_summary() {
        Vec::new()
    } else {
        let before = fold.iter().flat_map(|fold| fold.thoughts).cloned();
        before.chain(thoughts_of(message)).collect()
    };
    if has_text || !thoughts.is_empty() || fold.is_some() {
        let hovered = hover.is_on(cx);
        let above = if fold.is_some() { 10.0 } else { 6.0 };
        let stats = stats(message, &thoughts, hovered, fold, ink, window, cx);
        flows.push(Flow::new(above, 0.0, stats));
    }
    let below = if has_text { own::GAP } else { 6.0 };
    let arrival = ink.arrival(&message.id, Duration::from_millis(380), window, cx);
    div()
        .id("message")
        .relative()
        .top(px(8.0 * (1.0 - arrival)))
        .opacity(arrival)
        .w_full()
        .on_hover(hover.listen())
        .child(whole(flows, below, ink.palette.scale))
        .into_any_element()
}

/// The fold of a turn without an answer, which has a place of its own.
pub fn alone(
    message: &Arc<Message>,
    fold: Fold<'_>,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let thoughts = fold.thoughts;
    let above = if thoughts.is_empty() { 0.0 } else { 10.0 };
    let stats = stats(message, thoughts, false, Some(fold), ink, window, cx);
    let stats = div().w_full().pt(px(above)).mb(px(22.0)).child(stats);
    stats.into_any_element()
}

/// Puts the calls made in a row into lines.
fn rows(run: &mut Vec<Call<'_>>, body: &mut Body, ink: &Ink, window: &mut Window, cx: &mut App) {
    let calls = std::mem::take(run);
    if ink.reads.is_summary() {
        return;
    }
    let kinds: Vec<_> = calls
        .iter()
        .map(|call| steps::kind(call.tool, call.kind))
        .collect();
    for range in steps::groups(&kinds) {
        if let Some(flow) = group(&calls[range], ink, window, cx) {
            body.row(flow);
        }
    }
}

/// Below a message: the agent's thoughts, and what to do with the message.
fn stats(
    message: &Message,
    thoughts: &[Thought],
    hovered: bool,
    fold: Option<Fold<'_>>,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let palette = ink.palette;
    let key = SharedString::from(format!("thoughts {}", message.id));
    let is_open = ink.reads.opens_thoughts() || ink.kept.is_open(&key);
    let texts: Vec<_> = message
        .content
        .iter()
        .filter_map(Block::text)
        .map(strip_directives)
        .collect();
    let text = texts.join("\n\n");
    let shown = match (hovered, thoughts.is_empty()) {
        (true, _) => 1.0,
        (false, false) => 0.5,
        (false, true) => 0.0,
    };
    let quick = |ms| over(Duration::from_millis(ms), easing::EASE);
    let opacity = transition("stats", shown, quick(200), window, cx);
    let buttons = transition(
        "buttons",
        if hovered { 1.0 } else { 0.0 },
        quick(150),
        window,
        cx,
    );
    let look = CopyLook {
        hovered: hsla(palette.theme.color.surface.active),
        rest: palette.dim(),
        under: palette.high(),
        radius: 5.0,
        stroke: 1.75,
        stays: Duration::from_secs(2),
    };
    let save = (!text.trim().is_empty())
        .then(|| super::memory::save_button(look, text.clone(), ink, window, cx));
    let buttons = ink.at_times(|ink| {
        (buttons > 0.0).then(|| {
            div()
                .ml_auto()
                .flex()
                .items_center()
                .gap(px(2.0))
                .opacity(buttons)
                .children(save)
                .child(ink.copy_button_as(look, text, window, cx))
        })
    });
    let thought = (!thoughts.is_empty()).then(|| {
        let spent = thoughts.iter().map(|(_, ms)| ms).sum();
        thought_button(key, is_open, spent, ink, window, cx)
    });
    let row = div()
        .flex()
        .items_center()
        .gap(px(9.0))
        .flex_1()
        .min_w_0()
        .min_h(px(22.0))
        .opacity(opacity)
        .children(thought)
        .children(buttons);
    let (chip, panel) = fold.map(|fold| (fold.chip, fold.panel)).unzip();
    let row = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .w_full()
        .children(chip)
        .child(row);
    let folding = Folding {
        height: Duration::from_millis(200),
        along: easing::EASE,
        fade: None,
    };
    let below = folded(
        "thoughts",
        is_open,
        folding,
        ink,
        window,
        cx,
        |ink, _, _| {
            let width = ink.width - 2.0 - 2.0 - 11.0;
            let mut all = div()
                .mt(px(7.0))
                .ml(px(2.0))
                .pl(px(11.0))
                .border_l_2()
                .border_color(ink.line())
                .text_size(px(sizes::S12_5))
                .line_height(relative(1.65));
            for (nth, (thought, _)) in thoughts.iter().enumerate() {
                let look = Look {
                    color: Some(palette.dim()),
                    italic: true,
                    ..Look::default()
                };
                let text = ink
                    .text(vec![(thought.clone().into(), look)], false)
                    .within(px(width));
                let above = if nth == 0 { 0.0 } else { 8.0 };
                all = all.child(div().mt(px(above)).child(text));
            }
            all.into_any_element()
        },
    );
    div()
        .w_full()
        .child(row)
        .children(below)
        .children(panel.flatten())
        .into_any_element()
}

fn thought_button(
    key: SharedString,
    is_open: bool,
    spent: i64,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let palette = ink.palette;
    let hover = Hover::of("thought", window, cx);
    let lit = is_open || hover.is_on(cx);
    let quick = Duration::from_millis(120);
    let washed = transition(
        "washed",
        if lit { 0.06 } else { 0.0 },
        over(quick, easing::EASE),
        window,
        cx,
    );
    let color = if lit { palette.med() } else { palette.dim() };
    let color = crate::ui::button::faded("thought color", color, quick, window, cx);
    let turn = transition(
        "thought turn",
        if is_open { 90.0 } else { 0.0 },
        over(Duration::from_millis(150), easing::EASE),
        window,
        cx,
    );
    let says = if spent > 0 {
        format!("Thought {}", steps::duration(spent))
    } else {
        "Thought".to_owned()
    };
    let title = if is_open {
        "Hide reasoning"
    } else {
        "Show reasoning"
    };
    let mark = if is_open {
        palette.high()
    } else {
        palette.med()
    };
    let (kept, view) = (ink.kept.clone(), window.current_view());
    let button = Ink::held(pressable("thought", title))
        .flex_none()
        .ml(px(-2.0))
        .pl(px(2.0))
        .pr(px(6.0))
        .py(px(2.0))
        .gap(px(6.0))
        .rounded(px(5.0))
        .bg(palette.fg(washed))
        .text_color(color)
        .text_size(px(sizes::S11))
        .font_weight(FontWeight::MEDIUM)
        .on_hover(hover.listen())
        .child(logo_mark(12.0, mark))
        .child(label(says))
        .child(
            div()
                .text_color(palette.ghost())
                .child(icon(Icon::ChevronRight, 10.0).turned(turn)),
        )
        .on_click(move |_, _, cx| {
            kept.turn(key.clone());
            cx.notify(view);
        });
    titled(button, title).into_any_element()
}

/// Fleetify's mark: three lines (`brand/logo-mark.tsx`).
pub fn logo_mark(size: f32, color: Hsla) -> impl IntoElement {
    const LINES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="3" rx="1.5" fill="#000"/><rect x="3" y="10.5" width="11" height="3" rx="1.5" fill="#000" opacity="0.85"/><rect x="3" y="17" width="7" height="3" rx="1.5" fill="#000" opacity="0.7"/></svg>"##;
    svg()
        .data(LINES)
        .flex_none()
        .size(px(size))
        .text_color(color)
}

/// The summary that a compacted conversation goes on from.
fn compacted(
    message: &Message,
    summary: &str,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let palette = ink.palette;
    // Open at first, so what is kept is that it is closed.
    let key = SharedString::from(format!("closed {}", message.id));
    let is_open = !ink.kept.is_open(&key);
    let turn = transition(
        "summary turn",
        if is_open { 90.0 } else { 0.0 },
        over(Duration::from_millis(150), easing::EASE),
        window,
        cx,
    );
    let stamp = crate::chat::when(&message.timestamp);
    let (kept, view) = (ink.kept.clone(), window.current_view());
    let head = Ink::held(pressable("summary", "Compaction summary"))
        .w_full()
        .py(px(2.0))
        .gap(px(7.0))
        .text_size(px(sizes::S12_5))
        .child(logo_mark(14.0, palette.high()))
        .child(
            div()
                .text_color(palette.low())
                .font_weight(FontWeight::MEDIUM)
                .child(label("Compacted successfully").spacing(-0.01)),
        )
        .child(
            div()
                .text_color(palette.dim())
                .child(label("· Compaction summary").spacing(-0.01)),
        )
        .child(
            div()
                .ml_auto()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .text_color(palette.ghost())
                .children(stamp.map(|stamp| {
                    div()
                        .text_size(px(sizes::S11_5))
                        .opacity(0.8)
                        .child(label(stamp))
                }))
                .child(icon(Icon::ChevronRight, 12.0).turned(turn)),
        )
        .on_click(move |_, _, cx| {
            kept.turn(key.clone());
            cx.notify(view);
        });
    let folding = Folding {
        height: Duration::from_millis(260),
        along: easing::ARRIVE,
        fade: None,
    };
    let summary = SharedString::from(summary.trim_start().to_owned());
    let below = folded(
        "summary",
        is_open,
        folding,
        ink,
        window,
        cx,
        |ink, window, cx| {
            let inside = ink.narrower(21.0);
            let text = markdown(&summary, &inside, window, cx);
            div()
                .pl(px(21.0))
                .pt(px(6.0))
                .child(whole(vec![text], 0.0, palette.scale))
                .into_any_element()
        },
    );
    let card = div()
        .w_full()
        .mt(px(6.0))
        .mb(px(14.0))
        .child(head)
        .children(below);
    fading_in(&message.id, card, ink, window, cx).into_any_element()
}

/// What the app says in a chat.
fn systems(
    message: &Message,
    transcript: &Transcript,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let mut given = message.content.iter();
    if let Some(card) =
        given.find_map(|block| given::card(&message.id, block, transcript, ink, window, cx))
    {
        return Some(fading_in(&message.id, card, ink, window, cx).into_any_element());
    }
    let mut cards = message.content.iter();
    if let Some(card) =
        cards.find_map(|block| super::cards::card(&message.id, block, ink, window, cx))
    {
        return Some(whole(vec![card], 0.0, ink.palette.scale));
    }
    // A sign-in goes away once it worked, and the card for a new agent once the user
    // called it off. What another session asks shows beside the map.
    let is_silent = |block: &Block| {
        matches!(
            block,
            Block::CliLogin(_) | Block::DispatchPermission { .. } | Block::SpawnForm(_)
        )
    };
    if message.content.iter().any(is_silent) {
        return None;
    }
    let text = message.first_text();
    if let Some(why) = text.strip_prefix("Task failed:") {
        let card = error(why.trim_start(), "ERROR", ink);
        let card = fading_in(&message.id, card, ink, window, cx);
        return Some(card.into_any_element());
    }
    let shown = if text.starts_with("Task complete:") {
        Icon::CircleCheck
    } else {
        Icon::ArrowRightLeft
    };
    let dim = ink.palette.dim();
    let width = ink.width - 2.0 - 24.0 - 12.0 - 9.0;
    let line = div()
        .mt(px(4.0))
        .mb(px(14.0))
        .px(px(12.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(ink.line())
        .bg(ink.palette.srf())
        .flex()
        .items_start()
        .gap(px(9.0))
        .text_color(dim)
        .child(div().flex_none().mt(px(1.0)).child(icon(shown, 12.0)))
        .child(
            div()
                .text_size(px(sizes::S12_5))
                .line_height(relative(1.5))
                .child(ink.plain(collapsed(text), dim).within(px(width))),
        );
    Some(fading_in(&message.id, line, ink, window, cx).into_any_element())
}

/// Text as HTML shows it: spaces and line ends in a row are one space.
fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An error in the chat (`chat-error.tsx`).
pub fn error(message: &str, title: impl Into<SharedString>, ink: &Ink) -> gpui::Div {
    let palette = ink.palette;
    let width = ink.width - 2.0 - 24.0 - 14.0 - 9.0;
    div()
        .mt(px(8.0))
        .mb(px(16.0))
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(11.0))
        .border_1()
        .border_color(ink.line())
        .bg(ink.card())
        .flex()
        .items_start()
        .gap(px(9.0))
        .child(
            div()
                .flex_none()
                .mt(px(1.5))
                .text_color(ink.error())
                .child(icon(Icon::CircleAlert, 14.0)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(sizes::S10))
                        .font_weight(FontWeight(f32::from(weight::SEMIBOLD)))
                        .text_color(palette.dim())
                        .child(label(title).spacing(0.03)),
                )
                .child(
                    div()
                        .text_size(px(sizes::S13))
                        .line_height(relative(1.5))
                        .child(
                            ink.plain(message.to_owned(), palette.high())
                                .within(px(width)),
                        ),
                ),
        )
}

/// The message that the agent writes right now (`streaming-message.tsx`).
/// `typed` is how much of the last text shows so far.
pub fn live(
    transcript: &Transcript,
    typed: &str,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let flows = written(transcript, typed, ink, window, cx);
    let content = div().child(whole(flows, own::GAP, ink.palette.scale));
    fading_in("live", content, ink, window, cx).into_any_element()
}

/// The parts of that, `typed` in place of the text that grows.
pub fn written(
    transcript: &Transcript,
    typed: &str,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Vec<Flow> {
    let blocks = &transcript.answer;
    let last_text = blocks.iter().rposition(|block| block.text().is_some());
    let result = |id: &str| {
        blocks
            .iter()
            .find_map(|block| result(std::slice::from_ref(&**block), id))
    };
    // What a turn folds away in the end isn't there while it goes on either.
    let folds = ink.reads.folds();
    let hides_steps = folds || ink.reads.is_summary();
    let mut body = Body::default();
    for (nth, block) in blocks.iter().enumerate() {
        if let Some(text) = block.text() {
            if folds && Some(nth) != last_text {
                continue;
            }
            let text = if Some(nth) == last_text {
                typed.to_owned()
            } else {
                strip_directives(text)
            };
            if !text.is_empty() {
                body.text(markdown(&text.into(), ink, window, cx));
            }
        } else if let Block::ToolUse {
            tool_id,
            tool_name,
            tool_kind,
            input,
        } = &**block
        {
            if hides_steps {
                continue;
            }
            let result = result(tool_id);
            let running = result.is_none();
            let one = Call {
                id: tool_id,
                tool: tool_name,
                kind: tool_kind.as_deref(),
                input,
                result,
                running,
            };
            body.row(call(&one, ink, window, cx));
        }
    }
    let running = transcript.calls.iter().filter(|_| !hides_steps);
    for (id, running) in running {
        let is_done = blocks
            .iter()
            .any(|block| matches!(&**block, Block::ToolUse { tool_id, .. } if tool_id == id));
        if !is_done {
            let one = Call {
                id,
                tool: &running.name,
                kind: None,
                input: &running.input,
                result: None,
                running: true,
            };
            body.row(call(&one, ink, window, cx));
        }
    }
    body.flows
}

/// A line that says what goes on: that the conversation is compacted, or that
/// a container starts.
pub fn progress(
    says: String,
    part: Option<f64>,
    after: Option<String>,
    ink: &Ink,
    cx: &App,
) -> AnyElement {
    let palette = ink.palette;
    let share = part.map(|part| part.clamp(0.0, 1.0) as f32);
    let bar = share.map(|share| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.0))
            .child(
                div()
                    .w(px(64.0))
                    .h(px(3.0))
                    .rounded(px(2.0))
                    .overflow_hidden()
                    .bg(palette.fg(0.1))
                    .child(div().h_full().w(relative(share)).bg(palette.high())),
            )
            .child(
                div()
                    .text_size(px(sizes::S9_5))
                    .text_color(palette.ghost())
                    .opacity(0.6)
                    .child(label(format!("{}%", (share * 100.0).round()))),
            )
    });
    div()
        .my(px(8.0))
        .max_w(px(640.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .child(glowing_mark(13.0, palette.high(), cx))
        .child(
            div()
                .flex()
                .min_w_0()
                .text_size(px(sizes::S12))
                .font_weight(FontWeight::MEDIUM)
                .child(lit(says, -0.01, palette, cx)),
        )
        .children(after.map(|after| {
            div()
                .text_size(px(sizes::S9_5))
                .font_family(ink.mono.clone())
                .text_color(palette.ghost())
                .opacity(0.5)
                .child(label(after))
        }))
        .children(bar)
        .into_any_element()
}
