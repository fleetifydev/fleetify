//! The file as text, and a Markdown file as its page.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_content::code::{editor_colors, language_of, Stretch};
use fleetify_host::session_files::OpenFile;
use fleetify_viewmodel::workspace::files::FilesSettings;
use gpui::{
    div, prelude::*, px, relative, App, Context, Div, FontStyle, FontWeight, HighlightStyle,
    MouseButton, MouseMoveEvent, Pixels, ShapedLine, SharedString, Stateful, Subscription, Task,
    TextRun, TextStyle, Window,
};
use gpui_base::input::{
    EditorLineNumberRenderer, EditorState, FoldRange, HighlightStyleResolver, InputEdit,
    InputEditorStyle, InputEvent, InputHighlighter, Position, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle, Rope, TabSize, WrappingIndent,
};

use super::{Editor, FilesView};
use crate::assets::{mono, Icon};
use crate::chat::ink::{Ink, Measure};
use crate::chat::markdown::markdown;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::tooltip::titled;

const SIZE: f32 = 12.5;
const LEADING: f32 = 1.7;
/// Over the first line.
const OVER: f32 = 10.0;
/// How long after the last letter the colours are looked for again.
const RECOLORS: Duration = Duration::from_millis(120);

/// The text of a file.
pub struct Written {
    editor: Editor,
    colors: Rc<RefCell<Colors>>,
    /// Which text it has: the file's path, and its version.
    shown: Option<(String, usize)>,
    /// A line to go to once the text is there.
    line: Option<u32>,
    /// How often the user wrote in it.
    typed: usize,
    /// The line under the pointer, near the numbers.
    pub hovered: Option<usize>,
    /// Lights up a line that was gone to.
    flash: Option<(RangeDecorationCollection, Task<()>)>,
    _hears: [Subscription; 2],
}

/// The colours of the text, by where they end.
#[derive(Default)]
struct Colors {
    stretches: Vec<(usize, Stretch)>,
    is_dark: bool,
}

impl Colors {
    /// The text between two places is another, which ends at `new`.
    fn shift(&mut self, start: usize, old: usize, new: usize) {
        for (end, _) in &mut self.stretches {
            if *end >= old {
                *end = *end - old + new;
            } else if *end > start {
                *end = start;
            }
        }
    }
}

fn tab_of(settings: FilesSettings) -> TabSize {
    TabSize {
        tab_size: settings.tab.into(),
        hard_tabs: false,
    }
}

impl Written {
    pub fn new(settings: FilesSettings, window: &mut Window, cx: &mut Context<FilesView>) -> Self {
        let colors: Rc<RefCell<Colors>> = Rc::default();
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .indent_with_tab(true)
                .replaceable(true)
                .line_number(true)
                .tab_size(tab_of(settings))
                .soft_wrap(settings.wraps)
                .wrapping_indent(WrappingIndent::None)
                .indent_guides(false)
                .searchable(false);
            let colors = colors.clone();
            let made = move |_: &str| -> Option<Box<dyn InputHighlighter>> {
                Some(Box::new(Colored(colors.clone())))
            };
            editor.set_highlighter_factory(Rc::new(made), cx);
            editor
        });
        let theme = cx.observe_window_appearance(window, |_, _, cx| cx.notify());
        let writes = cx.subscribe(&editor, |this: &mut FilesView, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.typed(cx);
            }
        });
        Self {
            editor,
            colors,
            shown: None,
            line: None,
            typed: 0,
            hovered: None,
            flash: None,
            _hears: [theme, writes],
        }
    }

    pub fn show(
        &mut self,
        file: &OpenFile,
        settings: FilesSettings,
        window: &mut Window,
        cx: &mut Context<FilesView>,
    ) {
        let Some(text) = &file.text else {
            self.shown = None;
            return;
        };
        let next = (file.path.clone(), file.version);
        if self.shown.as_ref() == Some(&next) {
            return;
        }
        let is_same_file = self.shown.as_ref().is_some_and(|(path, _)| *path == next.0);
        self.shown = Some(next);
        // They end at other places in another text.
        self.colors.borrow_mut().stretches.clear();
        let text = SharedString::from(text.clone());
        self.editor.update(cx, |editor, cx| {
            let (at, top) = (editor.cursor(), editor.scroll_offset());
            editor.set_value(text, window, cx);
            // One that changed on the disk stays where the user is in it.
            if is_same_file {
                editor.set_selected_range(at..at, cx);
                editor.set_scroll_offset(top, cx);
            }
        });
        self.typed += 1;
        self.set(settings, window, cx);
        self.color(palette(window, cx).dark, Duration::ZERO, cx);
        if let Some(line) = self.line.take() {
            self.go_to(line, window, cx);
        }
    }

    pub fn set(&self, settings: FilesSettings, window: &mut Window, cx: &mut Context<FilesView>) {
        self.editor.update(cx, |editor, cx| {
            editor.set_soft_wrap(settings.wraps, window, cx);
            editor.set_tab_size(tab_of(settings), cx);
        });
    }

    /// Shows a line, counted from 1.
    pub fn go_to(&mut self, line: u32, window: &mut Window, cx: &mut Context<FilesView>) {
        if self.shown.is_none() {
            self.line = Some(line);
            return;
        }
        self.editor.update(cx, |editor, cx| {
            let line = line.saturating_sub(1);
            editor.set_cursor_position(Position::new(line, 0), window, cx);
        });
        self.light_up(palette(window, cx), cx);
        // Once it is drawn, to the middle of what shows.
        let editor = self.editor.downgrade();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let middle = window.viewport_size().height / 2.0;
                let _ = editor.update(cx, |editor, cx| {
                    let Some((caret, _)) = editor.cursor_layout() else {
                        return;
                    };
                    let mut to = editor.scroll_offset();
                    to.y -= caret.origin.y - middle;
                    to.y = to.y.min(px(0.0));
                    editor.set_scroll_offset(to, cx);
                });
            });
        });
    }

    /// Lights the caret's line up for a moment.
    fn light_up(&mut self, palette: Palette, cx: &mut Context<FilesView>) {
        const LIT: Duration = Duration::from_millis(1200);
        let color = gpui::rgba(palette.pick(0xffd6_6624, 0xffc4_002e));
        let line = self.editor.update(cx, |editor, cx| {
            let start = editor.cursor();
            let text = editor.value();
            let end = text[start..].find('\n').map_or(text.len(), |at| start + at);
            let line = RangeDecoration::new(start..end)
                .with_style(RangeDecorationStyle::Fill)
                .with_color(color.into());
            editor.create_range_decorations_collection(vec![line], cx)
        });
        let ends = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LIT).await;
            let _ = this.update(cx, |this: &mut FilesView, cx| {
                if let Some((line, _)) = this.written.flash.take() {
                    line.dispose(cx);
                }
            });
        });
        if let Some((before, _)) = self.flash.replace((line, ends)) {
            before.dispose(cx);
        }
    }

    pub fn text(&self, cx: &App) -> SharedString {
        self.editor.read(cx).value()
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Looks for the colours of the text, beside the window's thread.
    fn color(&self, is_dark: bool, wait: Duration, cx: &mut Context<FilesView>) {
        let Some(shown) = self.shown.clone() else {
            return;
        };
        let typed = self.typed;
        let text = self.editor.read(cx).value();
        let language = language_of(&shown.0).to_owned();
        self.colors.borrow_mut().is_dark = is_dark;
        let waits = cx.background_executor().timer(wait);
        let executor = cx.background_executor().clone();
        let found = cx.spawn(async move |this, cx| {
            waits.await;
            // The user can have gone on writing.
            let is_same = this.update(cx, |this, _| this.written.typed == typed);
            if !is_same.unwrap_or(false) {
                return None;
            }
            let found = executor.spawn(async move {
                let colors = editor_colors(&text, &language, is_dark).unwrap_or_default();
                let mut start = 0;
                let mut stretches = Vec::new();
                for (line, own) in text.split('\n').zip(colors) {
                    stretches.extend(own.into_iter().map(|own| (start + own.end, own)));
                    // The end of the line belongs to nothing.
                    start += line.len() + 1;
                }
                stretches
            });
            Some(found.await)
        });
        cx.spawn(async move |this, cx| {
            let Some(found) = found.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let written = &this.written;
                let is_same = written.shown.as_ref() == Some(&shown) && written.typed == typed;
                if is_same && written.colors.borrow().is_dark == is_dark {
                    written.colors.borrow_mut().stretches = found;
                    written.editor.update(cx, |_, cx| cx.notify());
                }
            });
        })
        .detach();
    }

    pub fn element(
        &self,
        _settings: FilesSettings,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<FilesView>,
    ) -> Stateful<Div> {
        if self.colors.borrow().is_dark != palette.dark {
            self.color(palette.dark, Duration::ZERO, cx);
        }
        // As much room under the last line as in today's app.
        let line = SIZE * LEADING;
        let room = f32::from(window.viewport_size().height) * 0.4 / line;
        self.editor.update(cx, |editor, cx| {
            editor.set_scroll_beyond_last_line(Some(room as usize), window, cx);
            editor.set_editor_style(InputEditorStyle {
                foreground: palette.high(),
                muted_foreground: palette.ghost(),
                caret: palette.high(),
                selection: gpui::rgba(palette.pick(0x7aaa_ff42, 0x1d63_d82e)).into(),
                editor_active_line: Some(palette.fg(0.035)),
                editor_gutter_background: Some(hsla(palette.theme.color.surface.card)),
                ..InputEditorStyle::default()
            });
            editor.set_editor_paddings(gpui::Edges {
                top: px(OVER),
                bottom: px(0.0),
                left: px(0.0),
                right: px(16.0),
            });
        });
        let numbers = Numbers {
            color: palette.ghost(),
            active: palette.med(),
        };
        let editor = gpui_base::input::Editor::new(&self.editor);
        let state = self.editor.clone();
        let hovers = move |event: &MouseMoveEvent, cx: &App| {
            // As far as the start of the text.
            const NEAR: f32 = 40.0;
            let editor = state.read(cx);
            let start = editor.text_bounds()?.origin.x;
            let is_near = event.position.x <= start + px(NEAR);
            let hit = editor.hit_test(event.position).filter(|_| is_near)?;
            hit.row
        };
        let add = self.hovered.and_then(|row| self.add_button(row, cx));
        div()
            .id("text")
            .relative()
            .size_full()
            .font_family(mono(cx))
            .text_size(px(SIZE))
            .line_height(relative(LEADING))
            .on_mouse_move(cx.listener(move |this, event, _, cx| {
                let row = hovers(event, cx);
                if this.written.hovered != row {
                    this.written.hovered = row;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, is_over, _, cx| {
                if !is_over && this.written.hovered.take().is_some() {
                    cx.notify();
                }
            }))
            .child(editor.with_line_number_renderer(numbers))
            .children(add)
    }

    /// Puts a line into the message that is being written.
    fn add_button(
        &self,
        row: usize,
        cx: &mut Context<FilesView>,
    ) -> Option<impl IntoElement + use<>> {
        const SIDE: f32 = 18.0;
        let editor = self.editor.read(cx);
        let line = editor.row_bounds(row)?;
        let top = line.origin.y - editor.input_bounds().origin.y;
        let first = f32::from(line.size.height).min(SIZE * LEADING);
        let name = format!("Add line {} to chat", row + 1);
        let add = pressable("Add to chat", name)
            .absolute()
            .left(px(4.0))
            .top(top + px(OVER + (first - SIDE) / 2.0))
            .justify_center()
            .size(px(SIDE))
            .rounded_full()
            .bg(gpui::rgb(0x3b_82_f6))
            .hover(|add| add.bg(gpui::rgb(0x2f_6f_e0)))
            .text_color(gpui::white())
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, _, cx| this.add_to_chat(row, cx)))
            .child(icon(Icon::Plus, 12.0).stroke(2.5));
        Some(titled(add, "Add to chat"))
    }
}

/// The numbers of the lines, smaller than the text.
struct Numbers {
    color: gpui::Hsla,
    active: gpui::Hsla,
}

impl Numbers {
    const SIZE: Pixels = px(11.5);
}

impl EditorLineNumberRenderer for Numbers {
    fn measure_line_numbers(
        &self,
        digits: usize,
        body: &TextStyle,
        window: &Window,
    ) -> (Pixels, Pixels) {
        let system = window.text_system();
        let font = system.resolve_font(&body.font());
        let digit = system.layout_width(font, Self::SIZE, '0');
        // At least four of them, with what is before and after. The arrows that
        // fold are there too.
        (px(18.0) + digit * digits.max(4) as f32, px(12.0))
    }

    fn shape_line_number(
        &self,
        number: usize,
        is_active: bool,
        body: &TextStyle,
        window: &Window,
        _: &App,
    ) -> ShapedLine {
        let text: SharedString = number.to_string().into();
        let run = TextRun {
            len: text.len(),
            font: body.font(),
            color: if is_active { self.active } else { self.color },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(text, Self::SIZE, &[run], None)
    }
}

/// Gives the editor the colours that were found.
struct Colored(Rc<RefCell<Colors>>);

impl InputHighlighter for Colored {
    fn language(&self) -> SharedString {
        "file".into()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        _: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        // They stay on their words until new ones are found.
        if let Some(edit) = edit {
            let mut colors = self.0.borrow_mut();
            colors.shift(edit.start_byte, edit.old_end_byte, edit.new_end_byte);
        }
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let colors = self.0.borrow();
        let first = colors
            .stretches
            .partition_point(|(end, _)| *end <= range.start);
        let mut styles = Vec::new();
        let mut at = range.start;
        for (end, stretch) in &colors.stretches[first..] {
            if at >= range.end {
                break;
            }
            let end = (*end).min(range.end);
            styles.push((at..end, look_of(stretch)));
            at = end;
        }
        if at < range.end {
            styles.push((at..range.end, HighlightStyle::default()));
        }
        styles
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

fn look_of(stretch: &Stretch) -> HighlightStyle {
    HighlightStyle {
        color: Some(gpui::rgb(stretch.color).into()),
        font_weight: stretch.is_bold.then_some(FontWeight::SEMIBOLD),
        font_style: stretch.is_italic.then_some(FontStyle::Italic),
        underline: stretch.is_underlined.then(|| gpui::UnderlineStyle {
            thickness: px(1.0),
            ..gpui::UnderlineStyle::default()
        }),
        ..HighlightStyle::default()
    }
}

impl FilesView {
    /// Names a line in the message that is being written, or all that is selected
    /// around it.
    fn add_to_chat(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(file) = &self.now.file else {
            return;
        };
        let (from, to) = {
            let editor = self.written.editor.read(cx);
            let (text, range) = (editor.value(), editor.selected_range());
            let line = |at: usize| text[..at].matches('\n').count();
            (line(range.start), line(range.end))
        };
        let line = if from < to && (from..=to).contains(&row) {
            format!("{}-{}", from + 1, to + 1)
        } else {
            (row + 1).to_string()
        };
        let words = format!("`{}:{line}`", file.relative);
        let session = self.session.clone();
        self.state.update(cx, |state, cx| {
            state.for_composer = Some((session, words));
            cx.notify();
        });
    }

    /// The user wrote in the file.
    fn typed(&mut self, cx: &mut Context<Self>) {
        self.written.typed += 1;
        let (Some(files), Some((path, _))) = (&self.files, &self.written.shown) else {
            return;
        };
        let text = self.written.text(cx);
        files.edit(path, &text, self.settings.saves_itself);
        let is_dark = self.written.colors.borrow().is_dark;
        self.written.color(is_dark, RECOLORS, cx);
        self.look_again(cx);
    }

    /// A Markdown file as its page.
    pub(super) fn markdown(
        &self,
        file: &OpenFile,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (tree, lies_over) = self.settings.tree(self.width, true);
        let beside = if self.settings.has_tree && !lies_over {
            tree + 1.0
        } else {
            0.0
        };
        let width = (self.width - beside - 48.0).max(80.0);
        let mut ink = Ink::new(
            palette,
            mono(cx),
            self.page.selecting.texts.clone(),
            self.page.kept.clone(),
            self.state.clone(),
            Arc::from(&*self.session),
            width,
        );
        ink.measure = Measure::PAGE;
        let text = SharedString::from(file.text.clone().unwrap_or_default());
        let page = markdown(&text, &ink, window, cx).body;
        let scroll = &self.page.scroll;
        let area = scroll.area("page", window, cx).child(
            div()
                .px(px(24.0))
                .pt(px(20.0))
                .pb(px(36.0))
                .text_color(palette.med())
                .child(page),
        );
        let area = scroll.with_thumb("page", area, palette).size_full();
        self.page
            .selecting
            .in_area(area, |this: &mut Self| &mut this.page.selecting, cx)
    }
}
