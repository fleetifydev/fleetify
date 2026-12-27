//! The dialog that sends feedback (`feedback-modal.tsx`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use fleetify_desktop::feedback::{send_feedback, AttachmentBody, FeedbackBody};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::composer::media_type;
use fleetify_viewmodel::feedback::{trouble, About, LARGEST_PICTURE, MOST_PICTURES};
use gpui::{
    div, img, prelude::*, px, relative, rgb, Animation, AnimationExt as _, App, Context,
    DismissEvent, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, Image,
    ImageFormat, MouseButton, ObjectFit, PathPromptOptions, Role, SharedString, Stateful, Toggled,
    Window,
};
use gpui_base::input::{Enter, Escape, InputState};

use crate::assets::Icon;
use crate::overlays::tell;
use crate::plugins::kit::{button, ground, words, Skin, TURNS};
use crate::settings::parts::{small_text, strong_line, Tone, Tones, RED};
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, curve, palette, Palette};
use crate::ui::body::{BodyField, Look, Written};
use crate::ui::button::faded;
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::mark::turning;
use crate::ui::picture::image;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const WIDTH: f32 = 460.0;
const PADDING: f32 = 20.0;
const RADIUS: f32 = 16.0;
const COMES: Duration = Duration::from_millis(180);
const FADES: Duration = Duration::from_millis(120);
const AT_ONCE: Duration = Duration::from_millis(1);
/// How long the thanks stay.
const THANKS: Duration = Duration::from_millis(1600);
const GREEN: u32 = 0x0022_c55e;
const SIZE: f32 = 13.0;
const LEADING: f32 = 1.6;
const NO_PICTURE: &str = "Only pictures of up to 5 MB can go with it.";

/// A picture that goes with it.
struct Picture {
    name: String,
    data_url: String,
    shown: Option<Arc<Image>>,
}

impl Picture {
    /// Lets go of what GPUI made of it.
    fn forget(self, cx: &mut App) {
        if let Some(shown) = self.shown {
            shown.release_asset(cx);
        }
    }
}

enum Stands {
    Written,
    Sending,
    Failed(SharedString),
    Sent,
}

pub struct Feedback {
    state: Entity<AppState>,
    about: About,
    body: Entity<BodyField>,
    email: Entity<InputState>,
    pictures: Vec<Picture>,
    stands: Stands,
    /// The keyboard's place once there is nothing left to write.
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for Feedback {}

impl Focusable for Feedback {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.stands {
            Stands::Sent => self.focus.clone(),
            _ => self.body.focus_handle(cx),
        }
    }
}

/// Opens it over the window.
pub fn open(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let dialog = cx.new(|cx| Feedback::new(state.clone(), window, cx));
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |over, cx| over.open_dialog(&dialog, window, cx));
}

/// Reads a picture. None if it isn't one that can be sent.
async fn read(path: PathBuf) -> Option<Picture> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let kind = media_type(&name).filter(|kind| kind.starts_with("image/"))?;
    let about = tokio::fs::metadata(&path).await.ok()?;
    if !about.is_file() || about.len() > LARGEST_PICTURE {
        return None;
    }
    let bytes = tokio::fs::read(&path).await.ok()?;
    let data_url = format!("data:{kind};base64,{}", BASE64_STANDARD.encode(&bytes));
    // Not an SVG: GPUI would read the files that one names.
    let format = ImageFormat::from_mime_type(kind).filter(|format| *format != ImageFormat::Svg);
    Some(Picture {
        name,
        data_url,
        shown: format.and_then(|format| image(format, bytes)),
    })
}

impl Feedback {
    fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let about = About::Other;
        let look = Look {
            frame: |palette, _| {
                div()
                    // It ends on half a pixel.
                    .pt(px(10.0))
                    .pb(px(9.0))
                    .px(px(12.0))
                    .text_size(px(SIZE))
                    .line_height(relative(LEADING))
                    .text_color(palette.high())
            },
            hint: Some(about.asks()),
            lines: 5,
            line: SIZE * LEADING,
            least: 88.0,
        };
        let body = cx.new(|cx| BodyField::new(look, window, cx));
        cx.subscribe(&body, |_, _, _: &Written, cx| cx.notify())
            .detach();
        let email = field("Email (optional)", window, cx);
        let known = state.read(cx).account.email.clone().unwrap_or_default();
        email.update(cx, |email, cx| email.set_value(known, window, cx));
        cx.on_release(|this, cx| {
            for picture in this.pictures.drain(..) {
                picture.forget(cx);
            }
        })
        .detach();
        Self {
            state,
            about,
            body,
            email,
            pictures: Vec::new(),
            stands: Stands::Written,
            focus: cx.focus_handle(),
        }
    }

    fn can_send(&self, cx: &App) -> bool {
        let is_written = !self.body.read(cx).text(cx).trim().is_empty();
        is_written && matches!(self.stands, Stands::Written | Stands::Failed(_))
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let email = self.email.read(cx).value().trim().to_owned();
        let pictures = self.pictures.iter().map(|picture| AttachmentBody {
            name: Some(picture.name.clone()),
            data_url: Some(picture.data_url.clone()),
        });
        let feedback = FeedbackBody {
            comment: self.about.comment(&self.body.read(cx).text(cx)),
            email: Some(email).filter(|email| !email.is_empty()),
            attachments: Some(pictures.collect()),
        };
        self.stands = Stands::Sending;
        cx.notify();
        let state = self.state.read(cx);
        let overlays = state.overlays.clone();
        let sent = state.runtime.spawn(send_feedback(feedback));
        cx.spawn_in(window, async move |this, cx| {
            let why = match sent.await {
                Ok(answer) => trouble(&answer),
                Err(error) => Some(error.to_string()),
            };
            let Some(this) = this.upgrade() else {
                // It was closed meanwhile.
                if let Some(why) = why {
                    tell(&overlays, "Couldn't send your feedback", why, cx);
                }
                return;
            };
            let is_sent = why.is_none();
            let _ = this.update_in(cx, |this, window, cx| {
                this.stands = match why {
                    Some(why) => Stands::Failed(why.into()),
                    None => Stands::Sent,
                };
                if is_sent {
                    this.focus.focus(window, cx);
                }
                cx.notify();
            });
            if is_sent {
                cx.background_executor().timer(THANKS).await;
                this.update(cx, |_, cx| cx.emit(DismissEvent));
            }
        })
        .detach();
    }

    /// Puts these with it, as far as there is room.
    fn attach_all(&mut self, pictures: Vec<Picture>, cx: &mut Context<Self>) {
        let room = MOST_PICTURES.saturating_sub(self.pictures.len());
        for picture in pictures.into_iter().take(room) {
            // The same one may be there twice, or in a chat.
            if let Some(shown) = &picture.shown {
                shown.claim_asset(cx);
            }
            self.pictures.push(picture);
        }
    }

    fn ask_for_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        let state = self.state.read(cx);
        let (runtime, overlays) = (state.runtime.clone(), state.overlays.clone());
        cx.spawn_in(window, async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(error)) => {
                    let why = error.to_string();
                    return tell(&overlays, "Couldn't pick a picture", why, cx);
                }
                Ok(Ok(None)) | Err(_) => return,
            };
            let read = runtime.spawn(async move {
                let mut pictures = Vec::new();
                let mut is_whole = true;
                for path in paths {
                    if pictures.len() == MOST_PICTURES {
                        break;
                    }
                    match read(path).await {
                        Some(picture) => pictures.push(picture),
                        None => is_whole = false,
                    }
                }
                (pictures, is_whole)
            });
            let Ok((pictures, is_whole)) = read.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.attach_all(pictures, cx);
                if matches!(this.stands, Stands::Written | Stands::Failed(_)) {
                    this.stands = if is_whole {
                        Stands::Written
                    } else {
                        Stands::Failed(NO_PICTURE.into())
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A press beside it doesn't throw away what is in it.
    fn pressed_beside(&mut self, cx: &mut Context<Self>) {
        let is_empty = self.body.read(cx).text(cx).trim().is_empty() && self.pictures.is_empty();
        if is_empty || matches!(self.stands, Stands::Sent) {
            cx.emit(DismissEvent);
        }
    }

    // ── How it is drawn ──

    fn head(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let tone = |text, fill| Tone {
            text,
            fill,
            edge: gpui::transparent_black(),
        };
        let skin = Skin {
            tones: Tones {
                rest: tone(palette.dim(), palette.srf().opacity(0.0)),
                hovered: tone(palette.med(), palette.srf()),
            },
            radius: 6.0,
            has_border: false,
            fades: AT_ONCE,
        };
        let close = titled(button("Close", skin, true, window, cx), "Close (Esc)")
            .size(px(26.0))
            .mt(px(-2.0))
            .child(icon(Icon::X, 13.0))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let title = div()
            .h(px(23.0))
            .text_size(px(15.0))
            .line_height(relative(1.5))
            .font_weight(FontWeight::BOLD)
            .text_color(palette.high())
            .child(label("Share feedback").spacing(-0.025));
        let more = div()
            .mt(px(2.0))
            .text_size(px(12.0))
            .line_height(relative(1.5))
            .text_color(palette.dim())
            .child(label("Help us make Fleetify better."));
        div()
            .flex()
            .items_start()
            .pt(px(PADDING))
            .px(px(PADDING))
            .child(div().flex_1().child(title).child(more))
            .child(close)
    }

    fn choices(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let chips: Vec<_> = About::ALL
            .into_iter()
            .map(|about| {
                let is_on = about == self.about;
                let tone = if is_on {
                    Tone {
                        text: palette.high(),
                        fill: palette.srf(),
                        edge: strong_line(palette),
                    }
                } else {
                    Tone {
                        text: palette.dim(),
                        fill: palette.srf().opacity(0.0),
                        edge: edge(palette),
                    }
                };
                let skin = Skin {
                    tones: Tones::steady(tone),
                    radius: 15.0,
                    has_border: true,
                    fades: FADES,
                };
                let chip = button(about.name(), skin, true, window, cx)
                    .role(Role::RadioButton)
                    .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
                    .py(px(5.0))
                    .px(px(12.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.about = about;
                        let body = this.body.clone();
                        body.update(cx, |body, cx| body.ask(about.asks(), cx));
                        cx.notify();
                    }));
                words(chip, about.name(), 12.0, FontWeight::MEDIUM)
            })
            .collect();
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .pt(px(16.0))
            .px(px(PADDING))
            .children(chips)
    }

    /// The edge of a field, which is stronger while it has the keyboard.
    fn faded_edge(
        id: &'static str,
        focus: &FocusHandle,
        palette: Palette,
        window: &mut Window,
        cx: &mut App,
    ) -> Hsla {
        let edge = if focus.is_focused(window) {
            strong_line(palette)
        } else {
            edge(palette)
        };
        faded(id, edge, FADES, window, cx)
    }

    fn fields(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let focus = self.body.focus_handle(cx);
        let body = div()
            .rounded(px(9.0))
            .border_1()
            .border_color(Self::faded_edge("body", &focus, palette, window, cx))
            .bg(palette.srf())
            .child(self.body.clone());
        let focus = self.email.focus_handle(cx);
        let email = div()
            .flex_1()
            .min_w_0()
            .py(px(7.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(Self::faded_edge("email", &focus, palette, window, cx))
            .bg(palette.srf())
            .text_size(px(12.5))
            .text_color(palette.high())
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // The room around the words is the field's too.
                if !focus.is_focused(window) {
                    focus.focus(window, cx);
                }
            })
            .child(hinted(
                &self.email,
                palette.high().opacity(0.5),
                palette,
                cx,
            ));
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(email)
            .child(self.attach(palette, window, cx));
        let trouble = match &self.stands {
            Stands::Failed(why) => Some(wrong(why.clone())),
            _ => None,
        };
        let pictures = (!self.pictures.is_empty()).then(|| self.pictures(palette, window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .pt(px(14.0))
            .px(px(PADDING))
            .child(body)
            .child(row)
            .children(pictures)
            .children(trouble)
    }

    fn attach(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = self.pictures.len();
        let has_room = count < MOST_PICTURES;
        let tone = |text, fill| Tone {
            text,
            fill,
            edge: edge(palette),
        };
        let lit = tone(palette.high(), palette.srf());
        let skin = Skin {
            tones: Tones {
                rest: if count > 0 {
                    lit
                } else {
                    tone(palette.dim(), palette.srf().opacity(0.0))
                },
                hovered: lit,
            },
            radius: 7.0,
            has_border: true,
            fades: FADES,
        };
        let badge = (count > 0).then(|| {
            div()
                .absolute()
                .top(px(-3.0))
                .right(px(-3.0))
                .flex()
                .items_center()
                .justify_center()
                .size(px(14.0))
                .rounded_full()
                .bg(palette.high())
                .text_color(ground(palette))
                .text_size(px(8.5))
                .font_weight(FontWeight::BOLD)
                .child(label(count.to_string()))
        });
        let button = button("Attach image", skin, has_room, window, cx);
        let button = titled(button, "Attach image (PNG/JPEG, max 5 MB)")
            .size(px(32.0))
            .when(has_room, |button| {
                button.on_click(cx.listener(|this, _, window, cx| {
                    this.ask_for_pictures(window, cx);
                }))
            })
            .child(icon(Icon::Paperclip, 13.0));
        // GPUI draws a border over what is in it.
        div()
            .relative()
            .flex_none()
            .when(!has_room, |around| around.opacity(0.4))
            .child(button)
            .children(badge)
    }

    fn pictures(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ACROSS: f32 = 52.0;
        let skin = Skin::still(gpui::black().opacity(0.65), Some(gpui::white()), None, 8.0);
        let pictures = self.pictures.iter().enumerate().map(|(nth, picture)| {
            let name = SharedString::from(&picture.name);
            let shown = match &picture.shown {
                Some(shown) => img(shown.clone())
                    .size_full()
                    .rounded(px(5.0))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => div()
                    .flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .text_color(palette.dim())
                    .child(icon(Icon::Picture, 16.0))
                    .into_any_element(),
            };
            let remove = window.with_id(("picture", nth), |window| {
                button(format!("Remove {name}"), skin, true, window, cx)
            });
            let remove = remove
                .size(px(16.0))
                .child(icon(Icon::X, 8.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if nth < this.pictures.len() {
                        this.pictures.remove(nth).forget(cx);
                        cx.notify();
                    }
                }));
            let remove = div()
                .id(("remove", nth))
                .absolute()
                .top(px(2.0))
                .right(px(2.0))
                .child(remove);
            div()
                .id(("picture", nth))
                .role(Role::Image)
                .aria_label(name)
                .relative()
                .size(px(ACROSS))
                .rounded(px(6.0))
                .border_1()
                .border_color(edge(palette))
                .child(shown)
                .child(remove)
        });
        let pictures: Vec<_> = pictures.collect();
        div().flex().flex_wrap().gap(px(6.0)).children(pictures)
    }

    fn foot(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const KEYS: &str = if cfg!(target_os = "macos") {
            "⌘↵ to send"
        } else {
            "Ctrl+Enter to send"
        };
        let clear = gpui::transparent_black();
        let tone = |text, edge| Tone {
            text,
            fill: clear,
            edge,
        };
        let skin = Skin {
            tones: Tones {
                rest: tone(palette.med(), edge(palette)),
                hovered: tone(palette.high(), strong_line(palette)),
            },
            radius: 7.0,
            has_border: true,
            fades: AT_ONCE,
        };
        let cancel = button("Cancel", skin, true, window, cx)
            .py(px(6.0))
            .px(px(13.0))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .child(label("Cancel").spacing(-0.01))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let can_send = self.can_send(cx);
        let (fill, text) = if can_send {
            (palette.high(), ground(palette))
        } else {
            (palette.srf(), palette.ghost())
        };
        let skin = Skin {
            tones: Tones::steady(Tone {
                text,
                fill,
                edge: clear,
            }),
            radius: 7.0,
            has_border: false,
            fades: FADES,
        };
        let is_sending = matches!(self.stands, Stands::Sending);
        let mark = is_sending.then(|| turning(Icon::LoaderCircle, 12.0, text, TURNS));
        let send = button("Send Feedback", skin, can_send, window, cx)
            .gap(px(6.0))
            .py(px(7.0))
            .px(px(15.0))
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .children(mark)
            .child(label("Send Feedback").spacing(-0.01))
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pt(px(14.0))
            .pb(px(18.0))
            .px(px(PADDING))
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.0))
                    .text_color(palette.ghost())
                    .child(label(KEYS).spacing(-0.01)),
            )
            .child(cancel)
            .child(send)
    }
}

/// `--c-brd` as the sidebar has it, from which the dialog is opened.
fn edge(palette: Palette) -> Hsla {
    palette.fg(if palette.dark { 0.1 } else { 0.11 })
}

/// Why it didn't go.
fn wrong(why: SharedString) -> Div {
    let red: Hsla = rgb(RED).into();
    div()
        .flex()
        .items_start()
        .gap(px(8.0))
        .py(px(8.0))
        .px(px(11.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(red.opacity(0.35))
        .bg(red.opacity(0.08))
        .text_color(red)
        .child(
            div()
                .flex_none()
                .mt(px(1.0))
                .child(icon(Icon::CircleAlert, 12.0)),
        )
        .child(
            small_text(why, red)
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .line_height(relative(1.45)),
        )
}

fn thanks(palette: Palette) -> Div {
    let green: Hsla = rgb(GREEN).into();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.0))
        .py(px(40.0))
        .px(px(32.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(44.0))
                .rounded_full()
                .bg(green.opacity(0.12))
                .text_color(green)
                .child(icon(Icon::Check, 20.0)),
        )
        .child(
            div()
                .text_size(px(15.0))
                .line_height(relative(1.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(label("Thanks for your feedback!").spacing(-0.02)),
        )
        .child(
            div()
                .text_size(px(12.5))
                .line_height(relative(1.55))
                .text_color(palette.dim())
                .child(label("It helps us build something you'll love.")),
        )
}

fn panel(width: f32, palette: Palette) -> Stateful<Div> {
    let shadow = cast(gpui::black().opacity(0.45), [0.0, 24.0], 64.0, 0.0);
    div()
        .id("feedback")
        .role(Role::Dialog)
        .aria_label("Share feedback")
        .occlude()
        .relative()
        .flex()
        .flex_col()
        .w(px(width))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(edge(palette))
        .bg(ground(palette))
        .shadow(vec![shadow])
        // A press on it isn't one on what is around it.
        .on_click(|_, _, cx| cx.stop_propagation())
}

impl Render for Feedback {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let is_sent = matches!(self.stands, Stands::Sent);
        let panel = if is_sent {
            panel(360.0, palette).child(thanks(palette))
        } else {
            let room = f32::from(window.viewport_size().width) - 32.0;
            panel(room.min(WIDTH), palette)
                .child(self.head(palette, window, cx))
                .child(self.choices(palette, window, cx))
                .child(self.fields(palette, window, cx))
                .child(self.foot(palette, window, cx))
        };
        let comes = Animation::new(COMES).with_easing(curve(easing::EASE));
        // The thanks come in as the dialog did.
        let panel = panel.with_animation(("comes", usize::from(is_sent)), comes, |panel, time| {
            panel.opacity(time).top(px(3.0 * (1.0 - time)))
        });
        div()
            .id("scrim")
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.5))
            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                if enter.secondary {
                    cx.stop_propagation();
                    this.send(window, cx);
                }
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(DismissEvent);
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .on_click(cx.listener(|this, _, _, cx| this.pressed_beside(cx)))
            .child(panel)
    }
}
