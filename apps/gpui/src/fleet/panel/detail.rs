//! Everything of one session, in Fleet's panel (`AgentDetail`).

use std::collections::HashMap;
use std::time::Duration;

use chrono::{Local, TimeZone as _};
use fleetify_client::protocol::Todo;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::fleet::panel::{Calls, Deed, FileUse, LogLine, Page, Spent};
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Context, Div, FontWeight, SharedString,
    Stateful, Window,
};
use gpui_base::motion::transition;

use super::parts::{ring, Kit};
use super::FleetPanel;
use crate::assets::Icon;
use crate::fleet::{colored, GREEN, RED};
use crate::settings::parts::{line, strong_line};
use crate::theme::hsla;
use crate::ui::button::{pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::over;
use crate::ui::rich::{rich, Look};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph, written};
use crate::ui::tooltip::titled;

/// A card is at least this wide, and they are this far apart and from the
/// panel's edges.
const LEAST: f32 = 248.0;
const GAP: f32 = 8.0;
const AROUND: f32 = 10.0;
/// What a card has at each side of what is in it.
const WITHIN: f32 = 13.0 + 1.0;
const TURNS: Duration = Duration::from_millis(150);

/// What of the log shows what came out of it, and how far that is scrolled.
pub type Unfolded = HashMap<String, SmoothScroll>;

/// What is under way with the session, or can be done.
#[derive(Clone, Copy)]
pub struct Underway {
    pub is_running: bool,
    pub stops: bool,
    pub is_deleted: bool,
}

impl Kit {
    pub fn page_head(
        &self,
        underway: Underway,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let back = ringed(pressable("back", "Fleet"), "back", 0.0, window, cx)
            .gap(px(5.0))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.dim())
            .child(icon(Icon::ChevronLeft, 14.0))
            .child(label("Fleet"))
            .on_click(cx.listener(|this, _, _, cx| this.close_page(cx)));
        let mut word = |id: &'static str, name: &'static str, cx: &mut App| {
            ringed(pressable(id, name), id, 0.0, window, cx)
                .flex_none()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.dim())
                .child(label(name))
        };
        let chat = word("open chat", "Open chat", cx)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.med())
            .on_click(cx.listener(|this, _, _, cx| this.open_chat(cx)));
        let stop = underway.is_running.then(|| {
            let name = if underway.stops {
                "Stopping…"
            } else {
                "Stop"
            };
            word("stop", name, cx)
                .ml(px(14.0))
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
        });
        let delete = if underway.is_deleted {
            word("delete", "Deleting…", cx).cursor_default()
        } else {
            word("delete", "Delete", cx)
                .hover(|style| style.text_color(colored(RED)))
                .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx)))
        };
        div()
            .flex()
            .items_center()
            .py(px(12.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(line(palette))
            .child(back)
            .child(div().flex_1())
            .child(chat)
            .children(stop)
            .child(titled(delete, "Delete this session").ml(px(14.0)))
    }

    /// The cards, as many beside each other as there is room for.
    pub fn page(
        &self,
        page: &Page,
        unfolded: &Unfolded,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> impl IntoElement {
        let whole = self.room - 2.0 * AROUND;
        let columns = ((whole + GAP) / (LEAST + GAP)).floor().max(1.0);
        let column = (whole - (columns - 1.0) * GAP) / columns;
        let small = [
            Some(self.routing(page)),
            Some(self.limits(page)),
            page.spent.as_ref().map(|spent| self.spent(spent)),
            self.workspace(page, window, cx),
        ];
        let small: Vec<_> = small.into_iter().flatten().collect();
        let mut rows = Vec::new();
        let mut row = Vec::new();
        for card in small {
            row.push(card.w(px(column)));
            if row.len() == columns as usize {
                rows.push(std::mem::take(&mut row));
            }
        }
        rows.push(row);
        let rows = rows.into_iter().filter(|row| !row.is_empty());
        let rows = rows.map(|row| div().flex().items_stretch().gap(px(GAP)).children(row));
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .p(px(AROUND))
            .child(self.about(page, cx))
            .children(rows)
            .children(self.todos(&page.todos, whole))
            .children(page.calls.map(|calls| self.calls(calls)))
            .children(self.files(&page.files, window, cx))
            .children(self.notes(&page.notes, whole))
            .children(self.log(&page.log, unfolded, whole, window, cx))
    }

    fn card(&self, name: &str, count: Option<String>) -> Div {
        let palette = self.palette;
        let head = (!name.is_empty()).then(|| {
            let count = count.map(|count| {
                div()
                    .flex_none()
                    .font_family(self.mono.clone())
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.med())
                    .child(label(count))
            });
            div()
                .flex()
                .justify_between()
                .items_start()
                .mb(px(10.0))
                // The two stand on one line.
                .when(count.is_some(), |head| head.h(px(15.5)))
                .child(
                    div()
                        .when(count.is_some(), |name| name.mt(px(2.0)))
                        .text_size(px(9.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(palette.ghost())
                        .child(label(name.to_uppercase()).spacing(0.06)),
                )
                .children(count)
        });
        div()
            .flex_none()
            .py(px(12.0))
            .px(px(13.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .children(head)
    }

    fn about(&self, page: &Page, cx: &App) -> Div {
        let (row, palette) = (&page.row, self.palette);
        let logo = (!row.tool.is_empty()).then(|| logo(row.tool.clone(), 12.0));
        self.card("", None)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ring(row.state.standing, 12.0, palette, cx))
                    .children(logo)
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.high())
                            .child(label(row.title.clone()).cut()),
                    )
                    .child(div().flex_1())
                    .child(self.word(row.state)),
            )
            .child(
                self.facts()
                    .mt(px(8.0))
                    .child(paragraph(page.facts.clone())),
            )
    }

    /// Small figures.
    fn facts(&self) -> Div {
        div()
            .font_family(self.mono.clone())
            .text_size(px(10.5))
            .text_color(self.palette.dim())
    }

    fn routing(&self, page: &Page) -> Div {
        let palette = self.palette;
        let count = if page.is_auto {
            "auto".to_owned()
        } else {
            page.row.tool.clone()
        };
        let model = page.row.model.clone().unwrap_or_else(|| "—".to_owned());
        let auto = page.is_auto.then(|| {
            div()
                .text_color(palette.med())
                .child(icon(Icon::Sparkles, 13.0))
        });
        self.card("Routing", Some(count)).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .children(auto)
                // The gap is there without the word too.
                .child(div().child(label(if page.is_auto { "Auto →" } else { "" })))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .font_family(self.mono.clone())
                        .text_size(px(12.0))
                        .child(label(model).cut()),
                ),
        )
    }

    fn limits(&self, page: &Page) -> Div {
        let palette = self.palette;
        let chips = page.limits.iter().map(|(name, value)| {
            div()
                .flex()
                .flex_none()
                .items_baseline()
                .gap(px(4.0))
                .py(px(4.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(line(palette))
                .bg(palette.srf())
                .text_size(px(10.5))
                .text_color(palette.med())
                .child(
                    div()
                        .text_size(px(8.5))
                        .text_color(palette.ghost())
                        .child(label(name.to_uppercase()).spacing(0.3 / 8.5)),
                )
                .child(label(value.clone()))
        });
        self.card("Security", None)
            .child(div().flex().flex_wrap().gap(px(6.0)).children(chips))
    }

    /// A bar that is filled to a `share` of it.
    fn bar(&self, height: f32, radius: f32, share: f32) -> Div {
        div()
            .h(px(height))
            .rounded(px(radius))
            .overflow_hidden()
            .bg(self.palette.srf())
            .child(
                div()
                    .h_full()
                    .w(relative(share))
                    .rounded_l(px(radius))
                    .when(share >= 0.99, |fill| fill.rounded_r(px(radius)))
                    .bg(self.palette.med()),
            )
    }

    fn spent(&self, spent: &Spent) -> Div {
        let palette = self.palette;
        let strong = |text: String| {
            let look = Look {
                color: Some(palette.med()),
                weight: Some(FontWeight::SEMIBOLD),
                ..Look::default()
            };
            (SharedString::from(text), look)
        };
        let plain = |text: &'static str| (SharedString::from(text), Look::default());
        let dot = || {
            let look = Look {
                color: Some(strong_line(palette)),
                ..Look::default()
            };
            (SharedString::from("·"), look)
        };
        let used = vec![
            strong(spent.input.clone()),
            plain(" in "),
            dot(),
            plain(" "),
            strong(spent.output.clone()),
            plain(" out "),
            dot(),
            plain(" "),
            strong(format!("{}%", spent.cached)),
            plain(" from cache"),
        ];
        let reused = spent.reused.clone().map(|count| {
            let look = Look {
                color: Some(colored(GREEN)),
                weight: Some(FontWeight::SEMIBOLD),
                ..Look::default()
            };
            div()
                .mt(px(8.0))
                .text_size(px(11.0))
                .text_color(palette.med())
                .child(rich(vec![
                    plain("cache reused "),
                    (count.into(), look),
                    plain(" tokens"),
                ]))
        });
        let budget = spent.of_budget;
        self.card("Cost", Some(spent.cost.clone()))
            .children(budget.map(|share| self.bar(6.0, 3.0, share).mb(px(8.0))))
            .child(self.facts().child(rich(used)))
            .children(reused)
    }

    fn workspace(
        &self,
        page: &Page,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> Option<Div> {
        let palette = self.palette;
        let branch = page.branch.as_ref()?;
        let resumable = branch.resumable.then(|| {
            div()
                .flex_none()
                .px(px(5.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(line(palette))
                .font_family(crate::assets::FAMILY)
                .text_size(px(8.5))
                .text_color(palette.ghost())
                .child(label("resumable"))
        });
        let name = branch.name.clone();
        let row = ringed(pressable("branch", name.clone()), "branch", 0.0, window, cx)
            .gap(px(8.0))
            .w_full()
            .font_family(self.mono.clone())
            .text_size(px(11.5))
            .text_color(palette.med())
            .child(
                div()
                    .text_color(palette.dim())
                    .child(icon(Icon::GitBranch, 12.0)),
            )
            .child(div().flex().flex_1().min_w_0().child(label(name).cut()))
            .children(resumable)
            .child(self.leads())
            .on_click(cx.listener(|this, _, _, cx| this.open_chat(cx)));
        Some(self.card("Workspace", None).child(row))
    }

    fn leads(&self) -> Div {
        let color = self.palette.ghost();
        div()
            .flex_none()
            .text_color(color)
            .child(icon(Icon::ChevronRight, 12.0))
    }

    fn todos(&self, todos: &[Todo], room: f32) -> Option<Div> {
        if todos.is_empty() {
            return None;
        }
        let palette = self.palette;
        let done = todos.iter().filter(|todo| todo.status == "completed");
        let done = done.count();
        let share = (done as f32 / todos.len() as f32 * 100.0).round() / 100.0;
        let rows = todos.iter().map(|todo| {
            let (is_done, is_on) = (todo.status == "completed", todo.status == "in_progress");
            let color = match (is_done, is_on) {
                (true, _) => palette.dim(),
                (_, true) => palette.high(),
                (false, false) => palette.med(),
            };
            let sign = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(14.0))
                .mt(px(1.0))
                .rounded(px(4.0));
            let sign = if is_done {
                let within = hsla(palette.theme.color.surface.page);
                sign.bg(palette.med())
                    .text_color(within)
                    .child(icon(Icon::Check, 9.0).stroke(3.0))
            } else {
                let dot = div().size(px(5.0)).rounded(px(2.5)).bg(palette.high());
                sign.border(px(1.5))
                    .border_color(palette.ghost())
                    .children(is_on.then_some(dot))
            };
            let text = match &todo.active_form {
                Some(active) if is_on && !active.is_empty() => active,
                _ => &todo.content,
            };
            let look = Look {
                struck: is_done,
                ..Look::default()
            };
            let text = rich(vec![(text.clone().into(), look)]);
            div()
                .flex()
                .items_start()
                .gap(px(9.0))
                // 2.5 px each, of which GPUI would make 2.
                .pt(px(3.0))
                .pb(px(2.0))
                .text_size(px(12.5))
                .text_color(color)
                .child(sign)
                .child(
                    div()
                        .min_w_0()
                        .child(text.within(px(room - 2.0 * WITHIN - 23.0))),
                )
        });
        Some(
            self.card("Tasks", Some(format!("{done}/{}", todos.len())))
                .child(self.bar(3.0, 2.0, share).mb(px(10.0)))
                .children(rows),
        )
    }

    fn calls(&self, calls: Calls) -> Div {
        let palette = self.palette;
        let all = [
            (Icon::Eye, calls.read, "READ"),
            (Icon::Pencil, calls.edit, "EDIT"),
            (Icon::Terminal, calls.shell, "BASH"),
            (Icon::Globe, calls.web, "WEB"),
        ];
        let boxes = all.map(|(sign, count, name)| {
            div()
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .py(px(9.0))
                .px(px(6.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(line(palette))
                .child(
                    div()
                        .self_start()
                        .text_color(palette.dim())
                        .child(icon(sign, 12.0)),
                )
                .child(
                    div()
                        .mt(px(5.0))
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.high())
                        .child(label(count.to_string())),
                )
                .child(
                    div()
                        .mt(px(1.0))
                        .text_size(px(7.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.dim())
                        .child(label(name).spacing(0.3 / 7.5)),
                )
        });
        self.card("Tool calls", Some(calls.all.to_string()))
            .child(div().flex().gap(px(8.0)).children(boxes))
    }

    fn files(
        &self,
        files: &[FileUse],
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> Option<Div> {
        if files.is_empty() {
            return None;
        }
        let palette = self.palette;
        let rows: Vec<_> = files
            .iter()
            .map(|file| {
                let key = SharedString::from(format!("file {}", file.path));
                ringed(
                    pressable(key.clone(), file.path.clone()),
                    key,
                    0.0,
                    window,
                    cx,
                )
                .gap(px(8.0))
                .w_full()
                .py(px(4.0))
                .font_family(self.mono.clone())
                .text_size(px(11.0))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .text_color(palette.med())
                        .child(label(file.path.clone()).cut()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.ghost())
                        .child(label(file.used.clone())),
                )
                .child(self.leads())
                .on_click(cx.listener(|this, _, _, cx| this.open_chat(cx)))
            })
            .collect();
        Some(
            self.card("Files", Some(files.len().to_string()))
                .children(rows),
        )
    }

    fn notes(&self, notes: &[(String, String)], room: f32) -> Option<Div> {
        if notes.is_empty() {
            return None;
        }
        let palette = self.palette;
        let rows = notes.iter().enumerate().map(|(nth, (title, text))| {
            let title = (!title.is_empty()).then(|| {
                div()
                    .mb(px(3.0))
                    .text_size(px(9.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(palette.dim())
                    .child(label(title.to_uppercase()).spacing(0.3 / 9.0))
            });
            div()
                .py(px(6.0))
                .when(nth > 0, |row| row.border_t_1().border_color(line(palette)))
                .children(title)
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(relative(1.5))
                        .text_color(palette.med())
                        .child(paragraph(text.clone()).within(px(room - 2.0 * WITHIN))),
                )
        });
        Some(
            self.card("Memory", Some(notes.len().to_string()))
                .children(rows),
        )
    }

    fn log(
        &self,
        log: &[LogLine],
        unfolded: &Unfolded,
        room: f32,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> Option<Div> {
        if log.is_empty() {
            return None;
        }
        let mut end = 0.0_f32;
        let rows: Vec<_> = log
            .iter()
            .map(|entry| {
                // A row is some pixels and a part of one tall. The parts would
                // be lost one by one, and so go to the rows by turns.
                let start = end;
                end += if entry.deed == Deed::Command {
                    25.5
                } else {
                    25.25
                };
                let height = end.round() - start.round();
                let output = unfolded.get(&entry.id);
                self.entry(entry, height, output, room, window, cx)
            })
            .collect();
        Some(
            self.card("Activity", Some(log.len().to_string()))
                .children(rows),
        )
    }

    fn entry(
        &self,
        entry: &LogLine,
        height: f32,
        output: Option<&SmoothScroll>,
        room: f32,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> AnyElement {
        let palette = self.palette;
        let key = SharedString::from(format!("deed {}", entry.id));
        window.with_id(key.clone(), |window| {
            let turned = if output.is_some() { 90.0 } else { 0.0 };
            let turned = transition("turned", turned, over(TURNS, easing::EASE), window, cx);
            let row = self.entry_line(entry, height, key, turned, window, cx);
            let output = output.map(|scroll| {
                let text = written(&entry.output);
                // Its time, its own sides and its lines.
                let room = room - 2.0 * WITHIN - 38.0 - 20.0 - 2.0;
                let area = scroll
                    .area("output", window, cx)
                    .max_h(px(180.0))
                    .py(px(8.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(line(palette))
                    .bg(palette.srf())
                    .font_family(self.mono.clone())
                    .text_size(px(10.0))
                    .line_height(relative(1.5))
                    .text_color(palette.med())
                    .child(text.within(px(room)));
                div().mt(px(1.0)).mb(px(7.0)).ml(px(38.0)).child(area)
            });
            div().child(row).children(output).into_any_element()
        })
    }

    fn entry_line(
        &self,
        entry: &LogLine,
        height: f32,
        key: SharedString,
        turned: f32,
        window: &mut Window,
        cx: &mut Context<FleetPanel>,
    ) -> Stateful<Div> {
        let palette = self.palette;
        let sign = match entry.deed {
            Deed::Edit => Icon::Pencil,
            Deed::Read => Icon::Eye,
            Deed::Command => Icon::Terminal,
            Deed::Fetch => Icon::Globe,
            Deed::Error => Icon::CircleAlert,
            Deed::Question => Icon::Help,
            Deed::Server => Icon::Server,
            Deed::Other => Icon::Sparkles,
        };
        // They all stand on one line: the smaller the lettering, the further
        // down it begins.
        let is_command = entry.deed == Deed::Command;
        let down = if is_command { 0.0 } else { 1.0 };
        let text = div().flex().flex_1().min_w_0().text_color(palette.dim());
        let text = if is_command {
            text.mt(px(1.0))
                .font_family(self.mono.clone())
                .text_size(px(11.0))
        } else {
            text.text_size(px(11.5))
        };
        let at = entry.at.map_or_else(String::new, clock);
        let has_more = !entry.output.is_empty();
        let row = if has_more {
            ringed(pressable(key, entry.text.clone()), "deed", 0.0, window, cx)
        } else {
            div().id(key).flex()
        };
        let id = entry.id.clone();
        row.items_start()
            .gap(px(9.0))
            .w_full()
            .h(px(height))
            .py(px(4.0))
            .child(
                div()
                    .flex_none()
                    .mt(px(1.0 + down))
                    .w(px(38.0))
                    .font_family(self.mono.clone())
                    .text_size(px(10.0))
                    .text_color(palette.ghost())
                    .child(label(at).tabular()),
            )
            .child(
                div()
                    .flex_none()
                    .mt(px(1.0 + down))
                    .text_color(palette.dim())
                    .child(icon(sign, 12.0)),
            )
            .child(text.child(label(entry.text.clone()).cut()))
            .when(has_more, |row| {
                let sign = icon(Icon::ChevronRight, 12.0).turned(turned);
                row.child(
                    div()
                        .flex_none()
                        .mt(px(down))
                        .text_color(palette.ghost())
                        .child(sign),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.unfold(&id, cx)))
            })
    }
}

/// The time of day at `ms`, on this computer's clock.
fn clock(ms: i64) -> String {
    let at = Local.timestamp_millis_opt(ms).single();
    at.map_or_else(String::new, |at| at.format("%H:%M").to_string())
}
