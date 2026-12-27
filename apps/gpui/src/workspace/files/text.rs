//! The file as text, and a Markdown file as its page.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use fleetify_content::code::{editor_colors, language_of, Stretch};
use fleetify_host::session_files::OpenFile;
use fleetify_viewmodel::workspace::files::FilesSettings;
use gpui::{
    div, prelude::*, px, relative, App, Context, Div, FontStyle, FontWeight, HighlightStyle,
    Pixels, ShapedLine, SharedString, Subscription, TextRun, TextStyle, Window,
};
use gpui_base::input::{
    EditorLineNumberRenderer, EditorState, FoldRange, HighlightStyleResolver, InputEdit,
    InputEditorStyle, InputHighlighter, Position, Rope, TabSize, WrappingIndent,
};

use super::{Editor, FilesView};
use crate::assets::mono;
use crate::chat::ink::{Ink, Measure};
use crate::chat::markdown::markdown;
use crate::theme::{hsla, palette, Palette};

const SIZE: f32 = 12.5;
const LEADING: f32 = 1.7;

/// The text of a file.
pub struct Written {
    editor: Editor,
    colors: Rc<RefCell<Colors>>,
    /// Which text it has: the file's path, and its version.
    shown: Option<(String, usize)>,
    /// A line to go to once the text is there.
    line: Option<u32>,
    _theme: Subscription,
}

/// The colours of the text, by where they end.
#[derive(Default)]
struct Colors {
    stretches: Vec<(usize, Stretch)>,
    is_dark: bool,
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
                .line_number(true)
                .tab_size(tab_of(settings))
                .soft_wrap(settings.wraps)
                .wrapping_indent(WrappingIndent::None)
                .indent_guides(false)
                .searchable(false);
            editor.set_readonly(true, cx);
            let colors = colors.clone();
            let made = move |_: &str| -> Option<Box<dyn InputHighlighter>> {
                Some(Box::new(Colored(colors.clone())))
            };
            editor.set_highlighter_factory(Rc::new(made), cx);
            editor
        });
        let theme = cx.observe_window_appearance(window, |_, _, cx| cx.notify());
        Self {
            editor,
            colors,
            shown: None,
            line: None,
            _theme: theme,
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
        self.set(settings, window, cx);
        self.color(palette(window, cx).dark, cx);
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

    /// Looks for the colours of the text, beside the window's thread.
    fn color(&self, is_dark: bool, cx: &mut Context<FilesView>) {
        let Some(shown) = self.shown.clone() else {
            return;
        };
        let text = self.editor.read(cx).value();
        let language = language_of(&shown.0).to_owned();
        self.colors.borrow_mut().is_dark = is_dark;
        let found = cx.background_executor().spawn(async move {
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
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                let written = &this.written;
                let is_same = written.shown.as_ref() == Some(&shown);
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
    ) -> Div {
        if self.colors.borrow().is_dark != palette.dark {
            self.color(palette.dark, cx);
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
                top: px(10.0),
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
        div()
            .size_full()
            .font_family(mono(cx))
            .text_size(px(SIZE))
            .line_height(relative(LEADING))
            .child(editor.with_line_number_renderer(numbers))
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
        _: Option<InputEdit>,
        _: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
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
