//! The tree of the folders, or what was searched for in them.

use std::sync::Arc;
use std::time::Duration;

use fleetify_host::session_files::{Files, Found};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::workspace::changes::marks;
use fleetify_viewmodel::workspace::files::{
    glyph_of, relative, FoundRow, Mark, Query, TreeGlyph, TreeKind, TreeRow,
};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, FocusHandle, Focusable as _, FontWeight, Hsla,
    KeyDownEvent, MouseButton, MouseDownEvent, Role, SharedString, Stateful, Window,
};
use gpui_base::input::Escape;
use gpui_base::motion::transition;

use super::{FilesView, TREE_MENU};
use crate::assets::{mono, Icon};
use crate::sidebar::menus::FILES as MANAGER;
use crate::theme::{hsla, Palette};
use crate::ui::button::pressable;
use crate::ui::field::hinted;
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::rich::{rich, Frame, Look, Wrap};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, width_of};
use crate::ui::tooltip::titled;
use crate::workspace::quick_menu::{Entry, Spot};

const ROW: f32 = 28.0;
const LINE: f32 = 24.0;
const NOTHING: f32 = 26.0;
/// How much further in each folder is.
const INDENT: f32 = 12.0;
/// Beside the rows, and under the last.
const BESIDE: f32 = 6.0;
const UNDER: f32 = 12.0;
/// What is drawn over and under what shows.
const BEYOND: f32 = 120.0;
const TURNS: Duration = Duration::from_millis(160);

/// How the tree stands.
pub struct Tree {
    /// Where each row begins, and where the last one ends.
    tops: Vec<f32>,
    /// On the rows, while the keys go through them.
    focus: FocusHandle,
    /// The row that the keys are at, by its path, or its place among those that
    /// were found.
    at: Option<usize>,
    /// The file to bring in sight once its row is there.
    wanted: Option<String>,
    scroll: SmoothScroll,
}

/// The rows that show.
#[derive(Clone)]
enum Rows {
    Tree(Arc<Vec<TreeRow>>),
    Found(Arc<Vec<FoundRow>>),
}

impl Rows {
    fn of(files: &Files) -> Option<Self> {
        match &files.found {
            Found::None => files.rows.clone().map(Self::Tree),
            Found::Rows { rows, .. } => Some(Self::Found(rows.clone())),
            Found::Searching | Found::Nothing(_) => None,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Tree(rows) => rows.len(),
            Self::Found(rows) => rows.len(),
        }
    }

    fn height(&self, nth: usize) -> f32 {
        match self {
            Self::Tree(rows) if rows[nth].kind == TreeKind::Nothing => NOTHING,
            Self::Found(rows) if rows[nth].is_line => LINE,
            Self::Tree(_) | Self::Found(_) => ROW,
        }
    }

    /// How far in a row is, for the keys.
    fn depth(&self, nth: usize) -> u32 {
        match self {
            Self::Tree(rows) => rows[nth].depth,
            Self::Found(rows) => u32::from(rows[nth].is_line),
        }
    }

    fn is_row(&self, nth: usize) -> bool {
        !matches!(self, Self::Tree(rows) if rows[nth].kind == TreeKind::Nothing)
    }
}

impl Tree {
    pub fn new(cx: &mut Context<FilesView>) -> Self {
        Self {
            tops: vec![0.0],
            focus: cx.focus_handle(),
            at: None,
            wanted: None,
            scroll: SmoothScroll::default(),
        }
    }

    pub fn start_over(&mut self) {
        self.at = None;
        self.scroll.reset();
    }

    /// Brings the row of this file in sight, once it is there.
    pub fn look_for(&mut self, path: &str) {
        self.wanted = Some(path.to_owned());
    }

    /// Finds where each row is.
    pub fn lay(&mut self, files: &Files) {
        let mut top = 0.0;
        self.tops = vec![top];
        let Some(rows) = Rows::of(files) else {
            return;
        };
        for nth in 0..rows.len() {
            top += rows.height(nth);
            self.tops.push(top);
        }
        self.at = self.at.filter(|at| *at < rows.len());
        let (Some(wanted), Rows::Tree(rows)) = (&self.wanted, &rows) else {
            return;
        };
        if let Some(nth) = rows.iter().position(|row| row.path == *wanted) {
            self.wanted = None;
            self.at = Some(nth);
            self.reveal(nth);
        }
    }

    fn reveal(&self, nth: usize) {
        let (page, _, above) = self.scroll.place();
        let (page, above) = (f32::from(page), f32::from(above));
        let (top, bottom) = (self.tops[nth], self.tops[nth + 1]);
        if top < above {
            self.scroll.go_to(top);
        } else if page > 0.0 && bottom > above + page {
            self.scroll.go_to(bottom - page);
        }
    }
}

/// The colour of what git says of a file.
fn color_of(mark: Mark, palette: Palette) -> Hsla {
    let color = match mark {
        Mark::Changed => palette.pick(0xe0b367, 0xa8730c),
        Mark::New => palette.pick(0x73c991, 0x2f8a4f),
    };
    gpui::rgb(color).into()
}

fn glyph(name: &str) -> impl IntoElement {
    let (which, stroke) = match glyph_of(name) {
        TreeGlyph::Note => (Icon::StickyNote, 1.6),
        TreeGlyph::Picture => (Icon::FileImage, 1.6),
        TreeGlyph::Code => (Icon::Code, 1.75),
        TreeGlyph::File => (Icon::File, 1.6),
    };
    icon(which, 14.0).stroke(stroke)
}

/// `text` with where `query` is in it.
fn found_in(text: &str, query: &str, color: Hsla, palette: Palette) -> impl IntoElement {
    let plain = Look {
        color: Some(color),
        ..Look::default()
    };
    let mark = Look {
        color: Some(palette.high()),
        framed: Some(Frame {
            background: Hsla::from(gpui::rgb(0x00ff_c440)).opacity(0.28),
            border: None,
            radius: 2.0,
            beside: 1.0,
            above: 0.0,
        }),
        ..Look::default()
    };
    let mut parts: Vec<(SharedString, Look)> = Vec::new();
    let mut rest = 0;
    if let Some((start, end)) = marks(text, query).first().copied() {
        parts.push((text[..start].to_owned().into(), plain.clone()));
        parts.push((text[start..end].to_owned().into(), mark));
        rest = end;
    }
    parts.push((text[rest..].to_owned().into(), plain));
    parts.retain(|(text, _)| !text.is_empty());
    rich(parts).wrap(Wrap::Never)
}

/// The end of a folder's path, as much of it as there is `room` for.
fn end_of(folder: &str, room: f32, window: &Window) -> String {
    let wide = |text: &str| width_of(text, gpui::font(crate::assets::FAMILY), 12.0, window);
    if wide(folder) <= room {
        return folder.to_owned();
    }
    let starts: Vec<_> = folder.char_indices().map(|(at, _)| at).collect();
    let cut = |at: usize| format!("…{}", &folder[at..]);
    let first = starts.partition_point(|at| wide(&cut(*at)) > room);
    starts.get(first).map_or_else(String::new, |at| cut(*at))
}

impl FilesView {
    fn rows(&self) -> Option<Rows> {
        Rows::of(&self.now)
    }

    /// A press on a row, or Return on it.
    fn press(&mut self, nth: usize, cx: &mut Context<Self>) {
        self.tree.at = Some(nth);
        cx.notify();
        let (Some(files), Some(rows)) = (&self.files, self.rows()) else {
            return;
        };
        match rows {
            Rows::Tree(rows) => match rows.get(nth) {
                Some(row) if row.kind == TreeKind::File => files.open(&row.path, None),
                Some(row) if row.kind != TreeKind::Nothing => files.turn(&row.path),
                _ => {}
            },
            Rows::Found(rows) => {
                if let Some(row) = rows.get(nth) {
                    files.open(&row.path, row.line);
                }
            }
        }
    }

    /// The arrows go through the rows, and open and close the folders.
    fn on_tree_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(rows) = self.rows().filter(|rows| rows.len() > 0) else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        let last = rows.len() - 1;
        let at = self.tree.at.unwrap_or(0).min(last);
        let is_open = match &rows {
            Rows::Tree(rows) => match rows[at].kind {
                TreeKind::Folder { is_open } => Some(is_open),
                TreeKind::File | TreeKind::Nothing => None,
            },
            Rows::Found(_) => None,
        };
        let before = || (0..at).rev().find(|nth| rows.is_row(*nth));
        let after = || (at + 1..=last).find(|nth| rows.is_row(*nth));
        let to = match event.keystroke.key.as_str() {
            "down" => after(),
            "up" => before(),
            "home" => Some(0),
            "end" => (0..=last).rev().find(|nth| rows.is_row(*nth)),
            "enter" | "space" => {
                cx.stop_propagation();
                return self.press(at, cx);
            }
            "right" if is_open == Some(false) => {
                cx.stop_propagation();
                return self.press(at, cx);
            }
            "right" => after(),
            "left" if is_open == Some(true) => {
                cx.stop_propagation();
                return self.press(at, cx);
            }
            "left" => {
                let depth = rows.depth(at);
                (0..at).rev().find(|nth| rows.depth(*nth) < depth)
            }
            _ => return,
        };
        cx.stop_propagation();
        if let Some(to) = to {
            self.tree.at = Some(to);
            self.tree.reveal(to);
            cx.notify();
        }
    }

    /// The menu of a row, or that of the folder itself.
    fn row_menu(
        &mut self,
        row: Option<TreeRow>,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut entries = Vec::new();
        let root = self.root().to_owned();
        let path = row
            .as_ref()
            .map_or_else(|| root.clone(), |row| row.path.clone());
        let is_folder = !matches!(&row, Some(row) if row.kind == TreeKind::File);
        if let Some(row) = &row {
            let (name, path) = (
                match row.kind {
                    TreeKind::Folder { is_open: true } => "Collapse",
                    TreeKind::Folder { is_open: false } => "Expand",
                    TreeKind::File | TreeKind::Nothing => "Open",
                },
                path.clone(),
            );
            let open = Self::act(cx, move |this, _, _| {
                let Some(files) = &this.files else {
                    return;
                };
                if is_folder {
                    files.turn(&path);
                } else {
                    files.open(&path, None);
                }
            });
            entries.extend([Entry::new(name, open), Entry::Line]);
        }
        if is_folder {
            for (name, makes_folder) in [("New file…", false), ("New folder…", true)] {
                let folder = path.clone();
                let make = Self::act(cx, move |this, window, cx| {
                    this.ask_to_create(&folder, makes_folder, window, cx);
                });
                entries.push(Entry::new(name, make));
            }
        }
        if let Some(row) = &row {
            let (path, name) = (path.clone(), row.name.clone());
            let rename = Self::act(cx, move |this, window, cx| {
                this.ask_to_rename(&path, &name, window, cx);
            });
            let (path, name) = (row.path.clone(), row.name.clone());
            let delete = Self::act(cx, move |this, window, cx| {
                this.ask_to_delete(&path, &name, is_folder, window, cx);
            });
            entries.extend([Entry::new("Rename…", rename), Entry::new("Delete…", delete)]);
        }
        entries.push(Entry::Line);
        let whole = path.clone();
        let copy = Self::act(cx, move |_, _, cx| Self::copy(&whole, cx));
        entries.push(Entry::new("Copy path", copy));
        if row.is_some() {
            let short = relative(&root, &path);
            let copy = Self::act(cx, move |_, _, cx| Self::copy(&short, cx));
            entries.push(Entry::new("Copy relative path", copy));
        }
        if self.is_here() {
            let show = Self::act(cx, move |this, _, cx| this.reveal(path.clone(), cx));
            entries.push(Entry::new(format!("Show in {MANAGER}"), show));
        }
        self.open_menu(Spot::At(event.position), TREE_MENU, entries, window, cx);
    }

    // ── What it looks like ──

    fn filter(&self, palette: Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let focus = self.filter.read(cx).focus_handle(cx);
        let has_keyboard = focus.is_focused(window);
        let is_filled = !self.filter.read(cx).value().is_empty();
        let clear = is_filled.then(|| {
            let clear = pressable("Clear filter", "Clear filter")
                .flex_none()
                .justify_center()
                .size(px(20.0))
                .rounded(px(5.0))
                .hover(|clear| clear.bg(palette.fg(0.1)).text_color(palette.high()))
                .child(icon(Icon::X, 12.0))
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.filter
                        .update(cx, |filter, cx| filter.set_value("", window, cx));
                }));
            titled(clear, "Clear")
        });
        let edge = has_keyboard.then(|| {
            div()
                .absolute()
                .inset_0()
                .rounded(px(8.0))
                .border_1()
                .border_color(palette.fg(0.16))
        });
        div().px(px(8.0)).pt(px(8.0)).pb(px(6.0)).child(
            div()
                .id("filter")
                .relative()
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(30.0))
                .pl(px(10.0))
                .pr(px(5.0))
                .rounded(px(8.0))
                .bg(palette.fg(if has_keyboard { 0.085 } else { 0.06 }))
                .cursor_text()
                .text_size(px(13.5))
                .text_color(palette.dim())
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    if this.filter.read(cx).value().is_empty() {
                        this.focus.focus(window, cx);
                    } else {
                        this.filter
                            .update(cx, |filter, cx| filter.set_value("", window, cx));
                    }
                }))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let has_rows = this.rows().is_some_and(|rows| rows.len() > 0);
                    if event.keystroke.key == "down" && has_rows {
                        cx.stop_propagation();
                        this.tree.at = Some(0);
                        this.tree.focus.focus(window, cx);
                        cx.notify();
                    }
                }))
                .on_click(move |_, window, cx| focus.focus(window, cx))
                .children(edge)
                .child(icon(Icon::Search, 14.0))
                .child(div().flex_1().min_w_0().child(hinted(
                    &self.filter,
                    palette.dim(),
                    palette,
                    cx,
                )))
                .children(clear),
        )
    }

    /// The tree with the field over it.
    pub(super) fn tree_pane(
        &self,
        width: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let note = |says: &str| {
            div()
                .px(px(12.0))
                .py(px(8.0))
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(SharedString::from(says.to_owned()))
        };
        let rows = self.rows();
        let content = match (&self.now.found, &rows) {
            (Found::Searching, _) => note("Searching…"),
            (Found::Nothing(why), _) => note(why),
            (Found::None, None) => note("Loading…"),
            (Found::None, Some(rows)) if rows.len() == 0 => note("This folder is empty."),
            (Found::None | Found::Rows { .. }, Some(rows)) => {
                self.shown(rows, width, palette, window, cx)
            }
            (Found::Rows { .. }, None) => div(),
        };
        let is_tree = self.now.found == Found::None;
        let area = self
            .tree
            .scroll
            .area("tree", window, cx)
            .role(Role::Tree)
            .child(content);
        let area = self
            .tree
            .scroll
            .with_thumb("tree", area, palette)
            .track_focus(&self.tree.focus)
            .flex_1()
            .min_h_0()
            .group("tree")
            .on_key_down(cx.listener(|this, event, _, cx| this.on_tree_key(event, cx)))
            .when(is_tree, |area| {
                area.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event, window, cx| {
                        this.row_menu(None, event, window, cx);
                    }),
                )
            });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .w(px(width))
            .h_full()
            .bg(hsla(palette.theme.color.surface.card))
            .child(self.filter(palette, window, cx))
            .child(area)
    }

    /// The rows that are in sight.
    fn shown(
        &self,
        rows: &Rows,
        width: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let says = match &self.now.found {
            Found::Rows { says, .. } => says.clone(),
            _ => None,
        };
        let above_rows = if says.is_some() { 25.0 } else { 0.0 };
        let tops = &self.tree.tops;
        let height = tops.last().copied().unwrap_or(0.0);
        let (page, _, above) = self.tree.scroll.place();
        let page = f32::from(page).max(f32::from(window.viewport_size().height));
        let start = f32::from(above) - BEYOND;
        let end = start + page + 2.0 * BEYOND;
        let first = tops.partition_point(|top| *top < start).saturating_sub(1);
        let shown = (first..rows.len()).take_while(|nth| tops[*nth] < end);
        let shown: Vec<_> = shown
            .map(|nth| {
                let row = match rows {
                    Rows::Tree(rows) => self.tree_row(nth, &rows[nth], palette, window, cx),
                    Rows::Found(rows) => {
                        self.found_row(nth, &rows[nth], width, palette, window, cx)
                    }
                };
                div()
                    .absolute()
                    .top(px(above_rows + tops[nth]))
                    .left(px(BESIDE))
                    .w(px(width - 2.0 * BESIDE))
                    .child(row)
            })
            .collect();
        div()
            .relative()
            .w_full()
            .h(px(above_rows + height + UNDER))
            .children(says.map(|says| {
                div()
                    .px(px(16.0))
                    .pt(px(2.0))
                    .text_size(px(11.5))
                    .text_color(palette.dim())
                    .child(label(says))
            }))
            .children(shown)
    }

    /// What every row has.
    fn row(
        &self,
        nth: usize,
        name: &str,
        path: &str,
        is_active: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = crate::theme::palette(window, cx);
        let has_keys = self.tree.focus.is_focused(window)
            && self.tree.at == Some(nth)
            && window.last_input_was_keyboard();
        let ring = has_keys.then(|| {
            div()
                .absolute()
                .inset_0()
                .rounded(px(7.0))
                .border(px(1.5))
                .border_color(palette.fg(0.28))
        });
        let id = SharedString::from(format!("{nth} {path}"));
        // The keys go through them, and Tab past them.
        pressable(id, name.to_owned())
            .tab_stop(false)
            .role(Role::TreeItem)
            .relative()
            .w_full()
            .gap(px(7.0))
            .h(px(ROW))
            .pr(px(10.0))
            .rounded(px(7.0))
            .text_size(px(13.5))
            .text_color(palette.high())
            .when(is_active, |row| row.bg(palette.fg(0.09)))
            .when(!is_active, |row| row.hover(|row| row.bg(palette.fg(0.05))))
            .children(ring)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    this.tree.focus.focus(window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.press(nth, cx)))
    }

    fn tree_row(
        &self,
        nth: usize,
        row: &TreeRow,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let depth = row.depth as f32;
        let guides = (0..row.depth).map(|nth| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(17.0 + nth as f32 * INDENT))
                .w(px(1.0))
                .bg(palette.fg(0.07))
                .group_hover("tree", |guide| guide.bg(palette.fg(0.11)))
        });
        let indent = 10.0 + depth * INDENT;
        let is_open = match row.kind {
            TreeKind::Nothing => {
                return div()
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(NOTHING))
                    .pl(px(indent + 22.0))
                    .text_size(px(12.5))
                    .text_color(palette.ghost())
                    .children(guides)
                    .child(label("Empty"))
                    .into_any_element();
            }
            TreeKind::Folder { is_open } => Some(is_open),
            TreeKind::File => None,
        };
        let lead = match is_open {
            Some(is_open) => {
                let part = if is_open { 1.0 } else { 0.0 };
                let id = SharedString::from(format!("turn {}", row.path));
                let turned = window.with_id(id, |window| {
                    transition("turned", part, over(TURNS, easing::SETTLE), window, cx)
                });
                div()
                    .text_color(palette.dim())
                    .child(icon(Icon::ChevronRight, 13.0).turned(90.0 * turned))
            }
            None => div().text_color(palette.med()).child(glyph(&row.name)),
        };
        let file = self.now.file.as_ref();
        let is_active = is_open.is_none() && file.is_some_and(|file| file.path == row.path);
        let color = row.mark.map(|mark| color_of(mark, palette));
        let mark = row.mark.zip(color).map(|(mark, color)| {
            if is_open.is_some() {
                div()
                    .flex_none()
                    .size(px(6.0))
                    .mx(px(4.0))
                    .rounded_full()
                    .bg(color)
            } else {
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(14.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(label(mark.letter()))
            }
        });
        let menu = row.clone();
        let shown = self
            .row(nth, &row.name, &row.path, is_active, window, cx)
            .when_some(is_open, |row, is_open| row.aria_expanded(is_open))
            .pl(px(indent))
            .children(guides)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(16.0))
                    .child(lead),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(color, gpui::Styled::text_color)
                    .child(label(row.name.clone()).cut()),
            )
            .children(mark)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event, window, cx| {
                    cx.stop_propagation();
                    this.row_menu(Some(menu.clone()), event, window, cx);
                }),
            );
        titled(shown, row.relative.clone()).into_any_element()
    }

    fn found_row(
        &self,
        nth: usize,
        row: &FoundRow,
        width: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = match Query::of(&self.now.query) {
            Query::Name(query) | Query::Text(query) => query,
            Query::None => "",
        };
        let file = self.now.file.as_ref();
        let is_name = row.line.is_none();
        let is_active = is_name && file.is_some_and(|file| file.path == row.path);
        let shown = self.row(nth, &row.text, &row.path, is_active, window, cx);
        if row.is_line {
            let line = row.line.unwrap_or(1).to_string();
            return shown
                .h(px(LINE))
                .pl(px(32.0))
                .font_family(mono(cx))
                .text_size(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_end()
                        .min_w(px(26.0))
                        .text_size(px(11.0))
                        .text_color(palette.ghost())
                        .child(label(line)),
                )
                .child(div().flex_1().min_w_0().overflow_hidden().child(found_in(
                    &row.text,
                    query,
                    palette.med(),
                    palette,
                )))
                .into_any_element();
        }
        let color = row
            .mark
            .map_or(palette.high(), |mark| color_of(mark, palette));
        let marked = if is_name { query } else { "" };
        let count = row.count.map(|count| {
            div()
                .flex()
                .flex_none()
                .justify_center()
                .min_w(px(18.0))
                .h(px(16.0))
                .px(px(5.0))
                .rounded(px(9.0))
                .bg(palette.fg(0.08))
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(palette.med())
                .child(label(count.to_string()))
        });
        let folder = (!row.folder.is_empty()).then(|| {
            div()
                .flex_none()
                .text_size(px(12.0))
                .text_color(palette.dim())
                .child(label(end_of(&row.folder, 0.45 * (width - 22.0), window)))
        });
        let shown = shown
            .pl(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(16.0))
                    .text_color(palette.med())
                    .child(glyph(&row.text)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(found_in(&row.text, marked, color, palette)),
            )
            .children(folder)
            .children(count);
        titled(shown, row.relative.clone()).into_any_element()
    }
}
