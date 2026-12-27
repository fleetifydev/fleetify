//! Settings → Diagnostics: what support asks for when something goes wrong.

use std::time::Duration;

use chrono::Utc;
use fleetify_desktop::{diagnostics, logging, system};
use gpui::{
    div, prelude::*, px, relative, AnyElement, ClipboardItem, Context, Div, Entity, FontWeight,
    Hsla, SharedString, Stateful, Task, Window,
};
use serde_json::Value;

use super::parts::{line, GREEN, RED};
use crate::assets::Icon;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const WIDTH: f32 = 540.0;
/// How long a copy is confirmed.
const SAID: Duration = Duration::from_millis(1800);

pub struct Diagnostics {
    state: Entity<AppState>,
    is_exporting: bool,
    is_opening: bool,
    is_copied: bool,
    /// How the last of them went.
    outcome: Option<Result<SharedString, SharedString>>,
    uncopied: Task<()>,
}

/// One of the page's big buttons.
struct Action {
    name: &'static str,
    /// What it says meanwhile, or right after.
    shown: &'static str,
    hint: &'static str,
    icon: Icon,
    is_busy: bool,
}

impl Diagnostics {
    pub fn new(state: Entity<AppState>) -> Self {
        Self {
            state,
            is_exporting: false,
            is_opening: false,
            is_copied: false,
            outcome: None,
            uncopied: Task::ready(()),
        }
    }

    /// Asks where to, and saves the logs there.
    fn export(&mut self, cx: &mut Context<Self>) {
        self.outcome = None;
        let Some(logs) = logging::logs_dir() else {
            self.outcome = Some(Err("logging not initialised".into()));
            return cx.notify();
        };
        self.is_exporting = true;
        let name = format!(
            "fleetify-diagnostics-{}.zip",
            Utc::now().format("%Y%m%d-%H%M%S")
        );
        let folder = diagnostics::default_downloads_dir().unwrap_or_else(fleetify_core::user_home);
        let picked = cx.prompt_for_new_path(&folder, Some(&name));
        let runtime = self.state.read(cx).runtime.clone();
        cx.spawn(async move |this, cx| {
            let outcome = match picked.await {
                Ok(Ok(Some(path))) => {
                    let saved = runtime.spawn_blocking({
                        let path = path.clone();
                        move || {
                            let about = diagnostics::build_system_info(VERSION);
                            diagnostics::write_diagnostics_zip(logs, &path, about)
                        }
                    });
                    let saved = saved.await.unwrap_or_else(|why| Err(why.to_string()));
                    Some(saved.map(|bytes| {
                        let path = path.display().to_string();
                        runtime.spawn(system::show_item_in_folder(path.clone()));
                        #[expect(clippy::cast_precision_loss, reason = "shown with two decimals")]
                        let size = bytes as f64 / (1024.0 * 1024.0);
                        format!("Saved diagnostics bundle ({size:.2} MB) — {path}")
                    }))
                }
                // Closed without a pick.
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(why)) => Some(Err(why.to_string())),
            };
            let _ = this.update(cx, |this, cx| {
                this.is_exporting = false;
                this.outcome =
                    outcome.map(|outcome| outcome.map(Into::into).map_err(SharedString::from));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_folder(&mut self, cx: &mut Context<Self>) {
        self.outcome = None;
        self.is_opening = true;
        let runtime = self.state.read(cx).runtime.clone();
        let opened = runtime.spawn_blocking(diagnostics::open_logs_folder);
        cx.spawn(async move |this, cx| {
            let opened = opened.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.is_opening = false;
                if opened["ok"] != true {
                    let why = opened["error"].as_str().unwrap_or("Couldn't open folder.");
                    this.outcome = Some(Err(why.to_owned().into()));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        self.outcome = None;
        let mut about = diagnostics::build_system_info(VERSION);
        about["language"] = sys_locale::get_locale().map_or(Value::Null, Value::from);
        cx.write_to_clipboard(ClipboardItem::new_string(format!("{about:#}")));
        self.is_copied = true;
        self.uncopied = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAID).await;
            let _ = this.update(cx, |this, cx| {
                this.is_copied = false;
                cx.notify();
            });
        });
        cx.notify();
    }
}

fn action(
    action: Action,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Diagnostics>,
) -> Stateful<Div> {
    const RADIUS: f32 = 8.0;
    let (hover, fill) = window.with_id(action.name, |window| {
        let hover = Hover::of("hover", window, cx);
        let is_lit = !action.is_busy && hover.is_on(cx);
        let fill = palette.fg(if is_lit { 0.07 } else { 0.04 });
        let fill = faded("fill", fill, Duration::from_millis(120), window, cx);
        (hover, fill)
    });
    let mark: AnyElement = if action.is_busy {
        loader(14.0, palette.high()).into_any_element()
    } else {
        icon(action.icon, 14.0).into_any_element()
    };
    ringed(
        pressable(action.name, action.shown),
        action.name,
        RADIUS,
        window,
        cx,
    )
    .w_full()
    .gap(px(10.0))
    .py(px(11.0))
    .px(px(13.0))
    .rounded(px(RADIUS))
    .border_1()
    .border_color(line(palette))
    .bg(fill)
    .text_color(palette.high())
    .when(action.is_busy, |button| {
        button.opacity(0.55).cursor_default()
    })
    .on_hover(hover.listen())
    .child(mark)
    .child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(
                div()
                    .flex()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label(action.shown)),
            )
            .child(
                div()
                    .flex()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.low())
                    .child(label(action.hint)),
            ),
    )
}

/// How the last of them went, in its colour.
fn said(outcome: Result<SharedString, SharedString>) -> Div {
    let (text, color, edge) = match outcome {
        Ok(text) => (text, GREEN, 0.25),
        Err(text) => (text, RED, 0.30),
    };
    let color: Hsla = gpui::rgb(color).into();
    div()
        .max_w(px(WIDTH))
        .py(px(9.0))
        .px(px(12.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(color.opacity(edge))
        .bg(color.opacity(0.08))
        .text_size(px(12.5))
        .text_color(color)
        .child(paragraph(text))
}

impl Render for Diagnostics {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let export = Action {
            name: "Export logs",
            shown: if self.is_exporting {
                "Bundling…"
            } else {
                "Export logs"
            },
            hint: "Pick a location and save a .zip of recent logs + system info",
            icon: Icon::FileText,
            is_busy: self.is_exporting,
        };
        let export = action(export, palette, window, cx).when(!self.is_exporting, |button| {
            button.on_click(cx.listener(|this, _, _, cx| this.export(cx)))
        });
        let open = Action {
            name: "Open log folder",
            shown: if self.is_opening {
                "Opening…"
            } else {
                "Open log folder"
            },
            hint: "Reveal the on-disk log directory",
            icon: Icon::FolderOpen,
            is_busy: self.is_opening,
        };
        let open = action(open, palette, window, cx).when(!self.is_opening, |button| {
            button.on_click(cx.listener(|this, _, _, cx| this.open_folder(cx)))
        });
        let (shown, mark) = if self.is_copied {
            ("Copied", Icon::Check)
        } else {
            ("Copy diagnostic info", Icon::Copy)
        };
        let copy = Action {
            name: "Copy diagnostic info",
            shown,
            hint: "Build version + OS + locale on the clipboard",
            icon: mark,
            is_busy: false,
        };
        let copy =
            action(copy, palette, window, cx).on_click(cx.listener(|this, _, _, cx| this.copy(cx)));
        let intro = div()
            .child(
                div()
                    .flex()
                    .mb(px(4.0))
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label("Logs & diagnostics")),
            )
            .child(
                div()
                    .max_w(px(WIDTH))
                    .text_size(px(12.5))
                    .line_height(relative(1.55))
                    .text_color(palette.med())
                    .child(paragraph(
                        "Fleetify keeps the last 30 days of logs locally on your machine — \
                         tokens, API keys, and message bodies are scrubbed before they hit disk. \
                         Export the bundle and share it with support when you run into a bug.",
                    )),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(intro)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .max_w(px(WIDTH))
                    .child(export)
                    .child(open)
                    .child(copy),
            )
            .children(self.outcome.clone().map(said))
    }
}
