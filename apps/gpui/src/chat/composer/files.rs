//! The files that go with a message: how they are read, and their chips over
//! the field.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use fleetify_viewmodel::chat::composer::{is_text, File, MOST_AT_ONCE, MOST_FILES};
use fleetify_viewmodel::chat::Image;
use gpui::{
    div, img, prelude::*, px, ClipboardEntry, Context, Div, ExternalPaths, ImageFormat, ObjectFit,
    PathPromptOptions, SharedString, Stateful, Window,
};

use super::{Composer, Unsent};
use crate::assets::Icon;
use crate::theme::Palette;
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::picture::image;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// A file that was added, with the picture its chip shows.
#[derive(Clone)]
pub struct Added {
    pub file: File,
    picture: Option<Arc<gpui::Image>>,
}

impl Added {
    pub fn new(file: File) -> Self {
        let content = &file.content;
        // Not an SVG: GPUI would read the files that one names.
        let format = ImageFormat::from_mime_type(&content.media_type)
            .filter(|format| *format != ImageFormat::Svg);
        let is_picture = content.preview.is_some();
        let picture = format.filter(|_| is_picture).and_then(|format| {
            let bytes = BASE64_STANDARD.decode(&content.data).ok()?;
            image(format, bytes)
        });
        Self { file, picture }
    }
}

/// What the browser takes a file of this name for.
pub fn media_type(name: &str) -> Option<&'static str> {
    let (_, ending) = name.rsplit_once('.')?;
    Some(match &*ending.to_lowercase() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "csv" => "text/csv",
        "md" | "markdown" => "text/markdown",
        "js" | "mjs" => "text/javascript",
        "xml" => "text/xml",
        "txt" => "text/plain",
        _ => return None,
    })
}

/// A file as it goes with a message. An image keeps what shows it.
fn packed(name: String, media_type: Option<&str>, bytes: Vec<u8>) -> File {
    let content = if is_text(media_type.unwrap_or_default(), &name) {
        Image {
            media_type: media_type.unwrap_or("text/plain").to_owned(),
            data: String::from_utf8_lossy(&bytes).into_owned(),
            preview: None,
            name: Some(name.clone()),
        }
    } else {
        let media_type = media_type.unwrap_or("application/octet-stream");
        let data = BASE64_STANDARD.encode(&bytes);
        let is_image = media_type.starts_with("image/");
        Image {
            preview: is_image.then(|| format!("data:{media_type};base64,{data}")),
            media_type: media_type.to_owned(),
            data,
            name: Some(name.clone()),
        }
    };
    File { name, content }
}

async fn read(path: PathBuf) -> std::io::Result<File> {
    let bytes = tokio::fs::read(&path).await?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let kind = media_type(&name);
    Ok(packed(name.into_owned(), kind, bytes))
}

impl Composer {
    /// Lets the user pick files to add.
    pub(super) fn ask_for_files(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| this.add_paths(&paths, cx));
            }
        })
        .detach();
    }

    pub(super) fn dropped(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        self.add_paths(paths.paths(), cx);
    }

    fn add_paths(&mut self, paths: &[impl AsRef<Path>], cx: &mut Context<Self>) {
        let paths = paths.iter().take(MOST_AT_ONCE);
        let paths: Vec<PathBuf> = paths.map(|path| path.as_ref().to_owned()).collect();
        let runtime = self.state.read(cx).runtime.clone();
        let read = runtime.spawn(async move {
            let mut files = Vec::new();
            for path in paths {
                match read(path).await {
                    Ok(file) => files.push(Added::new(file)),
                    Err(error) => tracing::warn!(%error, "couldn't read a file to attach"),
                }
            }
            files
        });
        cx.spawn(async move |this, cx| {
            let Ok(files) = read.await else { return };
            let _ = this.update(cx, |this, cx| this.add_files(files, cx));
        })
        .detach();
    }

    fn add_files(&mut self, files: Vec<Added>, cx: &mut Context<Self>) {
        self.files.extend(files);
        self.files.truncate(MOST_FILES);
        cx.notify();
    }

    /// Adds the images that are in the clipboard. False when there are none.
    pub(super) fn paste_images(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(clipboard) = cx.read_from_clipboard() else {
            return false;
        };
        let images = clipboard.into_entries().filter_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        });
        let images: Vec<_> = images.take(MOST_AT_ONCE).collect();
        if images.is_empty() {
            return false;
        }
        let packed = cx.background_spawn(async move {
            let packed = images.into_iter().map(|image| {
                let media_type = image.format.mime_type();
                let ending = media_type.rsplit('/').next().unwrap_or("png");
                let name = format!("image.{ending}");
                Added::new(packed(name, Some(media_type), image.bytes))
            });
            packed.collect()
        });
        cx.spawn(async move |this, cx| {
            let packed = packed.await;
            let _ = this.update(cx, |this, cx| this.add_files(packed, cx));
        })
        .detach();
        true
    }

    /// The chips of what goes with the message, and of the one that waits.
    pub(super) fn chips(
        &self,
        width: f32,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.answering.is_some() || (self.files.is_empty() && self.queued.is_none()) {
            return None;
        }
        let files = self.files.iter().enumerate();
        let files: Vec<_> = files
            .map(|(nth, added)| match &added.picture {
                Some(picture) => image_chip(nth, added, picture.clone(), palette, cx),
                None => file_chip(nth, added, palette, cx),
            })
            .collect();
        let queued = self.queued.as_ref();
        let queued = queued.map(|queued| queued_chip(queued, width, palette, cx));
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .pt(px(12.0))
                .px(px(14.0))
                .children(files)
                .children(queued),
        )
    }
}

fn chip(id: impl Into<gpui::ElementId>, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .flex_none()
        .gap(px(6.0))
        .max_w(px(240.0))
        .h(px(26.0))
        .pl(px(8.0))
        .pr(px(5.0))
        .rounded(px(8.0))
        .bg(palette.fg(0.06))
        .text_size(px(12.0))
        .text_color(palette.med())
}

/// The button that takes a chip away.
fn cross(name: impl Into<SharedString>, palette: Palette) -> Stateful<Div> {
    let faded = palette.fg(0.1);
    pressable("remove", name)
        .justify_center()
        .flex_none()
        .size(px(18.0))
        .rounded(px(5.0))
        .text_color(palette.dim())
        .hover(move |cross| cross.bg(faded).text_color(palette.high()))
        .child(icon(Icon::X, 11.0).stroke(2.0))
}

fn file_chip(
    nth: usize,
    added: &Added,
    palette: Palette,
    cx: &mut Context<Composer>,
) -> Stateful<Div> {
    let name = SharedString::from(added.file.name.clone());
    let remove = cross(format!("Remove {name}"), palette)
        .on_click(cx.listener(move |this, _, _, cx| this.remove_file(nth, cx)));
    titled(chip(("file", nth), palette), name.clone())
        .child(
            div()
                .flex_none()
                .text_color(palette.dim())
                .child(icon(Icon::FileText, 13.0).stroke(1.8)),
        )
        .child(div().flex().min_w_0().child(label(name).cut()))
        .child(remove)
}

fn image_chip(
    nth: usize,
    added: &Added,
    picture: Arc<gpui::Image>,
    palette: Palette,
    cx: &mut Context<Composer>,
) -> Stateful<Div> {
    let name = SharedString::from(added.file.name.clone());
    let group = SharedString::from(format!("image {nth}"));
    let remove = pressable("remove", format!("Remove {name}"))
        .absolute()
        .top(px(3.0))
        .right(px(3.0))
        .justify_center()
        .size(px(16.0))
        .rounded(px(5.0))
        .bg(gpui::black().opacity(0.65))
        .text_color(gpui::white())
        .opacity(0.0)
        .group_hover(group.clone(), |cross| cross.opacity(1.0))
        .child(icon(Icon::X, 10.0).stroke(2.2))
        .on_click(cx.listener(move |this, _, _, cx| this.remove_file(nth, cx)));
    titled(div().id(("file", nth)), name)
        .group(group)
        .relative()
        .flex_none()
        .size(px(44.0))
        .rounded(px(9.0))
        .overflow_hidden()
        .bg(palette.fg(0.06))
        .child(
            img(picture)
                .size(px(44.0))
                .rounded(px(9.0))
                .object_fit(ObjectFit::Cover),
        )
        .child(remove)
}

fn queued_chip(
    queued: &Unsent,
    width: f32,
    palette: Palette,
    cx: &mut Context<Composer>,
) -> Stateful<Div> {
    let words = queued.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = if words.is_empty() {
        let count = queued.files.len();
        format!("{count} file{}", if count == 1 { "" } else { "s" })
    } else {
        words
    };
    let title = format!(
        "Queued, sends when this turn ends:\n{}\n\nClick to edit",
        queued.text
    );
    let edit = titled(pressable("edit", "Edit the queued message"), title)
        .min_w_0()
        .text_color(palette.low())
        .hover(|edit| edit.text_color(palette.high()))
        .child(
            div()
                .flex_none()
                .mr(px(6.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(palette.med())
                .child(label("Queued")),
        )
        .child(label(words).cut())
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
            window.prevent_default();
        })
        .on_click(cx.listener(|this, _, window, cx| this.edit_queued(window, cx)));
    let drop = cross("Drop the queued message", palette).on_click(cx.listener(|this, _, _, cx| {
        this.queued = None;
        cx.notify();
    }));
    chip("queued", palette)
        .max_w(px((width - 30.0).min(420.0)))
        .bg(palette.fg(0.045))
        .child(
            div()
                .flex_none()
                .text_color(palette.dim())
                .child(icon(Icon::Clock, 12.0).stroke(2.0)),
        )
        .child(edit)
        .child(drop)
}

impl Composer {
    fn remove_file(&mut self, nth: usize, cx: &mut Context<Self>) {
        if nth < self.files.len() {
            self.files.remove(nth);
            cx.notify();
        }
    }

    fn edit_queued(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(queued) = self.queued.take() else {
            return;
        };
        let text = if self.has_text() {
            format!("{}\n{}", queued.text, self.text)
        } else {
            queued.text
        };
        self.files.splice(0..0, queued.files);
        self.set_text(&text, window, cx);
        self.focus(window, cx);
    }
}
