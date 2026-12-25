//! The chip with the conversations of Claude Code's own command line that the
//! session can go on with.

use std::time::Duration;

use fleetify_viewmodel::draft::history::{self, accounts, matching, Account, Conversation};
use fleetify_viewmodel::draft::Draft;
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, Entity, FontWeight, SharedString, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::parts::{bare, chip, heading, mark, menu, quiet, row, words, Is, TEXT};
use super::{typed, Open, Setup};
use crate::assets::{mono, Icon};
use crate::settings::parts::line;
use crate::theme::Palette;
use crate::ui::button::faded;
use crate::ui::field::field;
use crate::ui::icon::icon;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// How long after a folder was picked they are read.
const WAITS: Duration = Duration::from_millis(350);
const QUICK: Duration = Duration::from_millis(100);

pub(super) struct HistoryPart {
    kept: Vec<Conversation>,
    is_reading: bool,
    /// Only those about the draft's folder.
    here_only: bool,
    /// Only those of this account.
    account: Option<Account>,
    search: Entity<InputState>,
    _reads: Task<()>,
}

impl HistoryPart {
    pub fn new(window: &mut Window, cx: &mut Context<Setup>) -> Self {
        let search = field("Search conversations…", window, cx);
        cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            kept: Vec::new(),
            is_reading: false,
            here_only: false,
            account: None,
            search,
            _reads: Task::ready(()),
        }
    }
}

/// Why `draft` can't go on with one, if it can't.
fn refusal(draft: &Draft) -> Option<&'static str> {
    if draft.folder().is_none() {
        Some("Pick a folder first to see previous Claude conversations")
    } else if draft.session().tool != "claude-code" {
        Some("History resume currently supports Claude only")
    } else {
        None
    }
}

/// A session's ID as short as it is shown.
fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

impl Setup {
    /// Reads the conversations there are, for a draft that can go on with one.
    pub(super) fn read_history(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft.as_ref().filter(|draft| refusal(draft).is_none());
        let Some(draft) = draft else {
            self.history.kept.clear();
            self.history.is_reading = false;
            self.history._reads = Task::ready(());
            return;
        };
        let folder = draft.folder().filter(|_| self.history.here_only);
        let folder = folder.map(str::to_owned);
        let client = self.client(cx);
        let runtime = self.state.read(cx).runtime.clone();
        self.history.is_reading = true;
        self.history._reads = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WAITS).await;
            let asked =
                runtime.spawn(async move { client.kept_conversations(folder.as_deref()).await });
            let kept = match asked.await {
                Ok(Ok(kept)) => history::read(kept),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "couldn't list the kept conversations");
                    Vec::new()
                }
                Err(_) => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                this.history.is_reading = false;
                this.history.kept = kept;
                cx.notify();
            });
        });
    }

    pub(super) fn history_chip(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let refusal = refusal(draft);
        let kept = &self.history.kept;
        let id = draft.session().claude_session_id.as_deref();
        let resumed = id.map(|id| {
            let row = kept.iter().find(|row| row.id == id);
            row.map_or_else(|| short(id).to_owned(), |row| row.summary.clone())
        });
        let is_open = self.is_open(Open::History);
        let title = match (refusal, &resumed) {
            (Some(refusal), _) => refusal.to_owned(),
            (None, Some(resumed)) => format!("Resuming \"{resumed}\". Click to change."),
            (None, None) => history::title(kept.len(), self.history.is_reading),
        };
        let is_filled = is_open || resumed.is_some();
        let parts = match resumed {
            Some(resumed) => vec![
                div()
                    .flex_none()
                    .size(px(6.0))
                    .rounded_full()
                    .bg(gpui::rgb(0x4a_de_80))
                    .into_any_element(),
                div()
                    .flex()
                    .max_w(px(160.0))
                    .child(label(resumed).cut())
                    .into_any_element(),
            ],
            None => {
                let color = if refusal.is_none() {
                    palette.high()
                } else {
                    palette.dim()
                };
                let count = Some(kept.len()).filter(|count| *count > 0);
                let clock = if count.is_some() {
                    palette.high()
                } else {
                    palette.dim()
                };
                let mut parts = vec![
                    mark(Icon::History, clock),
                    div()
                        .text_color(color)
                        .child(label("History"))
                        .into_any_element(),
                ];
                parts.extend(count.map(|count| {
                    div()
                        .ml(px(1.0))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.dim())
                        .child(label(count.to_string()).tabular())
                        .into_any_element()
                }));
                parts
            }
        };
        let is = Is {
            open: is_filled,
            enabled: refusal.is_none(),
            opens: false,
        };
        let title = (!is_open).then(|| title.into());
        let chip = chip("history", "History", title, is, parts, window, cx).on_click(cx.listener(
            move |this, _, _, cx| {
                if refusal.is_none() {
                    this.toggle(Open::History, cx);
                }
            },
        ));
        let open = is_open.then(|| {
            let content = self.history_menu(draft, palette, window, cx);
            let menu = menu(
                "history-menu",
                440.0,
                content,
                &self.menu_at,
                palette,
                window,
            );
            // Over the card with the last folder.
            self.over_page(menu, 1, cx)
        });
        div().relative().flex_none().child(chip).children(open)
    }

    fn history_menu(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let part = &self.history;
        let title =
            div()
                .flex()
                .items_center()
                .justify_between()
                .pt(px(8.0))
                .pb(px(6.0))
                .px(px(12.0))
                .child(heading(
                    "Resume from Claude CLI",
                    10.5,
                    FontWeight::SEMIBOLD,
                    0.3,
                    palette,
                ))
                .children(part.is_reading.then(|| {
                    words("Loading…", 10.5, FontWeight::MEDIUM, palette.dim()).flex_none()
                }));
        let scopes = [("All projects", false), ("This folder", true)]
            .map(|(name, here_only)| self.scope(name, here_only, palette, window, cx));
        let search = div()
            .flex()
            .items_center()
            .h(px(26.0))
            .px(px(9.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.fg(0.04))
            .child(bare(&part.search, TEXT, palette, cx));
        let typed = typed(&part.search, cx);
        let found = matching(&part.kept, part.account.as_ref(), &typed);
        let own = draft.session().claude_session_id.as_deref();
        let list = if !found.is_empty() {
            let now = chrono::Utc::now().timestamp_millis();
            let rows: Vec<_> = found
                .into_iter()
                .map(|row| conversation(row, own == Some(&*row.id), now, palette, window, cx))
                .collect();
            Some(
                div()
                    .id("conversations")
                    .max_h(px(360.0))
                    .overflow_y_scroll()
                    .pt(px(2.0))
                    .pb(px(6.0))
                    .px(px(6.0))
                    .children(rows)
                    .into_any_element(),
            )
        } else if part.is_reading {
            None
        } else {
            let is_filtered = part.account.is_some() || !typed.is_empty();
            let says = if is_filtered {
                "No conversations match this filter."
            } else {
                "No previous Claude conversations found."
            };
            Some(
                div()
                    .flex()
                    .justify_center()
                    .pt(px(12.0))
                    .pb(px(16.0))
                    .px(px(14.0))
                    .child(words(says, 12.0, FontWeight::NORMAL, palette.low()))
                    .into_any_element(),
            )
        };
        let under = || div().px(px(10.0)).pb(px(6.0));
        div()
            .p(px(4.0))
            .child(title)
            .child(under().flex().children(scopes))
            .child(
                under()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.0))
                    .children(self.account_chips(palette, window, cx)),
            )
            .child(under().child(search))
            .children(list)
    }

    fn scope(
        &self,
        name: &'static str,
        here_only: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_on = self.history.here_only == here_only;
        window.with_id(name, |window| {
            let (fill, text) = lit(is_on, 0.03, palette, window, cx);
            quiet(name, name, true, window, cx)
                .flex_1()
                .justify_center()
                .h(px(26.0))
                .border_1()
                .border_color(line(palette))
                .map(|part| {
                    if here_only {
                        part.border_l_0().rounded_r(px(6.0))
                    } else {
                        part.rounded_l(px(6.0))
                    }
                })
                .bg(fill)
                .child(words(name, TEXT, FontWeight::MEDIUM, text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.history.here_only != here_only {
                        this.history.here_only = here_only;
                        this.read_history(cx);
                        cx.notify();
                    }
                }))
        })
    }

    fn account_chips(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let kept = &self.history.kept;
        let all = (None, kept.len());
        let own = accounts(kept).into_iter();
        let chips = std::iter::once(all).chain(own.map(|(account, count)| (Some(account), count)));
        let chip = |(account, count): (Option<&Account>, usize)| {
            let name = SharedString::from(account.map_or("All", Account::name).to_owned());
            let is_on = self.history.account.as_ref() == account;
            let id = SharedString::from(format!("account {name}"));
            let dot = account.map(|account| dot(5.0, account, palette));
            let account = account.cloned();
            window.with_id(id.clone(), |window| {
                let (fill, text) = lit(is_on, 0.04, palette, window, cx);
                quiet(id, name.clone(), true, window, cx)
                    .gap(px(5.0))
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(line(palette))
                    .bg(fill)
                    .children(dot)
                    .child(words(name, 11.0, FontWeight::MEDIUM, text))
                    .child(
                        words(count.to_string(), 10.0, FontWeight::MEDIUM, palette.dim())
                            .font_family(mono(cx)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.account.clone_from(&account);
                        cx.notify();
                    }))
                    .into_any_element()
            })
        };
        chips.map(chip).collect()
    }
}

/// The colours of one of several values: its own, and its text's.
fn lit(
    is_on: bool,
    rest: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut gpui::App,
) -> (gpui::Hsla, gpui::Hsla) {
    let fill = palette.fg(if is_on { 0.10 } else { rest });
    let text = if is_on { palette.high() } else { palette.low() };
    (
        faded("fill", fill, QUICK, window, cx),
        faded("text", text, QUICK, window, cx),
    )
}

/// The dot that stands for an account.
fn dot(size: f32, account: &Account, palette: Palette) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .bg(palette.fg(account.tone()))
}

fn conversation(
    of: &Conversation,
    is_on: bool,
    now: i64,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Setup>,
) -> AnyElement {
    let account = &of.account;
    let id = SharedString::from(format!("{} {}", of.id, account.name()));
    let summary = SharedString::from(of.summary.clone());
    let apart = || div().opacity(0.4).child(label("·"));
    let whose = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .text_color(palette.low())
        .child(dot(4.0, account, palette))
        .child(label(account.name().to_owned()));
    let folder = of.folder_name().map(|name| {
        let path = of.folder.clone().unwrap_or_default();
        let name = titled(div().id("folder"), path)
            .flex()
            .min_w_0()
            .max_w(px(180.0))
            .text_color(palette.low())
            .child(label(name.to_owned()).cut());
        [apart().into_any_element(), name.into_any_element()]
    });
    let about = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(10.5))
        .font_family(mono(cx))
        .text_color(palette.dim())
        .child(label(of.age(now)))
        .child(apart())
        .child(whose)
        .children(folder.into_iter().flatten());
    let rail = div()
        .absolute()
        .left(px(5.0))
        .top(px(8.0))
        .bottom(px(8.0))
        .w(px(2.0))
        .rounded(px(1.0))
        .bg(palette.fg(account.tone()));
    let tick = is_on.then(|| div().flex_none().child(icon(Icon::Check, 12.0).stroke(2.4)));
    let picked = of.id.clone();
    row(id, summary.clone(), palette.fg(0.04), window, cx)
        .relative()
        .gap(px(9.0))
        .py(px(8.0))
        .pl(px(14.0))
        .pr(px(10.0))
        .rounded(px(6.0))
        .when(is_on, |row| row.bg(palette.fg(0.07)))
        .child(rail)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(words(summary, 12.5, FontWeight::MEDIUM, palette.high()))
                .child(about),
        )
        .children(tick)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.close(cx);
            if !is_on {
                this.set(|draft| draft.resume(&picked), cx);
            }
        }))
        .into_any_element()
}
