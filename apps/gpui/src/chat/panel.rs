//! The details of a session beside its chat. What is in it comes from the view
//! models as rows and their parts; this draws them.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_desktop::system;
use fleetify_host::branches::SessionBranches;
use fleetify_host::details::{Known, SessionDetails};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::details::{
    DetailButton, DetailCall, DetailContext, DetailDeed, DetailEnd, DetailIcon, DetailMark,
    DetailPart, DetailProgram, DetailPull, DetailRow, DetailSection, DetailShare, DetailShareKind,
    DetailTone,
};
use fleetify_viewmodel::workspace::View;
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, Animation,
    AnimationExt as _, AnyElement, ClipboardItem, Context, DismissEvent, Div, Entity,
    Focusable as _, FontWeight, Hsla, Pixels, SharedString, Stateful, Task, Window,
};
use gpui_base::input::Escape;

use super::composer::Composer;
use super::transcript::TranscriptView;
use crate::assets::{mono, Icon, FAMILY};
use crate::settings::Tab;
use crate::state::{open_file, open_page, AppState};
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::body::{BodyField, Look};
use crate::ui::button::pressable;
use crate::ui::collapse::collapse;
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::mark::spinner;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph, written};
use crate::ui::tooltip::titled;
use crate::workspace::quick_menu::{self, placed, At, Entry, QuickMenu, Spot};

pub const WIDTH: f32 = 300.0;
/// Its padding at both sides.
const BESIDE: f32 = 16.0;
/// How wide what is in it is.
const ROOM: f32 = WIDTH - 2.0 * BESIDE - 1.0;
const HEAD: f32 = 44.0;
const DOCKS: Duration = Duration::from_millis(300);
const FLOATS: Duration = Duration::from_millis(160);

/// When what closes has closed for sure.
const CLOSES: Duration = Duration::from_millis(400);

/// How wide its menus are.
const MENU: f32 = 200.0;

/// How the ID of a call starts that is in a list of commands.
const COMMAND: &str = "$ ";

const GREEN: u32 = 0x3f_b9_50;
const RED: u32 = 0xe5_73_5f;
const AMBER: u32 = 0xd2_99_22;

/// How it shows: as a column beside the chat, or as a card over it while
/// something else is open there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    Docked,
    Floating,
}

pub struct DetailsPanel {
    state: Entity<AppState>,
    session: String,
    transcript: Entity<TranscriptView>,
    composer: Entity<Composer>,
    details: Arc<SessionDetails>,
    /// Those that the details were made with.
    branches: Option<Arc<SessionBranches>>,
    sections: Vec<DetailSection>,
    /// The sections, rows and calls that are open.
    open: HashSet<String>,
    /// Those of them that are made: the open ones, and one that still closes. A
    /// session may have thousands of calls.
    made: HashSet<String>,
    /// The lists of calls that show all of them.
    whole: HashSet<String>,
    /// What the calls that are open show.
    parts: HashMap<String, Vec<DetailPart>>,
    /// The user's rules for the session, while they are written.
    rules: Option<Entity<BodyField>>,
    /// The menu that is open, and what it belongs to.
    menu: Option<(String, Entity<QuickMenu>)>,
    scroll: SmoothScroll,
    /// What it was drawn from last: the messages, and whether the agent works.
    seen: (usize, bool, usize),
    _follows: Task<()>,
}

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as i64)
}

impl DetailsPanel {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        transcript: Entity<TranscriptView>,
        composer: Entity<Composer>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&transcript, |this, transcript, cx| {
            let now = Self::look(transcript.read(cx));
            if this.seen != now {
                this.seen = now;
                this.read(cx);
            }
        })
        .detach();
        cx.observe(&state, |this, _, cx| this.read(cx)).detach();
        // How the connectors stand.
        let mcp = state.read(cx).mcp.clone();
        cx.observe(&mcp, |this, _, cx| this.read(cx)).detach();
        mcp.update(cx, |mcp, cx| mcp.read_quietly(cx));
        cx.observe(&composer, |this, composer, cx| {
            let branches = composer.read(cx).session_branches();
            let is_same = match (&this.branches, &branches) {
                (Some(one), Some(other)) => Arc::ptr_eq(one, other),
                (None, None) => true,
                _ => false,
            };
            if !is_same {
                (this.details, this._follows) =
                    Self::follow(&this.state, &this.session, branches.clone(), cx);
                this.branches = branches;
                this.read(cx);
            }
        })
        .detach();
        let branches = composer.read(cx).session_branches();
        let (details, follows) = Self::follow(&state, session, branches.clone(), cx);
        let mut this = Self {
            state,
            session: session.to_owned(),
            transcript,
            composer,
            details,
            branches,
            sections: Vec::new(),
            open: HashSet::new(),
            made: HashSet::new(),
            whole: HashSet::new(),
            parts: HashMap::new(),
            rules: None,
            menu: None,
            scroll: SmoothScroll::default(),
            seen: (0, false, 0),
            _follows: follows,
        };
        this.read(cx);
        this
    }

    fn look(transcript: &TranscriptView) -> (usize, bool, usize) {
        let now = transcript.transcript();
        let messages = Arc::as_ptr(&now.messages) as usize;
        let agents = Arc::as_ptr(&now.subagents) as usize;
        (messages, now.turn.running, agents)
    }

    fn follow(
        state: &Entity<AppState>,
        session: &str,
        branches: Option<Arc<SessionBranches>>,
        cx: &mut Context<Self>,
    ) -> (Arc<SessionDetails>, Task<()>) {
        let own = state.read(cx);
        let details =
            SessionDetails::new(session, branches, own.client.clone(), own.runtime.clone());
        let mut told = details.watch();
        let follows = cx.spawn(async move |this, cx| loop {
            let goes_on = told.changed().await.is_ok();
            let read = |this: &mut Self, cx: &mut Context<Self>| {
                this.read(cx);
                if let Some(why) = this.details.trouble() {
                    tracing::warn!(%why, "couldn't change the details of a session");
                    let chat = this.composer.read(cx).chat().clone();
                    chat.note_error(&why);
                }
            };
            if !goes_on || this.update(cx, read).is_err() {
                return;
            }
        });
        (details, follows)
    }

    /// Makes what shows anew.
    fn read(&mut self, cx: &mut Context<Self>) {
        let sections = {
            let state = self.state.read(cx);
            let Some(session) = state.session(&self.session) else {
                return;
            };
            let nested = state.sessions();
            let nested = nested.filter(|one| one.parent_id.as_deref() == Some(&*self.session));
            let nested: Vec<_> = nested.cloned().collect();
            let now = now();
            let known = state.mcp.read(cx).known();
            let served_at = state.browser.server_at(&self.session);
            self.details.sections(&Known {
                session,
                nested: &nested,
                transcript: self.transcript.read(cx).transcript(),
                context: self.composer.read(cx).context(cx),
                plan: &state.usage().line(session, now),
                connectors: known.is_listed().then(|| known.all()),
                served_at: served_at.as_deref(),
                is_mac: cfg!(target_os = "macos"),
                now,
            })
        };
        let ids: Vec<_> = self.parts.keys().cloned().collect();
        for id in ids {
            self.read_call(&id, cx);
        }
        if self.sections != sections {
            self.sections = sections;
            cx.notify();
        }
    }

    /// Reads what a call opens onto: in a list of commands, whose ID begins with
    /// `$ `, as a terminal has it.
    fn read_call(&mut self, id: &str, cx: &mut Context<Self>) {
        let transcript = self.transcript.read(cx).transcript();
        let parts = match id.strip_prefix(COMMAND) {
            Some(id) => self.details.terminal_of(id, transcript),
            None => self.details.parts_of(id, transcript, now()),
        };
        self.parts.insert(id.to_owned(), parts);
    }

    fn turn(&mut self, key: &str, cx: &mut Context<Self>) {
        let key = key.to_owned();
        if self.open.remove(&key) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CLOSES).await;
                let _ = this.update(cx, |this, cx| {
                    if !this.open.contains(&key) && this.made.remove(&key) {
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.made.insert(key.clone());
            self.open.insert(key);
        }
        cx.notify();
    }

    fn turn_call(&mut self, key: &str, id: &str, cx: &mut Context<Self>) {
        if !self.open.contains(key) {
            self.read_call(id, cx);
        }
        self.turn(key, cx);
    }

    fn run(&mut self, deed: &DetailDeed, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        match deed {
            DetailDeed::OpenFolder { path } => {
                let path = path.clone();
                state.read(cx).runtime.spawn(async move {
                    let opened = system::open_path(path).await;
                    if opened["ok"] != true {
                        tracing::warn!(?opened, "couldn't open a folder");
                    }
                });
            }
            DetailDeed::ShowFile { path } => {
                let path = path.clone();
                state.read(cx).runtime.spawn(async move {
                    let shown = system::show_item_in_folder(path).await;
                    if shown["ok"] != true {
                        tracing::warn!(?shown, "couldn't show a file");
                    }
                });
            }
            DetailDeed::CreatePull => {
                self.composer
                    .update(cx, |composer, cx| composer.ask_pull(cx));
            }
            DetailDeed::RefreshPull => self.details.refresh_pull(),
            DetailDeed::OpenServer { address } => {
                state.read(cx).browser.add_server(&self.session, address);
                Self::show(&state, View::Browser, cx);
            }
            DetailDeed::ManageConnectors => {
                state.update(cx, |state, cx| state.open_settings(Tab::Tools, cx));
            }
            DetailDeed::OpenPage { url } => {
                open_page(url, cx);
            }
            DetailDeed::OpenFile { path } => {
                open_file(&state, &self.session, path, None, window, cx);
            }
            DetailDeed::OpenSession { id } => {
                state.update(cx, |state, cx| state.open_session(id, cx));
            }
            DetailDeed::OpenRun { id } => {
                let session = self.session.clone();
                state.update(cx, |state, cx| state.open_run(&session, id, cx));
            }
            DetailDeed::OpenMemories => Self::show(&state, View::Memories, cx),
            DetailDeed::OpenChanges => Self::show(&state, View::Changes, cx),
            DetailDeed::EditRules => self.edit_rules(window, cx),
            DetailDeed::Copy { text } => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }
        }
    }

    fn show(state: &Entity<AppState>, view: View, cx: &mut Context<Self>) {
        state.update(cx, |state, cx| {
            state.change_workspace(|workspace| workspace.open(view), cx);
        });
    }

    // ── The user's rules for the session ──

    fn edit_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rules.take().is_none() {
            let Some(rules) = self.details.rules() else {
                return;
            };
            const LINE: f32 = 18.75;
            let look = Look {
                frame: |palette, _| {
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(9.0))
                        .bg(hsla(palette.theme.color.surface.float))
                        .shadow(palette.shadows(palette.theme.shadow.float_ring))
                        .text_size(px(12.5))
                        .line_height(px(LINE))
                        .text_color(palette.high())
                },
                hint: Some("Rules for this session only. The agent reads them on its next start."),
                lines: 5,
                line: LINE,
                least: LINE,
            };
            let field = cx.new(|cx| {
                let mut field = BodyField::new(look, window, cx).hinted(|palette| palette.ghost());
                field.write(rules, window, cx);
                field
            });
            field.focus_handle(cx).focus(window, cx);
            self.rules = Some(field);
        }
        cx.notify();
    }

    fn save_rules(&mut self, cx: &mut Context<Self>) {
        if let Some(field) = self.rules.take() {
            self.details.save_rules(&field.read(cx).text(cx));
        }
        cx.notify();
    }

    fn rules(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let field = self.rules.as_ref()?;
        let bar = div()
            .flex()
            .justify_end()
            .gap(px(6.0))
            .mt(px(6.0))
            .child(
                button("cancel", "Cancel", false, palette).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.rules = None;
                        cx.notify();
                    },
                )),
            )
            .child(
                button("save", "Save", true, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.save_rules(cx))),
            );
        let rules = div()
            .mt(px(4.0))
            .mb(px(6.0))
            .ml(px(28.0))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                cx.stop_propagation();
                this.rules = None;
                cx.notify();
            }))
            .child(field.clone())
            .child(bar);
        Some(rules)
    }

    // ── How it is drawn ──

    fn section(
        &self,
        nth: usize,
        section: &DetailSection,
        shows: Shows,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_open = !section.folds || self.open.contains(&section.key);
        let is_first = nth == 0;
        let title = SharedString::from(&section.title);
        let words = div()
            .flex_none()
            .text_size(px(13.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(label(title.clone()));
        let title = if section.folds {
            let key = section.key.clone();
            pressable(SharedString::from(format!("fold {key}")), title)
                .aria_expanded(is_open)
                .gap(px(4.0))
                .child(words)
                .child(chevron(is_open, 14.0, palette.dim()))
                .on_click(cx.listener(move |this, _, _, cx| this.turn(&key, cx)))
                .into_any_element()
        } else {
            words.into_any_element()
        };
        let quiet = |text: String| {
            div()
                .flex_none()
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(label(text).tabular())
        };
        let failed_key = format!("{} failed", section.key);
        let shows_failed = self.open.contains(&failed_key);
        let end = match &section.end {
            DetailEnd::Says { text } => Some(quiet(text.clone())),
            DetailEnd::Failed { text, failed } => {
                let own = failed_key.clone();
                let turns = pressable("failed", failed.clone())
                    .aria_expanded(shows_failed)
                    .text_size(px(12.5))
                    .text_color(rgb(RED))
                    .underline()
                    .child(label(failed.clone()).tabular())
                    .on_click(cx.listener(move |this, _, _, cx| this.turn(&own, cx)));
                let both = div().flex().flex_none().items_center();
                Some(both.child(quiet(text.clone())).child(turns))
            }
            DetailEnd::Meter { percent } if !is_open => {
                let bar = div()
                    .w(px(44.0))
                    .h(px(6.0))
                    .rounded(px(3.0))
                    .overflow_hidden()
                    .bg(palette.fg(0.12))
                    .child(
                        div()
                            .h_full()
                            .w(px(44.0 * (*percent as f32).max(4.0) / 100.0))
                            .rounded(px(3.0))
                            .bg(palette.high()),
                    );
                let both = div().flex().items_center().gap(px(10.0));
                Some(both.child(quiet(format!("{percent}%"))).child(bar))
            }
            _ => None,
        };
        // The column says its first title in the header's line.
        let has_head = !(is_first && shows == Shows::Docked);
        let head = has_head.then(|| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .min_h(px(22.0))
                .mb(px(6.0))
                .child(title)
                .children(end)
        });
        let mut body = div();
        if !section.failed.is_empty() {
            let parts = self.parts(
                &failed_key,
                &section.failed,
                ROOM - 16.0,
                palette,
                window,
                cx,
            );
            let failed = div()
                .mb(px(8.0))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(Hsla::from(rgb(RED)).opacity(0.14))
                .bg(Hsla::from(rgb(RED)).opacity(0.06))
                .child(parts);
            body = body.child(collapse("failed calls", shows_failed, failed, window, cx));
        }
        let whole_key = format!("{} rows", section.key);
        let is_whole = self.whole.contains(&whole_key);
        let first = section.first.map_or(usize::MAX, |first| first as usize);
        let shown = if is_whole { usize::MAX } else { first };
        for row in section.rows.iter().take(shown) {
            body = body.child(self.row(row, palette, window, cx));
            if matches!(row.does, Some(DetailDeed::EditRules)) {
                body = body.children(self.rules(palette, cx));
            }
        }
        if section.rows.len() > first {
            let says = if is_whole { "Show less" } else { "Show more" };
            body = body.child(self.more(whole_key, says.to_owned(), palette, cx));
        }
        if !section.parts.is_empty() {
            let parts = &section.parts;
            body = body.child(self.parts(&section.key, parts, ROOM, palette, window, cx));
        }
        if let Some(context) = &section.context {
            body = body.child(self.context(context, palette, cx));
        }
        if let Some(pull) = &section.pull {
            body = body.child(self.pull(pull, palette, window, cx));
        }
        if let Some(says) = &section.empty {
            let empty = div()
                .flex()
                .items_center()
                .min_h(px(28.0))
                .pl(px(28.0))
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(paragraph(says.clone()).within(px(ROOM - 28.0)));
            body = body.child(empty);
        }
        let body = if section.folds {
            let id = SharedString::from(format!("body {}", section.key));
            collapse(id, is_open, body, window, cx)
        } else {
            body.into_any_element()
        };
        div()
            .py(px(12.0))
            .when(is_first, |first| {
                first.pt(px(if has_head { 8.0 } else { 2.0 }))
            })
            .when(!is_first, |next| {
                next.border_t_1()
                    .border_color(hsla(palette.theme.color.border.subtle))
            })
            .children(head)
            .child(body)
    }

    fn row(
        &self,
        row: &DetailRow,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let opens = !row.parts.is_empty();
        let is_open = opens && self.open.contains(&row.key);
        let sign = sign_of(&row.icon, 15.0, palette);
        let note = row.note.as_ref().map(|note| {
            div()
                .flex()
                .min_w_0()
                .text_color(palette.dim())
                .child(label(format!(" · {note}")).cut())
        });
        let lines = row.lines.map(|lines| {
            let count = |sign: &str, count: u64, color| {
                div()
                    .flex_none()
                    .ml(px(4.0))
                    .text_color(color)
                    .child(label(format!("{sign}{}", grouped(count))).tabular())
            };
            let (plus, minus) = line_colors(palette);
            div()
                .flex()
                .flex_none()
                .child(count("+", lines.plus, plus))
                .child(count("−", lines.minus, minus))
        });
        let end = row.end.as_ref().map(|end| {
            let (size, color) = if row.is_value {
                (13.0, palette.high())
            } else {
                (12.5, palette.dim())
            };
            div()
                .flex_none()
                .text_size(px(size))
                .text_color(color)
                .child(label(end.clone()).tabular())
        });
        let share = row.share.as_ref().map(|share| {
            div()
                .flex_none()
                .text_size(px(11.5))
                .text_color(palette.ghost())
                .child(label(share.clone()).tabular())
        });
        let settings = (row.key == "place").then(|| {
            let state = self.state.clone();
            small_button("settings", "Settings", Icon::Settings, palette).on_click(
                move |_, _, cx| {
                    state.update(cx, |state, cx| state.open_settings(Tab::General, cx));
                },
            )
        });
        let split = self.split(row, palette, window, cx);
        let name = SharedString::from(&row.label);
        let words = div()
            .flex()
            .flex_1()
            .min_w_0()
            .when(row.lines.is_some(), |name| name.text_color(palette.dim()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .max_w_full()
                    .child(label(name.clone()).cut()),
            )
            .children(note)
            .children(lines);
        let key = SharedString::from(format!("row {}", row.key));
        let line = |line: Stateful<Div>| {
            line.flex()
                .items_center()
                .gap(px(10.0))
                .h(px(30.0))
                .mx(px(-6.0))
                .px(px(6.0))
                .rounded(px(7.0))
                .text_size(px(13.5))
                .text_color(palette.high())
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .relative()
                        .w(px(18.0))
                        .text_color(palette.dim())
                        .children(sign)
                        .children(
                            row.mark
                                .map(|mark| dot(mark).absolute().right(px(-1.0)).bottom(px(-3.0))),
                        ),
                )
                .child(words)
                .children(share)
                .children(end)
                .children(settings)
                .children(split)
                .children(opens.then(|| chevron(is_open, 13.0, palette.ghost())))
        };
        let line = if opens {
            let own = row.key.clone();
            line(pressable(key, name))
                .aria_expanded(is_open)
                .hover(|line| line.bg(palette.fg(0.06)))
                .on_click(cx.listener(move |this, _, _, cx| this.turn(&own, cx)))
        } else if let Some(does) = row.does.clone() {
            line(pressable(key, name))
                .hover(|line| line.bg(palette.fg(0.06)))
                .on_click(cx.listener(move |this, _, window, cx| this.run(&does, window, cx)))
        } else {
            line(div().id(key))
        };
        let line = match &row.tip {
            Some(tip) => titled(line, tip.sub.clone()),
            None => line,
        };
        let detail = opens.then(|| {
            let is_made = self.made.contains(&row.key);
            let parts =
                is_made.then(|| self.parts(&row.key, &row.parts, ROOM - 38.0, palette, window, cx));
            let detail = div()
                .mt(px(2.0))
                .mb(px(8.0))
                .ml(px(27.0))
                .pl(px(10.0))
                .border_l_1()
                .border_color(hsla(palette.theme.color.border.subtle))
                .children(parts);
            let id = SharedString::from(format!("parts {}", row.key));
            collapse(id, is_open, detail, window, cx)
        });
        div().child(line).children(detail)
    }

    /// The button of a row, and its menu: one piece of two parts.
    fn split(
        &self,
        row: &DetailRow,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let main = row.button.as_ref()?;
        let does = main.does.clone();
        let ground = palette.fg(0.06);
        let main = pressable("does", main.label.clone())
            .h_full()
            .px(px(10.0))
            .rounded_l(px(8.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .hover(move |main| main.bg(ground))
            .child(label(main.label.clone()))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.run(&does, window, cx);
            }));
        let more = self
            .menu_button(
                &row.key,
                "More",
                Icon::ChevronDown,
                &row.menu,
                palette,
                window,
                cx,
            )
            .h_full()
            .rounded_none()
            .rounded_r(px(8.0))
            .border_l_1()
            .border_color(palette.fg(0.12));
        Some(
            div()
                .flex()
                .flex_none()
                .h(px(28.0))
                .rounded(px(8.0))
                .bg(palette.fg(0.09))
                .child(main)
                .child(more),
        )
    }

    /// A button that opens a menu under it.
    #[expect(
        clippy::too_many_arguments,
        reason = "what it looks like, and what draws it"
    )]
    fn menu_button(
        &self,
        key: &str,
        name: &'static str,
        sign: Icon,
        rows: &[DetailButton],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = SharedString::from(format!("menu {key}"));
        let at = window.use_keyed_state(id, cx, |_, _| At::default());
        let at = at.read(cx).clone();
        let is_open = matches!(&self.menu, Some((of, _)) if of == key);
        let (key, rows, place) = (key.to_owned(), rows.to_vec(), at.clone());
        let button = bare_button(name, name, sign, palette);
        // Its name would be over the menu.
        let button = if is_open {
            button
        } else {
            titled(button, name)
        };
        button
            .relative()
            .aria_expanded(is_open)
            .when(is_open, |button| {
                button.bg(palette.fg(0.08)).text_color(palette.high())
            })
            .child(placed(&at))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.turn_menu(&key, &rows, place.clone(), window, cx);
            }))
    }

    fn turn_menu(
        &mut self,
        key: &str,
        rows: &[DetailButton],
        at: At,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((open, menu)) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            if open == key {
                return;
            }
        }
        let entries = rows.iter().map(|row| {
            let (this, does) = (cx.weak_entity(), row.does.clone());
            Entry::new(row.label.clone(), move |window, cx| {
                let _ = this.update(cx, |this, cx| this.run(&does, window, cx));
            })
        });
        let entries = entries.collect();
        let spot = Spot::Under(at, 4.0);
        let menu = quick_menu::open(&self.state, spot, MENU, entries, window, cx);
        cx.subscribe(&menu, |this, closed, _: &DismissEvent, cx| {
            this.menu.take_if(|(_, menu)| *menu == closed);
            cx.notify();
        })
        .detach();
        self.menu = Some((key.to_owned(), menu));
        cx.notify();
    }

    /// What a row or a call opens onto, `room` wide.
    fn parts(
        &self,
        key: &str,
        parts: &[DetailPart],
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut all = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pt(px(4.0))
            .pb(px(2.0))
            .min_w_0();
        for (nth, part) in parts.iter().enumerate() {
            let part = match part {
                DetailPart::Meta {
                    tool,
                    mark,
                    text,
                    dim,
                } => div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .text_size(px(12.5))
                    .text_color(palette.med())
                    .children(mark.map(dot))
                    .children(tool.clone().map(|tool| logo(tool, 13.0)))
                    .child(label(text.clone()))
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .text_color(palette.dim())
                            .child(label(dim.clone()).cut()),
                    )
                    .into_any_element(),
                DetailPart::Path { path } => div()
                    .font_family(mono(cx))
                    .text_size(px(12.0))
                    .text_color(palette.dim())
                    .child(paragraph(path.clone()).within(px(room)))
                    .into_any_element(),
                DetailPart::Pair { name, value } => div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .min_h(px(22.0))
                    .text_size(px(12.5))
                    .text_color(palette.dim())
                    .child(label(name.clone()))
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.high())
                            .child(label(value.clone()).cut()),
                    )
                    .into_any_element(),
                DetailPart::Caption { text } => div()
                    .mt(px(4.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.dim())
                    .child(label(text.clone()))
                    .into_any_element(),
                DetailPart::Text { text, tone } => self.text(
                    &format!("{key} {nth}"),
                    text,
                    *tone,
                    room,
                    palette,
                    window,
                    cx,
                ),
                DetailPart::Buttons { buttons } => {
                    let buttons = buttons.iter().enumerate();
                    let buttons = buttons.map(|(own, one)| self.deed(key, own, one, palette, cx));
                    let buttons: Vec<_> = buttons.collect();
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .mt(px(2.0))
                        .children(buttons)
                        .into_any_element()
                }
                DetailPart::Chips { names } => {
                    let chips = names.iter().map(|name| {
                        div()
                            .flex()
                            .max_w_full()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(palette.fg(0.06))
                            .text_size(px(11.5))
                            .text_color(palette.med())
                            .child(label(name.clone()).cut())
                    });
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.0))
                        .children(chips)
                        .into_any_element()
                }
                DetailPart::Programs { programs } => {
                    let programs = programs.iter();
                    let programs = programs
                        .map(|one| self.program(key, one, room, palette, window, cx))
                        .collect::<Vec<_>>();
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .ml(px(-6.0))
                        // What a row opens is cut at its edges.
                        .when(room >= ROOM, |all| all.mr(px(-6.0)))
                        .children(programs)
                        .into_any_element()
                }
                DetailPart::Terminal {
                    command,
                    printed,
                    failed,
                } => self.terminal(
                    &format!("{key} {nth}"),
                    (command, printed.as_deref(), *failed),
                    room,
                    palette,
                    window,
                    cx,
                ),
                DetailPart::Calls { calls, first } => self
                    .calls(key, calls, *first as usize, room, palette, window, cx)
                    .into_any_element(),
            };
            all = all.child(part);
        }
        all
    }

    fn deed(
        &self,
        key: &str,
        nth: usize,
        one: &DetailButton,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let does = one.does.clone();
        let id = SharedString::from(format!("deed {key} {nth}"));
        button(id, one.label.clone(), one.is_primary, palette)
            .on_click(cx.listener(move |this, _, window, cx| this.run(&does, window, cx)))
    }

    /// A text that scrolls once it is higher than its place.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        key: &str,
        text: &str,
        tone: DetailTone,
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("text {key}"));
        let scroll = window.use_keyed_state(id.clone(), cx, |_, _| SmoothScroll::default());
        let scroll = scroll.read(cx).clone();
        let red = Hsla::from(rgb(if palette.dark { RED } else { 0xc4_43_2b }));
        let (color, ground) = match tone {
            DetailTone::Given | DetailTone::Prose => (palette.high(), palette.fg(0.05)),
            DetailTone::Answered => (palette.med(), palette.fg(0.05)),
            DetailTone::Error => (red, Hsla::from(rgb(RED)).opacity(0.09)),
        };
        let text = written(text).within(px(room - 20.0));
        scroll
            .area(id, window, cx)
            .max_h(px(220.0))
            .rounded(px(8.0))
            .bg(ground)
            .child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .map(|text| {
                        if tone == DetailTone::Prose {
                            text.text_size(px(12.5))
                        } else {
                            text.font_family(mono(cx)).text_size(px(11.5))
                        }
                    })
                    .line_height(relative(1.5))
                    .text_color(color)
                    .child(text),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn calls(
        &self,
        key: &str,
        calls: &[DetailCall],
        first: usize,
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_whole = self.whole.contains(key);
        let shown = if is_whole { calls.len() } else { first };
        let rows: Vec<_> = calls
            .iter()
            .take(shown)
            .map(|call| self.call(key, call, room, palette, window, cx))
            .collect();
        let more = (calls.len() > first).then(|| {
            let says = if is_whole {
                "Show less".to_owned()
            } else {
                format!("Show all {}", calls.len())
            };
            self.more(key.to_owned(), says, palette, cx)
        });
        div()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    // What folds away is cut at its edges.
                    .ml(px(-6.0))
                    .children(rows),
            )
            .children(more)
    }

    /// Shows all of a list, or its first ones again.
    fn more(&self, key: String, says: String, palette: Palette, cx: &mut Context<Self>) -> Div {
        let more = pressable(SharedString::from(format!("more {key}")), says.clone())
            .mt(px(2.0))
            .ml(px(22.0))
            .px(px(6.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .text_size(px(13.0))
            .text_color(palette.dim())
            .hover(|more| more.text_color(palette.high()))
            .child(label(says))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.whole.remove(&key) {
                    this.whole.insert(key.clone());
                }
                cx.notify();
            }));
        div().flex().child(more)
    }

    /// What was run of one program.
    fn program(
        &self,
        list: &str,
        program: &DetailProgram,
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = format!("{list} program {}", program.name);
        let is_open = self.open.contains(&key);
        let quiet = |text: String, color: Hsla| {
            div()
                .flex_none()
                .text_size(px(11.5))
                .text_color(color)
                .child(label(text).tabular())
        };
        let own = key.clone();
        let head = pressable(SharedString::from(key.clone()), program.name.clone())
            .aria_expanded(is_open)
            .w_full()
            .min_h(px(30.0))
            .px(px(6.0))
            .gap(px(10.0))
            .rounded(px(8.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .when(is_open, |head| head.bg(palette.fg(0.05)))
            .hover(|head| head.bg(palette.fg(0.05)))
            .on_click(cx.listener(move |this, _, _, cx| this.turn(&own, cx)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(18.0))
                    .text_color(palette.dim())
                    .children(Icon::named(&program.icon).map(|sign| icon(sign, 15.0))),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap(px(8.0))
                    .child(label(program.name.clone()))
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(12.0))
                            .text_color(palette.dim())
                            .child(label(program.note.clone()).cut()),
                    ),
            )
            .children(
                program
                    .failed
                    .clone()
                    .map(|says| quiet(says, rgb(RED).into())),
            )
            .when(program.is_running, |head| {
                head.child(
                    div()
                        .flex_none()
                        .size(px(6.0))
                        .rounded_full()
                        .bg(rgb(GREEN)),
                )
            })
            .children(
                program
                    .times
                    .clone()
                    .map(|says| quiet(says, palette.ghost())),
            )
            .child(quiet(program.when.clone(), palette.ghost()));
        let is_made = self.made.contains(&key);
        let calls = program.calls.iter().filter(|_| is_made);
        let lines: Vec<_> = calls
            .map(|call| self.command(&key, call, room - 28.0, palette, window, cx))
            .collect();
        let lines = div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .pb(px(6.0))
            .pl(px(28.0))
            .children(lines);
        let id = SharedString::from(format!("lines {key}"));
        div()
            .child(head)
            .child(collapse(id, is_open, lines, window, cx))
    }

    /// One command of a program.
    fn command(
        &self,
        list: &str,
        call: &DetailCall,
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = format!("{list} call {}", call.id);
        let id = format!("{COMMAND}{}", call.id);
        let is_open = self.open.contains(&key);
        let failed = call.mark == DetailMark::Failed;
        let (own, turned) = (key.clone(), id.clone());
        let line = pressable(SharedString::from(key.clone()), call.text.clone())
            .aria_expanded(is_open)
            .w_full()
            .h(px(26.0))
            .px(px(8.0))
            .gap(px(8.0))
            .rounded(px(7.0))
            .font_family(mono(cx))
            .text_size(px(11.5))
            .text_color(if failed {
                rgb(RED).into()
            } else {
                palette.fg(0.7)
            })
            .when(is_open, |line| line.bg(palette.fg(0.05)))
            .hover(|line| line.bg(palette.fg(0.05)))
            .on_click(cx.listener(move |this, _, _, cx| this.turn_call(&own, &turned, cx)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(call.text.clone()).cut()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(FAMILY)
                    .text_size(px(11.0))
                    .text_color(if failed {
                        rgb(RED).into()
                    } else {
                        palette.ghost()
                    })
                    .child(label(call.when.clone()).tabular()),
            );
        let body = is_open.then(|| self.parts.get(&id)).flatten();
        let body = body.map(|parts| {
            div()
                .mt(px(3.0))
                .mb(px(6.0))
                .child(self.parts(&key, parts, room, palette, window, cx))
        });
        div().child(line).children(body)
    }

    /// A command and what it printed, as a terminal shows them.
    fn terminal(
        &self,
        key: &str,
        (command, printed, failed): (&str, Option<&str>, bool),
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("printed {key}"));
        let scroll = window.use_keyed_state(id.clone(), cx, |_, _| SmoothScroll::default());
        let scroll = scroll.read(cx).clone();
        let inner = px(room - 22.0 - 16.0);
        let sign = rgb(if palette.dark { 0x7e_e7_87 } else { 0x1a_7f_37 });
        let printed = printed.map(|printed| match printed {
            "" => div()
                .pl(px(16.0))
                .text_color(palette.ghost())
                .child(label("No output"))
                .into_any_element(),
            printed => scroll
                .area(id, window, cx)
                .max_h(px(200.0))
                .child(
                    div()
                        .pl(px(16.0))
                        .text_color(if failed {
                            rgb(0xf0_80_6b).into()
                        } else {
                            palette.fg(0.56)
                        })
                        .child(written(printed).within(inner)),
                )
                .into_any_element(),
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(11.0))
            .pt(px(9.0))
            .pb(px(10.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(palette.fg(0.06))
            .bg(if palette.dark {
                gpui::black().opacity(0.28)
            } else {
                palette.fg(0.04)
            })
            .font_family(mono(cx))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .child(
                div()
                    .flex()
                    .items_start()
                    .child(
                        div()
                            .flex_none()
                            .w(px(16.0))
                            .text_color(Hsla::from(sign).opacity(0.8))
                            .child(label("$")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(palette.fg(0.92))
                            .child(written(command).within(inner)),
                    ),
            )
            .children(printed)
            .into_any_element()
    }

    fn call(
        &self,
        list: &str,
        call: &DetailCall,
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = format!("{list} call {}", call.id);
        let is_open = self.open.contains(&key);
        let mark = match call.mark {
            DetailMark::Done => None,
            DetailMark::Failed => Some(rgb(RED)),
            DetailMark::Waiting => Some(rgb(GREEN)),
        };
        let text = if call.is_command {
            div()
                .font_family(mono(cx))
                .text_size(px(11.5))
                .text_color(palette.fg(0.78))
                .child(
                    paragraph(format!("$ {}", call.text))
                        .within(px(room - 70.0))
                        .most(2),
                )
        } else {
            let folder = call.folder.as_ref().map(|folder| format!("  {folder}"));
            let text = format!("{}{}", call.text, folder.unwrap_or_default());
            div()
                .text_size(px(13.0))
                .text_color(palette.fg(0.86))
                .child(paragraph(text).within(px(room - 70.0)).most(2))
        };
        let (own, id) = (key.clone(), call.id.clone());
        let head = pressable(SharedString::from(key.clone()), call.text.clone())
            .aria_expanded(is_open)
            .group("call")
            .w_full()
            .items_start()
            .gap(px(8.0))
            .min_h(px(30.0))
            .py(px(6.0))
            .pr(px(6.0))
            .pl(px(4.0))
            .rounded(px(8.0))
            .when(is_open, |head| head.bg(palette.fg(0.05)))
            .hover(|head| head.bg(palette.fg(0.05)))
            .on_click(cx.listener(move |this, _, _, cx| this.turn_call(&own, &id, cx)))
            .child(
                div()
                    .flex_none()
                    .mt(px(6.0))
                    .ml(px(2.0))
                    .size(px(6.0))
                    .rounded_full()
                    .when_some(mark, gpui::Styled::bg),
            )
            .child(div().flex_1().min_w_0().line_height(px(18.0)).child(text))
            .child(
                div()
                    .flex_none()
                    .line_height(px(18.0))
                    .text_size(px(11.5))
                    .text_color(if call.mark == DetailMark::Failed {
                        rgb(RED).into()
                    } else {
                        palette.ghost()
                    })
                    .child(label(call.when.clone()).tabular()),
            );
        let detail = is_open.then(|| self.parts.get(&call.id)).flatten();
        let detail = detail.map(|parts| {
            div()
                .mt(px(2.0))
                .mb(px(8.0))
                .ml(px(18.0))
                .px(px(10.0))
                .pt(px(6.0))
                .pb(px(8.0))
                .rounded(px(9.0))
                .bg(palette.fg(0.035))
                .child(self.parts(&key, parts, room - 26.0, palette, window, cx))
        });
        div().child(head).children(detail)
    }

    /// How full the context is, and of what.
    fn context(&self, context: &DetailContext, palette: Palette, cx: &mut Context<Self>) -> Div {
        let bar = div()
            .flex()
            .gap(px(2.0))
            .h(px(5.0))
            .mt(px(8.0))
            .mb(px(12.0))
            .rounded(px(3.0))
            .overflow_hidden()
            .bg(palette.fg(0.1));
        let piece = |share: &DetailShare| {
            div()
                .h_full()
                .min_w(px(2.0))
                .w(relative(share.share as f32))
                .bg(share_color(share.kind, palette))
        };
        let buffer = context
            .rest
            .iter()
            .find(|s| s.kind == DetailShareKind::Buffer);
        let bar = bar
            .children(context.parts.iter().map(piece))
            .child(div().flex_1())
            .children(buffer.map(piece));
        let line = |share: &DetailShare| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .h(px(26.0))
                .text_size(px(13.0))
                .text_color(palette.med())
                .child(
                    div()
                        .flex_none()
                        .size(px(10.0))
                        .mx(px(1.0))
                        .rounded(px(3.0))
                        .bg(share_color(share.kind, palette)),
                )
                .child(div().flex_1().child(label(share.name.clone())))
                .child(label(share.tokens.clone()).tabular())
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .w(px(52.0))
                        .text_color(palette.high())
                        .child(label(share.percent.clone()).tabular()),
                )
        };
        let totals = (!context.totals.is_empty()).then(|| {
            let rows = context.totals.iter().map(|total| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(26.0))
                    .pl(px(22.0))
                    .text_size(px(13.0))
                    .text_color(palette.med())
                    .child(label(total.name.clone()))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.high())
                            .child(label(total.value.clone()).tabular()),
                    )
            });
            div()
                .mt(px(10.0))
                .child(
                    div()
                        .pl(px(22.0))
                        .mb(px(2.0))
                        .text_size(px(12.0))
                        .text_color(palette.dim())
                        .child(label("This session")),
                )
                .children(rows)
        });
        let note = "When the context is this full, Fleetify summarizes older messages before the \
                    next turn, so the agent keeps room to work.";
        let compact = button("compact", "Compact now", false, palette)
            .when(!context.can_compact, |button| {
                button.opacity(0.6).cursor_default()
            })
            .when(context.can_compact, |button| {
                button.on_click(cx.listener(|this, _, window, cx| {
                    this.composer
                        .update(cx, |composer, cx| composer.compact(window, cx));
                }))
            });
        div()
            .mt(px(8.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.high())
                            .child(label(context.used.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(palette.dim())
                            .child(label(context.of.clone()).tabular()),
                    ),
            )
            .child(bar)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(13.5))
                    .text_color(palette.high())
                    .child(label("Auto-compact at"))
                    .child(div().font_weight(FontWeight::MEDIUM).child(label("90%"))),
            )
            .child(
                div()
                    .mt(px(4.0))
                    .mb(px(10.0))
                    .text_size(px(12.5))
                    .line_height(relative(1.45))
                    .text_color(palette.dim())
                    .child(paragraph(note).within(px(ROOM))),
            )
            .children(context.parts.iter().map(line))
            .child(div().h(px(10.0)))
            .children(context.rest.iter().map(line))
            .children(totals)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .mt(px(12.0))
                    .text_size(px(12.5))
                    .text_color(palette.dim())
                    .child(label(context.compacted.clone()))
                    .child(compact),
            )
    }

    fn pull(
        &self,
        pull: &DetailPull,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const KEY: &str = "checks";
        let (sign, color) = match (pull.is_merged, pull.is_draft) {
            (true, _) => (Icon::GitMerge, rgb(0xa3_71_f7).into()),
            (_, true) => (Icon::GitPullRequestDraft, palette.dim()),
            _ => (Icon::GitPullRequest, rgb(GREEN).into()),
        };
        let open = pull.url.clone();
        let title = pressable("pull", pull.title.clone())
            .w_full()
            .min_h(px(24.0))
            .min_w_0()
            .text_size(px(13.5))
            .text_color(palette.high())
            .hover(gpui::Styled::underline)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .child(label(pull.title.clone()).cut()),
            )
            .on_click(move |_, _, cx| {
                if let Some(url) = &open {
                    open_page(url, cx);
                }
            });
        let more = self.menu_button(
            "pull",
            "Pull request",
            Icon::Ellipsis,
            &pull.menu,
            palette,
            window,
            cx,
        );
        let title = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(div().flex_1().min_w_0().child(title))
            .child(more);
        let lines = pull.lines.map(|lines| {
            let (plus, minus) = line_colors(palette);
            let count = |sign: &str, count: u64, color| {
                div()
                    .flex_none()
                    .text_color(color)
                    .child(label(format!("{sign}{}", grouped(count))).tabular())
            };
            [count("+", lines.plus, plus), count("−", lines.minus, minus)]
        });
        let line = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .text_size(px(12.5))
            .text_color(palette.med())
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .child(label(pull.place.clone()).cut()),
            )
            .children(lines.into_iter().flatten())
            .child(
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(label(pull.state.clone())),
            )
            .children(pull.mark.map(|mark| {
                div()
                    .flex()
                    .flex_1()
                    .justify_end()
                    .pr(px(9.0))
                    .child(dot(mark))
            }));
        let is_open = self.open.contains(KEY);
        let checks = pull.checks.clone().map(|says| {
            let mark = pull.mark.unwrap_or(DetailMark::Done);
            let sign = if mark == DetailMark::Failed {
                div()
                    .flex_none()
                    .text_color(rgb(RED))
                    .child(icon(Icon::CircleAlert, 13.0))
            } else {
                dot(mark)
            };
            pressable("checks", says.clone())
                .aria_expanded(is_open)
                .gap(px(7.0))
                .mt(px(4.0))
                .py(px(2.0))
                .pr(px(6.0))
                .text_size(px(12.5))
                .text_color(palette.med())
                .hover(|checks| checks.text_color(palette.high()))
                .child(sign)
                .child(label(says))
                .child(chevron(is_open, 13.0, palette.dim()))
                .on_click(cx.listener(|this, _, _, cx| this.turn(KEY, cx)))
        });
        let runs = pull.runs.iter().enumerate().map(|(nth, run)| {
            let url = run.url.clone();
            pressable(("run", nth), run.name.clone())
                .gap(px(9.0))
                .h(px(24.0))
                .px(px(4.0))
                .rounded(px(6.0))
                .text_size(px(12.5))
                .text_color(palette.med())
                .when(url.is_none(), |run| run.cursor_default())
                .when_some(url, |run, url| {
                    run.hover(|run| run.bg(palette.fg(0.06)).text_color(palette.high()))
                        .on_click(move |_, _, cx| {
                            open_page(&url, cx);
                        })
                })
                .child(dot(run.mark))
                .child(div().flex().min_w_0().child(label(run.name.clone()).cut()))
        });
        let runs = div().mt(px(2.0)).children(runs);
        let runs = collapse("runs", is_open, runs, window, cx);
        let ready = pull.ready.clone().map(|says| {
            let details = self.details.clone();
            div().flex().mt(px(6.0)).child(
                button("ready", says, false, palette).on_click(move |_, _, _| details.mark_ready()),
            )
        });
        div()
            .flex()
            .gap(px(10.0))
            .mt(px(6.0))
            .mx(px(-6.0))
            .px(px(6.0))
            .py(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(18.0))
                    .h(px(24.0))
                    .text_color(color)
                    .child(icon(sign, 15.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(title)
                    .child(line)
                    .children(checks.map(|checks| div().flex().child(checks)))
                    .child(runs)
                    .children(ready),
            )
    }

    /// The panel, `high` at the most when it floats.
    pub fn draw(
        &self,
        shows: Shows,
        high: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = palette(window, cx);
        let color = &palette.theme.color;
        let sections = self.sections.clone();
        let sections: Vec<_> = sections
            .iter()
            .enumerate()
            .map(|(nth, section)| self.section(nth, section, shows, palette, window, cx))
            .collect();
        let area = self.scroll.area("details", window, cx).child(
            div()
                .w_full()
                .px(px(BESIDE))
                .map(|list| match shows {
                    Shows::Docked => list.pt(px(HEAD)).pb(px(24.0)),
                    Shows::Floating => list.pt(px(6.0)).pb(px(14.0)),
                })
                .children(sections),
        );
        match shows {
            Shows::Docked => {
                let card = hsla(color.surface.card);
                // The header lies over this, and its title over that.
                let head = div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .child(div().h(px(HEAD)).bg(card))
                    .child(div().h(px(8.0)).bg(linear_gradient(
                        180.0,
                        linear_color_stop(card, 0.0),
                        linear_color_stop(card.opacity(0.0), 1.0),
                    )));
                self.scroll
                    .with_thumb("details", area.size_full(), palette)
                    .occlude()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(WIDTH))
                    .border_l_1()
                    .border_color(hsla(color.border.subtle))
                    .bg(card)
                    .child(head)
                    .with_animation(
                        "docks",
                        Animation::new(DOCKS).with_easing(curve(easing::SNAP)),
                        |panel, come| panel.opacity(come).right(px(-16.0 * (1.0 - come))),
                    )
                    .into_any_element()
            }
            Shows::Floating => {
                let shadow = cast(gpui::black().opacity(0.55), [0.0, 18.0], 44.0, -14.0);
                let mut shadows = palette.shadows(palette.theme.shadow.float_ring);
                shadows.push(shadow);
                div()
                    .occlude()
                    .absolute()
                    .right(px(10.0))
                    .w(px(WIDTH))
                    .rounded(px(14.0))
                    .bg(hsla(color.surface.float))
                    .shadow(shadows)
                    .child(area.max_h(high))
                    .with_animation(
                        "floats",
                        Animation::new(FLOATS).with_easing(curve(easing::SETTLE)),
                        |panel, come| panel.opacity(come).top(px(46.0 + 3.0 * (1.0 - come))),
                    )
                    .into_any_element()
            }
        }
    }
}

/// The title of the column, which is in the header's line.
pub fn title(palette: Palette) -> Div {
    div()
        .absolute()
        .top_0()
        .right_0()
        .flex()
        .items_center()
        .w(px(WIDTH))
        .h(px(HEAD))
        .px(px(BESIDE))
        .border_l_1()
        .border_color(hsla(palette.theme.color.border.subtle))
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .child(label("Environment"))
}

/// `1234567` as `1,234,567`.
fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut grouped = String::new();
    for (nth, digit) in digits.chars().enumerate() {
        if nth > 0 && (digits.len() - nth).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

fn line_colors(palette: Palette) -> (Hsla, Hsla) {
    let (plus, minus) = if palette.dark {
        (GREEN, RED)
    } else {
        (0x1a_7f_37, 0xcf_22_2e)
    };
    (rgb(plus).into(), rgb(minus).into())
}

fn share_color(kind: DetailShareKind, palette: Palette) -> Hsla {
    match kind {
        DetailShareKind::Messages => rgb(0x4c_8d_ff).into(),
        DetailShareKind::System => rgb(0xe0_80_3a).into(),
        DetailShareKind::Buffer => palette.fg(0.28),
        DetailShareKind::Free => palette.fg(0.1),
    }
}

fn dot(mark: DetailMark) -> Div {
    let color = match mark {
        DetailMark::Done => GREEN,
        DetailMark::Failed => RED,
        DetailMark::Waiting => AMBER,
    };
    div()
        .flex_none()
        .size(px(7.0))
        .rounded_full()
        .bg(rgb(color))
}

fn chevron(is_open: bool, size: f32, color: Hsla) -> Div {
    let sign = if is_open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    div().flex_none().text_color(color).child(icon(sign, size))
}

fn button(
    id: impl Into<gpui::ElementId>,
    says: impl Into<SharedString>,
    is_primary: bool,
    palette: Palette,
) -> Stateful<Div> {
    let says = says.into();
    let (ground, color) = if is_primary {
        (palette.high(), hsla(palette.theme.color.surface.card))
    } else {
        (palette.fg(0.08), palette.high())
    };
    pressable(id, says.clone())
        .flex_none()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .bg(ground)
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .when(!is_primary, |button| {
            button.hover(|b| b.bg(palette.fg(0.13)))
        })
        .child(label(says))
}

fn small_button(
    id: &'static str,
    name: &'static str,
    sign: Icon,
    palette: Palette,
) -> Stateful<Div> {
    titled(bare_button(id, name, sign, palette), name)
}

fn bare_button(
    id: &'static str,
    name: &'static str,
    sign: Icon,
    palette: Palette,
) -> Stateful<Div> {
    pressable(id, name)
        .flex_none()
        .justify_center()
        .size(px(26.0))
        .rounded(px(7.0))
        .text_color(palette.dim())
        .hover(|button| button.bg(palette.fg(0.08)).text_color(palette.high()))
        .child(icon(sign, 15.0))
}

/// The icon of a row, or what stands for whom it is of.
pub(super) fn sign_of(of: &DetailIcon, size: f32, palette: Palette) -> Option<AnyElement> {
    match of {
        DetailIcon::Named { name } => {
            Icon::named(name).map(|sign| icon(sign, size).into_any_element())
        }
        DetailIcon::Agent { tool } => Some(logo(tool.clone(), size).into_any_element()),
        DetailIcon::Brand { name, color } => Some(
            div()
                .text_color(color.map_or(palette.med(), |color| rgb(color).into()))
                .child(logo(format!("brand/{name}"), size))
                .into_any_element(),
        ),
        DetailIcon::Letter { letter, color } => Some(
            div()
                .text_size(px(size - 1.0))
                .line_height(relative(1.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color.map_or(palette.med(), |color| rgb(color).into()))
                .child(label(letter.clone()))
                .into_any_element(),
        ),
        DetailIcon::Spinner => Some(spinner(13.0, 1.7, palette.med()).into_any_element()),
    }
}
