//! The agents (`.side-agents`): by project, each with what it is at.

use std::sync::Arc;
use std::time::Duration;

use fleetify_host::backend_ready::BackendStart;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::sessions::list::{Entry, Group, Row, RowState, Subagent, SubagentState};
use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Bounds, Context, Div, ElementId, FontWeight,
    MouseButton, Pixels, Render, SharedString, Stateful, Window,
};
use gpui_base::motion::transition;

use super::{revealed, shortcut, Sidebar};
use crate::assets::{mono, Icon};
use crate::theme::{palette, Palette};
use crate::ui::button::{icon_button, pressable, ringed};
use crate::ui::collapse::collapse;
use crate::ui::icon::icon;
use crate::ui::in_turn;
use crate::ui::logo::logo;
use crate::ui::mark::spinner;
use crate::ui::motion::{over, Hover};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// A session that is dragged.
pub struct Dragged(pub String);

/// What is under the pointer while a session is dragged.
struct DraggedRow {
    title: SharedString,
    width: Pixels,
}

impl Render for DraggedRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        div()
            .flex()
            .w(self.width)
            .py(px(6.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .bg(palette.fg(0.05))
            .opacity(0.8)
            .font_family(crate::assets::FAMILY)
            .text_size(px(13.5))
            .line_height(px(18.0))
            .text_color(palette.fg(0.9))
            .child(label(self.title.clone()).spacing(-0.006).cut())
    }
}

/// What the rows are drawn with.
#[derive(Clone, Copy)]
struct Look {
    palette: Palette,
    /// How much of the counts and chevrons shows.
    revealed: f32,
}

fn folds() -> gpui_base::motion::Transition {
    over(Duration::from_millis(180), easing::EASE)
}

impl Sidebar {
    pub(super) fn agents(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        window.with_id("agents", |window| {
            let hover = Hover::of("hover", window, cx);
            let look = Look {
                palette,
                revealed: revealed(hover.is_on(cx), window, cx),
            };
            let list = self.state.read(cx).list().clone();
            let area = div()
                .id("list")
                .relative()
                .mt(px(16.0))
                .pb(px(8.0))
                .on_hover(hover.listen());
            if let Some(notice) = self.notice(palette, cx) {
                return area.child(notice).into_any_element();
            }
            let blocks = self.blocks(&list.entries, look, window, cx);
            area.child(in_turn(1).children(blocks))
                .child(self.options_button(look, window, cx))
                .into_any_element()
        })
    }

    /// What stands in place of an empty list.
    fn notice(&self, palette: Palette, cx: &App) -> Option<AnyElement> {
        let state = self.state.read(cx);
        let list = state.list();
        if !list.entries.is_empty() {
            return None;
        }
        if !list.options.search.is_empty() {
            let nothing = div()
                .py(px(4.0))
                .px(px(10.0))
                .text_size(px(11.5))
                .text_color(palette.ghost())
                .child(label("No results."));
            return Some(nothing.into_any_element());
        }
        // Until the backend answers the list isn't empty, but unknown.
        if !list.loaded || state.start != BackendStart::Bound {
            return Some(div().into_any_element());
        }
        let empty = div()
            .px(px(10.0))
            .text_size(px(12.5))
            .text_color(palette.dim())
            .child(paragraph(
                "Agents you start show up here, grouped by project.",
            ));
        Some(empty.into_any_element())
    }

    /// The "…" at the list's top right.
    fn options_button(
        &self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let at = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let placed = at.clone();
        div()
            .absolute()
            .right(px(4.0))
            .top_0()
            .opacity(look.revealed)
            .child(
                icon_button(
                    "options",
                    "List options",
                    icon(Icon::Ellipsis, 15.0),
                    look.palette,
                    window,
                    cx,
                )
                .child(
                    canvas(move |bounds, _, _| placed.set(bounds), |_, (), _, _| ())
                        .absolute()
                        .inset_0(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let button = at.get();
                    let below = gpui::point(button.left() - px(196.0), button.bottom() + px(4.0));
                    this.open_list_menu(below, window, cx);
                })),
            )
    }

    /// The list, a block for each heading.
    fn blocks(
        &mut self,
        entries: &[Arc<Entry>],
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let is_heading =
            |entry: &Arc<Entry>| matches!(**entry, Entry::Group(_) | Entry::Pinned { .. });
        let mut blocks = Vec::new();
        // The place that pins has to be there even with nothing pinned yet.
        let pins = entries
            .first()
            .is_some_and(|entry| matches!(**entry, Entry::Pinned { .. }));
        if !pins {
            blocks.extend(self.pin_zone(look.palette, cx));
        }
        let mut rest = entries;
        while let Some(first) = rest.first() {
            let headed = is_heading(first);
            let after = usize::from(headed);
            let end = rest[after..]
                .iter()
                .position(is_heading)
                .map_or(rest.len(), |end| after + end);
            let (block, others) = rest.split_at(end);
            rest = others;
            let content = &block[after..];
            blocks.push(match &**first {
                Entry::Pinned { count } => {
                    let heading = heading("Pinned", *count, None, false, look, window, cx);
                    let rows = self.rows(content, look, window, cx);
                    div()
                        .child(heading)
                        .children(rows)
                        .children(self.pin_zone(look.palette, cx))
                        .into_any_element()
                }
                Entry::Group(group) => {
                    let heading = self.group_heading(group, look, window, cx);
                    let rows = self.rows(content, look, window, cx);
                    let id = ElementId::Name(format!("group {}", group.name).into());
                    div()
                        .child(heading)
                        .child(collapse(
                            id,
                            !group.folded,
                            div().children(rows),
                            window,
                            cx,
                        ))
                        .into_any_element()
                }
                _ => div()
                    .children(self.rows(content, look, window, cx))
                    .into_any_element(),
            });
        }
        blocks
    }

    fn group_heading(
        &self,
        group: &Group,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (name, folded) = (group.name.clone(), group.folded);
        heading(
            &group.name,
            group.count,
            Some(folded),
            group.alert,
            look,
            window,
            cx,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.state.read(cx).vm.fold_group(&name, !folded);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_list_menu(event.position, window, cx);
            }),
        )
        .into_any_element()
    }

    /// Sessions, each with what is nested under it.
    fn rows(
        &mut self,
        entries: &[Arc<Entry>],
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let is_nested = |entry: &Arc<Entry>| match &**entry {
            Entry::Session(row) => row.nested,
            Entry::Subagent { .. } => true,
            _ => false,
        };
        let mut rows = Vec::new();
        let mut rest = entries;
        while let Some((first, others)) = rest.split_first() {
            let end = others
                .iter()
                .position(|entry| !is_nested(entry))
                .unwrap_or(others.len());
            let (nested, others) = others.split_at(end);
            rest = others;
            match &**first {
                Entry::Session(row) => {
                    rows.push(self.session(row, look, window, cx));
                    if !nested.is_empty() {
                        let inner = nested
                            .iter()
                            .filter_map(|entry| self.nested(entry, look, window, cx))
                            .collect::<Vec<_>>();
                        let id = ElementId::Name(format!("nest {}", row.id).into());
                        let nest = div()
                            .ml(px(14.0))
                            .pl(px(8.0))
                            .relative()
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .bottom_0()
                                    .w(px(1.0))
                                    .bg(look.palette.fg(0.1)),
                            )
                            .children(inner);
                        rows.push(collapse(id, !row.nest_folded, nest, window, cx));
                    }
                }
                Entry::PinnedGroup { name } => {
                    let heading = div()
                        .pt(px(6.0))
                        .px(px(10.0))
                        .pb(px(2.0))
                        .text_size(px(11.0))
                        .text_color(look.palette.ghost())
                        .child(label(name.clone()));
                    rows.push(heading.into_any_element());
                }
                _ => {}
            }
        }
        rows
    }

    fn nested(
        &mut self,
        entry: &Entry,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match entry {
            Entry::Session(row) => Some(self.session(row, look, window, cx)),
            Entry::Subagent { session_id, agent } => {
                let (id, run) = (session_id.clone(), agent.id.clone());
                let state = self.state.clone();
                Some(
                    subagent(agent, look.palette, window, cx)
                        .on_click(move |_, _, cx| {
                            state.update(cx, |state, cx| {
                                state.open_session(&id, cx);
                                state.chats().look_at(&id, &run);
                            });
                        })
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }

    fn session(
        &mut self,
        row: &Row,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = look.palette;
        let hovered = self.hovered.as_deref() == Some(&*row.id);
        let is_dragged = self.dragged.as_deref() == Some(&*row.id);
        let can_take = self
            .dragged
            .as_deref()
            .is_some_and(|dragged| self.state.read(cx).list().can_drop(dragged, &row.id));
        let id = SharedString::from(row.id.clone());

        let line = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .h(px(18.0))
            .child(title(row, palette))
            .children((row.nest > 0).then(|| self.nest_button(row, palette, window, cx)))
            .child(if hovered {
                self.meta(row, palette, cx).into_any_element()
            } else {
                at_rest(row, palette)
            });
        let button = pressable(id.clone(), row.title.clone());
        let button = ringed(button, id.clone(), 8.0, window, cx)
            .flex_col()
            .items_stretch()
            .w_full()
            .rounded(px(8.0))
            .map(|button| {
                if row.nested {
                    button.py(px(5.0)).px(px(10.0))
                } else {
                    button.gap(px(2.0)).pt(px(6.0)).px(px(10.0)).pb(px(7.0))
                }
            })
            .map(|button| {
                if row.open {
                    button.bg(palette.fg(0.085))
                } else {
                    button.hover(|style| style.bg(palette.fg(0.05)))
                }
            })
            .child(line)
            .when(!row.nested, |button| {
                let waits = row.state == RowState::Waiting;
                button.child(
                    div()
                        .flex()
                        .min_w_0()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(if waits { palette.med() } else { palette.dim() })
                        .child(label(row.line.clone()).cut()),
                )
            });

        let opened = (self.state.clone(), row.id.clone());
        let menu_of = row.clone();
        let sidebar = cx.entity().downgrade();
        let dragged_title = SharedString::from(row.title.clone());
        let rows = self.rows.clone();
        let (at, over_id) = (row.id.clone(), row.id.clone());
        let button = button
            .on_click(move |_, _, cx| {
                opened
                    .0
                    .update(cx, |state, cx| state.open_session(&opened.1, cx));
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.open_session_menu(&menu_of, event.position, window, cx);
                }),
            )
            .on_hover(cx.listener(move |this, on, window, cx| {
                this.hover_row(&over_id, *on, window, cx);
            }))
            .on_drag(Dragged(row.id.clone()), move |dragged, _, _, cx| {
                let width = sidebar.update(cx, |this, cx| {
                    this.dragged = Some(dragged.0.clone());
                    this.close_card(cx);
                    cx.notify();
                    let rows = this.rows.borrow();
                    rows.get(&dragged.0).map(|bounds| bounds.size.width)
                });
                let title = dragged_title.clone();
                let width = width.ok().flatten().unwrap_or_default();
                cx.new(|_| DraggedRow { title, width })
            });

        let group = SharedString::from(format!("drop {}", row.id));
        let (state, target) = (self.state.clone(), row.id.clone());
        div()
            .id(ElementId::Name(format!("row {}", row.id).into()))
            .relative()
            .group(group.clone())
            .when(is_dragged, |whole| whole.opacity(0.4))
            .child(
                canvas(
                    move |bounds, _, _| {
                        rows.borrow_mut().insert(at.clone(), bounds);
                    },
                    |_, (), _, _| (),
                )
                .absolute()
                .inset_0(),
            )
            .child(button)
            .when(can_take, |whole| {
                whole
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(8.0))
                            .right(px(8.0))
                            .h(px(2.0))
                            .rounded(px(1.0))
                            .bg(palette.high())
                            .invisible()
                            // Changes nothing, but without it the line has no
                            // hitbox, and GPUI then passes over the next one.
                            .drag_over::<Dragged>(|style, _, _, _| style)
                            .group_drag_over::<Dragged>(group, |style| style.visible()),
                    )
                    .on_drop(move |dragged: &Dragged, _, cx| {
                        state.read(cx).drop_on(&dragged.0, &target);
                    })
            })
            .into_any_element()
    }

    /// How many are nested, and the way to fold them.
    fn nest_button(
        &self,
        row: &Row,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (id, folded) = (row.id.clone(), row.nest_folded);
        let title = if folded {
            "Show nested sessions"
        } else {
            "Hide nested sessions"
        };
        let turn = window.with_id(SharedString::from(id.clone()), |window| {
            let turn = if folded { -90.0 } else { 0.0 };
            transition("nest-chevron", turn, folds(), window, cx)
        });
        titled(pressable("nest", title), title)
            .tab_stop(false)
            .flex_none()
            .h(px(18.0))
            .gap(px(3.0))
            .pl(px(3.0))
            .pr(px(5.0))
            .rounded(px(6.0))
            .text_size(px(11.5))
            .text_color(palette.dim())
            .hover(|style| style.bg(palette.fg(0.08)).text_color(palette.high()))
            .child(icon(Icon::ChevronDown, 12.0).stroke(2.2).turned(turn))
            .child(icon(Icon::Workflow, 12.0).stroke(1.8))
            .child(label(row.nest.to_string()).tabular())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.state.read(cx).vm.fold_nest(&id, !folded);
            }))
    }

    /// Under the pointer: the agent, its key and the way to its menu.
    fn meta(&self, row: &Row, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let menu_of = row.clone();
        let used = self.state.read(cx).used(&row.id, false);
        let amount = used.and_then(|used| used.amount);
        // It has the shortcut's place.
        let shortcut_key = row.shortcut.filter(|_| amount.is_none());
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .child(logo(&row.tool, 12.0))
            .children(amount.map(|amount| {
                div()
                    .flex_none()
                    .font_family(mono(cx))
                    .text_size(px(10.5))
                    .text_color(palette.dim())
                    .child(label(amount))
            }))
            .children(shortcut_key.map(|key| {
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(palette.ghost())
                    .child(label(shortcut(&key.to_string())))
            }))
            .child(
                titled(pressable("more", "More actions"), "More actions")
                    .tab_stop(false)
                    .justify_center()
                    .size(px(20.0))
                    .mr(px(-4.0))
                    .rounded(px(5.0))
                    .text_color(palette.ghost())
                    .hover(|style| style.bg(palette.fg(0.08)).text_color(palette.high()))
                    .child(icon(Icon::Ellipsis, 15.0))
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_session_menu(&menu_of, event.position(), window, cx);
                        }),
                    ),
            )
    }

    /// While a session is dragged: the place that pins it, or unpins it.
    fn pin_zone(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dragged = self.dragged.as_deref()?;
        let pinned = self.state.read(cx).session(dragged)?.pinned;
        let (shown, words) = if pinned {
            (Icon::PinOff, "Drop here to unpin")
        } else {
            (Icon::Pin, "Drop here to pin")
        };
        let state = self.state.clone();
        Some(
            div()
                .id("pin-zone")
                .flex()
                .items_center()
                .gap(px(9.0))
                .h(px(32.0))
                .my(px(2.0))
                .px(px(9.0))
                .rounded(px(8.0))
                .border_1()
                .border_dashed()
                .border_color(palette.fg(0.18))
                .text_size(px(12.5))
                .text_color(palette.dim())
                .drag_over::<Dragged>(move |style, _, _, _| {
                    style
                        .bg(palette.fg(0.06))
                        .text_color(palette.high())
                        .border_color(palette.fg(0.3))
                })
                .on_drop(move |dragged: &Dragged, _, cx| {
                    state.read(cx).pin(&dragged.0, !pinned);
                })
                .child(icon(shown, 13.0))
                .child(label(words))
                .into_any_element(),
        )
    }
}

/// The heading over a block (`.side-grp`). One that folds says whether it is.
fn heading(
    name: &str,
    count: usize,
    folded: Option<bool>,
    alert: bool,
    look: Look,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let palette = look.palette;
    let name = SharedString::new(name);
    let is_folded = folded == Some(true);
    let turn = window.with_id(name.clone(), |window| {
        let turn = if is_folded { -90.0 } else { 0.0 };
        transition("chevron", turn, folds(), window, cx)
    });
    let id = SharedString::from(format!("heading {name}"));
    let words = pressable(id.clone(), name.clone());
    let words = if folded.is_some() {
        ringed(words, id, 6.0, window, cx)
    } else {
        words.tab_stop(false)
    };
    let words = words
        .w_full()
        .h(px(26.0))
        .gap(px(5.0))
        .pl(px(10.0))
        .pr(px(34.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.dim())
        .child(div().flex().min_w_0().child(label(name.clone()).cut()))
        .when(alert, |heading| {
            heading.child(
                div()
                    .flex_none()
                    .size(px(5.0))
                    .rounded_full()
                    .bg(palette.high().opacity(0.8)),
            )
        })
        .child(
            div()
                .flex_none()
                .text_size(px(11.0))
                .text_color(palette.ghost())
                .opacity(look.revealed)
                .child(label(count.to_string()).tabular()),
        );
    let Some(folded) = folded else {
        return words.cursor_default();
    };
    let title = format!("{} {name}", if folded { "Show" } else { "Fold" });
    titled(words, title)
        .hover(|style| style.text_color(palette.high()))
        .child(
            div()
                .flex_none()
                .text_color(palette.ghost())
                .opacity(if folded { 1.0 } else { look.revealed })
                .child(icon(Icon::ChevronDown, 11.0).stroke(2.2).turned(turn)),
        )
}

/// A session's title (`.agent-row__t`).
fn title(row: &Row, palette: Palette) -> impl IntoElement {
    let color = match (row.open, row.nested) {
        (true, _) => palette.high(),
        (false, true) => palette.med(),
        (false, false) => palette.fg(0.9),
    };
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .text_size(px(if row.nested { 13.0 } else { 13.5 }))
        .text_color(color)
        .when(row.open, |title| title.font_weight(FontWeight::MEDIUM))
        .child(label(row.title.clone()).spacing(-0.006).cut())
}

/// What is at a session's end while the pointer is elsewhere: what it needs,
/// that it works, or when it was last used.
fn at_rest(row: &Row, palette: Palette) -> AnyElement {
    let pill = |words, color, background| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(18.0))
            .px(px(7.0))
            .rounded(px(9.0))
            .bg(palette.fg(background))
            .shadow(vec![palette.ring(palette.fg(0.14), true)])
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(label(words).spacing(0.01))
            .into_any_element()
    };
    let ago = || {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .text_size(px(11.5))
            .text_color(palette.ghost())
    };
    match row.state {
        RowState::Waiting => pill("Your turn", palette.high(), 0.12),
        RowState::Error => pill("Failed", palette.med(), 0.06),
        RowState::Running | RowState::Starting => ago()
            .child(spinner(11.0, 1.7, palette.med()))
            .into_any_element(),
        RowState::Idle => ago()
            .when(row.pinned, |ago| ago.child(icon(Icon::Pin, 10.0)))
            .child(label(row.ago.clone()).tabular())
            .into_any_element(),
    }
}

/// An agent a session sent out.
fn subagent(
    agent: &Subagent,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let group = SharedString::from(format!("subagent {}", agent.id));
    let end = div()
        .flex_none()
        .text_size(px(11.5))
        .text_color(palette.ghost());
    let end = match agent.state {
        SubagentState::Running => end.child(spinner(11.0, 1.7, palette.med())),
        SubagentState::Done => end.child(label("Done").tabular()),
        SubagentState::Failed => end.child(label("Failed").tabular()),
        SubagentState::Stopped => end.child(label("Stopped").tabular()),
    };
    let button = pressable(group.clone(), agent.title.clone());
    ringed(button, group, 8.0, window, cx)
        .w_full()
        .py(px(5.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .hover(|style| style.bg(palette.fg(0.05)))
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .h(px(18.0))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.0))
                        .text_color(palette.dim())
                        .child(label(agent.title.clone()).spacing(-0.006).cut()),
                )
                .child(end),
        )
}
