//! What an agent does that the chat's own started
//! (`workspace/panes/agent-pane.tsx`).

use fleetify_viewmodel::chat::{ChatTranscriptVm, Subagent, SubagentStatus, Transcript};
use fleetify_viewmodel::observe::Shown;
use fleetify_viewmodel::workspace::{agent_shown, word};
use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, Context, Div, Entity, FontWeight, Hsla,
    Task, Window,
};

use super::empty;
use crate::assets::Icon;
use crate::chat::transcript::TranscriptView;
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::icon::icon;
use crate::ui::mark::spinner;
use crate::ui::text::{label, paragraph};

pub struct AgentView {
    state: Entity<AppState>,
    session: String,
    chat: ChatTranscriptVm,
    shown: Shown<Transcript>,
    /// The run that shows, by the agent's ID.
    run: Option<(String, Entity<TranscriptView>)>,
    width: f32,
    _follows: Task<()>,
}

impl AgentView {
    pub fn new(state: Entity<AppState>, session: &str, cx: &mut Context<Self>) -> Self {
        let chat = state.update(cx, |state, cx| state.chat(session, cx));
        let transcript = chat.transcript().clone();
        let follows = cx.spawn(async move |this, cx| loop {
            let mut changes = transcript.subscribe();
            loop {
                let Some(update) = changes.next().await else {
                    return;
                };
                let kept = this.update(cx, |this: &mut Self, cx| {
                    cx.notify();
                    this.shown.update(update)
                });
                match kept {
                    Ok(Ok(())) => {}
                    // An update was missed: a new subscription starts from the
                    // whole.
                    Ok(Err(_)) => break,
                    Err(_) => return,
                }
            }
        });
        Self {
            state,
            session: session.to_owned(),
            chat,
            shown: Shown::default(),
            run: None,
            width: 0.0,
            _follows: follows,
        }
    }

    /// The run of `agent`. One that is a session of its own shows that one's
    /// chat.
    fn run_of(&mut self, agent: &Subagent, cx: &mut Context<Self>) -> Entity<TranscriptView> {
        if let Some((id, run)) = &self.run {
            if *id == agent.id {
                return run.clone();
            }
        }
        let state = self.state.clone();
        let is_session = state.read(cx).session(&agent.id).is_some();
        let run = if is_session {
            let chat = state.update(cx, |state, cx| state.chat(&agent.id, cx));
            cx.new(|cx| TranscriptView::new(state, &agent.id, chat, cx).beside())
        } else {
            let chat = self.chat.clone();
            let session = self.session.clone();
            cx.new(|cx| TranscriptView::new(state, &session, chat, cx).of_run(&agent.id, around))
        };
        self.run = Some((agent.id.clone(), run.clone()));
        run
    }
}

/// The colour of a run that failed or was stopped.
fn red(palette: Palette) -> Hsla {
    gpui::rgb(palette.pick(0xe5735f, 0xc4432b)).into()
}

fn mark(status: SubagentStatus, palette: Palette) -> Div {
    let mark = match status {
        SubagentStatus::Running => spinner(12.0, 1.7, palette.med()).into_any_element(),
        SubagentStatus::Completed => div()
            .text_color(palette.dim())
            .child(icon(Icon::Check, 13.0))
            .into_any_element(),
        SubagentStatus::Failed | SubagentStatus::Stopped => div()
            .text_color(red(palette))
            .child(icon(Icon::X, 13.0))
            .into_any_element(),
    };
    div()
        .flex()
        .flex_none()
        .justify_center()
        .w(px(16.0))
        .child(mark)
}

/// What is over a run, or what it came to under it.
fn around(agent: &Subagent, is_under: bool, palette: Palette) -> AnyElement {
    if !is_under {
        let kind = agent.task_type.clone().filter(|kind| !kind.is_empty());
        return div()
            .mb(px(16.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(10.0))
            .bg(hsla(palette.theme.color.surface.float))
            .shadow(palette.shadows(palette.theme.shadow.float_ring))
            .text_size(px(13.5))
            .line_height(relative(1.55))
            .text_color(palette.high())
            .child(paragraph(agent.description.clone()).spacing(-0.005))
            .children(kind.map(|kind| {
                div()
                    .mt(px(4.0))
                    .text_size(px(12.0))
                    .text_color(palette.dim())
                    .child(paragraph(kind))
            }))
            .into_any_element();
    }
    let has_ended = agent.status != SubagentStatus::Running;
    let summary = agent.summary.clone().filter(|_| has_ended);
    let summary = summary.filter(|summary| !summary.trim().is_empty());
    let card = summary.map(|summary| {
        let (caption, color) = match agent.status {
            SubagentStatus::Failed | SubagentStatus::Stopped => (word(agent.status), red(palette)),
            SubagentStatus::Running | SubagentStatus::Completed => ("Summary", palette.dim()),
        };
        div()
            .mt(px(16.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(10.0))
            .bg(palette.fg(0.045))
            .child(
                div()
                    .mb(px(4.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(label(caption)),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(relative(1.55))
                    .text_color(palette.med())
                    .child(paragraph(summary)),
            )
    });
    div().pb(px(12.0)).children(card).into_any_element()
}

impl Render for AgentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let now = &self.shown.snapshot;
        let agent = agent_shown(&now.subagents, now.subagent.as_deref()).cloned();
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(40.0))
            .pl(px(14.0))
            .pr(px(8.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle));
        let Some(agent) = agent else {
            let text = "When the agent hands work off, the sub-agent's live output appears here. \
                        Regular tools (Bash, Read, Edit…) stay inline in the chat.";
            return div().flex().flex_col().size_full().child(bar).child(
                div().flex_1().min_h_0().child(empty(
                    Icon::Activity,
                    "No sub-agent activity yet",
                    text,
                    palette,
                )),
            );
        };
        let failed = matches!(
            agent.status,
            SubagentStatus::Failed | SubagentStatus::Stopped
        );
        let bar = bar
            .child(mark(agent.status, palette))
            .child(
                div()
                    .min_w_0()
                    .max_w(relative(0.7))
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(agent.description.clone()).cut()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(13.0))
                    .text_color(if failed { red(palette) } else { palette.med() })
                    .child(label(word(agent.status))),
            );
        let run = self.run_of(&agent, cx);
        run.update(cx, |run, cx| run.set_width(self.width, cx));
        let this = cx.weak_entity();
        let measured = canvas(
            move |bounds, window, cx| {
                let width = f32::from(bounds.size.width);
                let _ = this.update(cx, |this, _| {
                    if this.width != width {
                        this.width = width;
                        let view = this.run.as_ref().map(|(_, run)| run.entity_id());
                        window.on_next_frame(move |_, cx| {
                            if let Some(view) = view {
                                cx.notify(view);
                            }
                        });
                    }
                });
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0();
        div().flex().flex_col().size_full().child(bar).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(measured)
                .child(run),
        )
    }
}
