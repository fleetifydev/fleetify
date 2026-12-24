//! The cards in a chat: what an agent made, the pages it read, and what it
//! waits for the user to do.

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use fleetify_client::protocol::Artifact;
use fleetify_content::links::{link_target, LinkTarget};
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::{size as sizes, weight};
use fleetify_viewmodel::chat::{Block, CliLogin, Page, PageKind};
use gpui::{
    div, img, prelude::*, px, relative, rgb, AnyElement, App, ClipboardItem, Div, Entity,
    FontWeight, Hsla, SharedString, Stateful, Subscription, Window,
};
use gpui_base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_base::motion::transition;

use crate::assets::Icon;
use crate::chat::ink::{stacked, whole, Flow, Ink, GLIDE};
use crate::chat::markdown::markdown;
use crate::chat::notices::notice;
use crate::state::AppState;
use crate::theme::hsla;
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const SEMIBOLD: FontWeight = FontWeight(weight::SEMIBOLD as f32);
/// The corners of what fills a card up to its line: the card doesn't cut it.
const INNER: f32 = 9.0;

/// The card of a block that has one.
pub fn card(block: &Block, ink: &Ink, window: &mut Window, cx: &mut App) -> Option<Flow> {
    match block {
        Block::Citations { items } => pages(items, ink, window, cx),
        Block::Artifact(made) => Some(artifact(made, ink, window, cx)),
        Block::AuthRequired {
            provider,
            url,
            opened_in_browser,
            session_id,
            signed_in,
        } => {
            let asked = SignIn {
                provider: if provider == "antigravity" {
                    "Antigravity"
                } else {
                    provider
                },
                url,
                in_browser: *opened_in_browser,
                takes_code: session_id.is_some(),
            };
            Some(if *signed_in {
                signed_in_to(asked.provider, ink)
            } else {
                sign_in(&asked, ink, window, cx)
            })
        }
        Block::CliLogin(login) => cli_login(login, ink),
        Block::ResourceCard { card_kind, data } => notice(card_kind, data, ink, window, cx),
        Block::RemoteRefusal(refusal) if !refusal.ready => {
            Some(plain_card(&refusal.message, None, ink))
        }
        _ => None,
    }
}

/// The pages an answer rests on (`citation-card.tsx`).
fn pages(items: &[Page], ink: &Ink, window: &mut Window, cx: &mut App) -> Option<Flow> {
    if items.is_empty() {
        return None;
    }
    let mut section = |title: &'static str, kind: PageKind| {
        let items: Vec<_> = items.iter().filter(|page| page.kind == kind).collect();
        if items.is_empty() {
            return None;
        }
        let dim = ink.palette.dim();
        let head = div()
            .mb(px(4.0))
            .flex()
            .gap(px(6.0))
            .text_size(px(sizes::S10_5))
            .text_color(dim)
            .child(
                div()
                    .font_weight(SEMIBOLD)
                    .child(label(title.to_uppercase()).spacing(0.05)),
            )
            .child(label(items.len().to_string()).spacing(0.05));
        let rows: Vec<_> = items
            .into_iter()
            .map(|page| page_row(page, ink, window, cx))
            .collect();
        let rows = div().flex().flex_col().gap(px(4.0)).children(rows);
        Some(Flow::new(6.0, 0.0, div().w_full().child(head).child(rows)))
    };
    let sources = section("Sources", PageKind::SearchResult);
    let citations = section("Citations", PageKind::Citation);
    let sections = sources.into_iter().chain(citations).collect();
    let all = stacked(sections, ink.palette.scale);
    Some(Flow::new(all.top.max(8.0), all.bottom, all.body))
}

fn page_row(page: &Page, ink: &Ink, window: &mut Window, cx: &mut App) -> AnyElement {
    let palette = ink.palette;
    let id = ink.id("page");
    window.with_id(id.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let washed = if hover.is_on(cx) { 1.0 } else { 0.0 };
        let quick = over(Duration::from_millis(120), easing::EASE);
        let washed = transition("washed", washed, quick, window, cx);
        let host = host_of(&page.url);
        let title = page.title.as_deref().filter(|title| !title.is_empty());
        let date = page.date.as_deref().filter(|date| !date.is_empty());
        let snippet = page.snippet.as_deref().filter(|text| !text.is_empty());
        let words = div()
            .flex_1()
            .min_w_0()
            .children(title.map(|title| {
                div()
                    .flex()
                    .text_size(px(sizes::S12))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(title.to_owned()).cut())
            }))
            .child(
                div()
                    .mt(px(1.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(sizes::S11))
                    .text_color(palette.low())
                    .child(div().flex().min_w_0().child(label(host.clone()).cut()))
                    .children(date.map(|date| {
                        div()
                            .flex_none()
                            .text_color(palette.dim())
                            .child(label(format!("· {date}")))
                    })),
            )
            .children(snippet.map(|snippet| {
                div()
                    .mt(px(4.0))
                    .text_size(px(sizes::S11_5))
                    .line_height(relative(1.4))
                    .text_color(palette.low())
                    .line_clamp(2)
                    .child(SharedString::from(snippet.to_owned()))
            }));
        let url = page.url.clone();
        Ink::held(pressable(id, title.unwrap_or(&host).to_owned()))
            .w_full()
            .items_start()
            .gap(px(9.0))
            .px(px(9.0))
            .py(px(7.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(ink.line())
            .bg(palette.srf().opacity(washed))
            .on_hover(hover.listen())
            .child(
                div()
                    .flex_none()
                    .mt(px(1.0))
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(palette.dim())
                    .child(icon(Icon::Globe, 14.0)),
            )
            .child(words)
            .child(
                div()
                    .flex_none()
                    .mt(px(2.0))
                    .text_color(palette.dim())
                    .child(icon(Icon::Link, 12.0)),
            )
            .on_click(move |_, _, cx| open_page(&url, cx))
            .into_any_element()
    })
}

/// Opens a page on the web. The address is not the user's own: another scheme
/// could start a program.
fn open_page(url: &str, cx: &mut App) {
    if let LinkTarget::External(url) = link_target(url) {
        cx.open_url(&url);
    }
}

fn host_of(url: &str) -> String {
    let after = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = after.split(['/', '?', '#']).next().unwrap_or(after);
    let host = host.rsplit('@').next().unwrap_or(host);
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

/// Something an agent made (`ArtifactCard`).
fn artifact(made: &Artifact, ink: &Ink, window: &mut Window, cx: &mut App) -> Flow {
    let palette = ink.palette;
    let blue = Hsla::from(rgb(0x60_a5_fa));
    let kind = &*made.artifact_type;
    let (shown, in_mono) = match kind {
        "code" => (Icon::CodeXml, true),
        "data" => (Icon::ChartNoAxesColumn, true),
        "report" => (Icon::BookOpen, false),
        "image" => (Icon::Picture, false),
        _ => (Icon::FileText, false),
    };
    let tag = |text: String, spacing: f32| {
        div()
            .flex_none()
            .rounded(px(4.0))
            .border_1()
            .child(label(text).spacing(spacing))
    };
    let name = div()
        .flex()
        .flex_1()
        .min_w_0()
        .text_size(px(sizes::S12_5))
        .font_weight(SEMIBOLD)
        .when(in_mono, |name| name.font_family(ink.mono.clone()))
        .child(label(made.name.clone()).cut());
    let mut head = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(9.0))
        .rounded_t(px(INNER))
        .border_b_1()
        .border_color(ink.line())
        .bg(hsla(palette.theme.color.surface.active))
        .child(div().text_color(blue.opacity(0.8)).child(icon(shown, 13.0)))
        .child(name)
        .child(
            tag(kind.to_uppercase(), 0.08)
                .px(px(6.0))
                .py(px(1.0))
                .text_size(px(sizes::S10))
                .font_weight(SEMIBOLD)
                .text_color(blue.opacity(0.8))
                .bg(blue.opacity(0.1))
                .border_color(blue.opacity(0.18)),
        );
    if let Some(language) = made.language.clone().filter(|_| kind == "code") {
        head = head.child(
            tag(language, 0.0)
                .px(px(5.0))
                .py(px(1.0))
                .text_size(px(sizes::S10))
                .font_family(ink.mono.clone())
                .text_color(palette.dim())
                .bg(palette.srf())
                .border_color(ink.line()),
        );
    }
    if let Some(bytes) = made.size_bytes {
        head = head.child(
            div()
                .flex_none()
                .text_size(px(sizes::S10_5))
                .text_color(palette.ghost())
                .child(label(size_of(bytes))),
        );
    }
    if kind != "file" {
        head = head.child(copy_file(made, ink, window, cx));
    }
    head = head.child(save_file(made, ink));
    let inside = ink.narrower(2.0 + 32.0);
    let by = made.agent_name.clone().filter(|name| !name.is_empty());
    let end = if by.is_none() { INNER } else { 0.0 };
    let body = match kind {
        "code" => Some(long_code(made, end, ink, window, cx)),
        "report" => {
            let text = markdown(&made.content.clone().into(), &inside, window, cx);
            Some(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .child(whole(vec![text], 0.0, palette.scale))
                    .into_any_element(),
            )
        }
        "data" => Some(first_rows(made, end, ink)),
        "image" => ink.kept.picture(&made.content).map(|picture| {
            div()
                .px(px(16.0))
                .py(px(12.0))
                .child(img(picture).max_w_full().rounded(px(6.0)))
                .into_any_element()
        }),
        _ => None,
    };
    let by = by.map(|name| {
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(12.0))
            .py(px(5.0))
            .border_t_1()
            .border_color(ink.line())
            .text_size(px(sizes::S10_5))
            .text_color(palette.ghost())
            .child(label("from"))
            .child(
                div()
                    .text_color(palette.dim())
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(name)),
            )
    });
    let card = framed(ink).child(head).children(body).children(by);
    Flow::new(8.0, 14.0, card)
}

fn framed(ink: &Ink) -> Div {
    div()
        .w_full()
        .rounded(px(10.0))
        .border_1()
        .border_color(ink.line())
        .bg(ink.palette.srf())
        .overflow_hidden()
}

fn size_of(bytes: u64) -> String {
    let count = bytes as f64;
    if bytes >= 1 << 20 {
        format!("{:.1} MB", count / 1_048_576.0)
    } else if bytes >= 1 << 10 {
        format!("{:.1} KB", count / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// A button in the head of what an agent made.
fn head_button(title: &'static str, shown: Icon, says: &'static str, ink: &Ink) -> Stateful<Div> {
    let palette = ink.palette;
    Ink::held(pressable(ink.id(title), title))
        .flex_none()
        .gap(px(3.0))
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(ink.line())
        .bg(palette.srf())
        .text_size(px(sizes::S11))
        .text_color(palette.dim())
        .hover(|button| button.text_color(palette.med()))
        .child(icon(shown, 10.0))
        .child(label(says))
}

fn copy_file(made: &Artifact, ink: &Ink, window: &mut Window, cx: &mut App) -> AnyElement {
    const STAYS: Duration = Duration::from_millis(1800);
    let title = "Copy content";
    let copied = window.use_keyed_state(ink.id("file copied"), cx, |_, _| false);
    let (shown, says) = if *copied.read(cx) {
        (Icon::Check, "Copied")
    } else {
        (Icon::Copy, "Copy")
    };
    let content = made.content.clone();
    let button = head_button(title, shown, says, ink).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(content.clone()));
        copied.write(cx, true);
        let copied = copied.downgrade();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(STAYS).await;
            let _ = copied.update(cx, |copied, cx| {
                *copied = false;
                cx.notify();
            });
        })
        .detach();
    });
    titled(button, title).into_any_element()
}

/// Saves what was made where the user says.
fn save_file(made: &Artifact, ink: &Ink) -> AnyElement {
    let (name, content) = (made.name.clone(), made.content.clone());
    let button = head_button("Download", Icon::Download, "Save", ink).on_click(move |_, _, cx| {
        let folder = std::env::home_dir().unwrap_or_default();
        let asked = cx.prompt_for_new_path(&folder, Some(&name));
        let content = content.clone();
        cx.spawn(async move |cx| {
            let Ok(Ok(Some(path))) = asked.await else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(&path, content) });
            if let Err(error) = written.await {
                tracing::warn!(%error, "couldn't save an artifact");
            }
        })
        .detach();
    });
    titled(button, "Download").into_any_element()
}

/// Code of which the first lines show until it is unfolded. `end` rounds its
/// lower corners.
fn long_code(
    made: &Artifact,
    end: f32,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    const SHOWN: f32 = 200.0;
    let palette = ink.palette;
    let key = SharedString::from(format!("artifact {}", made.artifact_id));
    let is_open = ink.kept.is_open(&key);
    let lines = made.content.split('\n').count();
    let is_long = lines > 8;
    let look = crate::ui::rich::Look {
        color: Some(palette.high()),
        ..Default::default()
    };
    let text = ink
        .text(vec![(made.content.clone().into(), look)], true)
        .wrap(crate::ui::rich::Wrap::Never);
    let code = div()
        .px(px(16.0))
        .py(px(14.0))
        .when(!is_long, |code| code.rounded_b(px(end)))
        .bg(hsla(palette.theme.color.surface.code))
        .text_size(px(sizes::S12))
        .line_height(relative(1.7))
        .font_family(ink.mono.clone())
        .child(super::markdown::wide(ink, text));
    let turned = transition(
        "artifact turn",
        if is_open { 270.0 } else { 90.0 },
        over(Duration::from_millis(220), GLIDE),
        window,
        cx,
    );
    let (kept, view) = (ink.kept.clone(), window.current_view());
    let more = is_long.then(|| {
        let says = if is_open {
            "Collapse".to_owned()
        } else {
            format!("Expand · {lines} lines")
        };
        Ink::held(pressable(ink.id("unfold"), says.clone()))
            .w_full()
            .justify_center()
            .gap(px(5.0))
            .px(px(16.0))
            .py(px(5.0))
            .rounded_b(px(end))
            .bg(palette.srf())
            .text_size(px(sizes::S11))
            .text_color(palette.dim())
            .hover(|row| {
                row.text_color(palette.med())
                    .bg(hsla(palette.theme.color.surface.active))
            })
            .child(icon(Icon::ChevronRight, 10.0).turned(turned))
            .child(label(says).spacing(-0.005))
            .on_click(move |_, _, cx| {
                kept.turn(key.clone());
                cx.notify(view);
            })
    });
    div()
        .child(
            div()
                .overflow_hidden()
                .when(!is_open, |code| code.max_h(px(SHOWN)))
                .child(code),
        )
        .children(more)
        .into_any_element()
}

/// The first ten rows of a table's file.
fn first_rows(made: &Artifact, end: f32, ink: &Ink) -> AnyElement {
    const SHOWN: usize = 10;
    let palette = ink.palette;
    let rows: Vec<_> = made.content.split('\n').collect();
    let shown = rows[..rows.len().min(SHOWN)].join("\n");
    let more = rows.len().saturating_sub(SHOWN);
    let text = ink
        .plain(shown, palette.med())
        .wrap(crate::ui::rich::Wrap::Never);
    div()
        .px(px(16.0))
        .py(px(12.0))
        .rounded_b(px(end))
        .bg(hsla(palette.theme.color.surface.code))
        .text_size(px(sizes::S11_5))
        .line_height(relative(1.65))
        .font_family(ink.mono.clone())
        .child(super::markdown::wide(ink, text))
        .when(more > 0, |rows| {
            rows.child(
                div()
                    .mt(px(4.0))
                    .text_color(palette.ghost())
                    .child(label(format!("… {more} more rows"))),
            )
        })
        .into_any_element()
}

/// What an agent asks to be signed in to.
struct SignIn<'a> {
    provider: &'a str,
    url: &'a str,
    in_browser: bool,
    takes_code: bool,
}

fn signed_in_to(provider: &str, ink: &Ink) -> Flow {
    let line = div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .text_size(px(sizes::S13))
        .font_weight(SEMIBOLD)
        .child(
            div()
                .text_color(rgb(0x22_c5_5e))
                .child(icon(Icon::Check, 13.0)),
        )
        .child(
            div()
                .text_color(ink.palette.high())
                .child(label(format!("Successfully signed in to {provider}"))),
        );
    Flow::new(6.0, 6.0, line)
}

/// A sign-in that ends with a code to paste (`auth-required-card.tsx`).
fn sign_in(asked: &SignIn, ink: &Ink, window: &mut Window, cx: &mut App) -> Flow {
    let palette = ink.palette;
    let (headline, open, how, indent) = if asked.in_browser {
        (
            format!("Signing in to {}…", asked.provider),
            "Re-open sign-in",
            "Finish the sign-in in your browser, copy the code it gives you, and paste it below.",
            14.0,
        )
    } else {
        (
            format!("{} sign-in required", asked.provider),
            "Open sign-in",
            "Your session expired — sign in, copy the code, and paste it below.",
            0.0,
        )
    };
    let action = |id: &'static str, name: &'static str| {
        Ink::held(pressable(ink.id(id), name))
            .gap(px(5.0))
            .text_size(px(sizes::S12))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.med())
            .hover(|action| action.text_color(palette.high()))
    };
    let (to_open, to_copy) = (asked.url.to_owned(), asked.url.to_owned());
    let actions = div()
        .ml(px(indent))
        .flex()
        .items_center()
        .gap(px(16.0))
        .child(
            action("open", open)
                .child(label(open))
                .child(icon(Icon::ExternalLink, 11.0))
                .on_click(move |_, _, cx| open_page(&to_open, cx)),
        )
        .child(
            action("copy link", "Copy link")
                .child(icon(Icon::Copy, 11.0))
                .child(label("Copy link"))
                .on_click(move |_, _, cx| {
                    let link = ClipboardItem::new_string(to_copy.clone());
                    cx.write_to_clipboard(link);
                }),
        );
    let code = asked.takes_code.then(|| {
        div()
            .ml(px(indent))
            .mt(px(1.0))
            .child(code_field(asked.url, ink, window, cx))
    });
    let body = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .when(asked.in_browser, |head| {
                    let dot = div().size(px(6.0)).rounded_full().bg(rgb(0xfb_bf_24));
                    head.child(dot)
                })
                .child(
                    div()
                        .text_size(px(sizes::S13))
                        .font_weight(SEMIBOLD)
                        .text_color(palette.high())
                        .child(label(headline)),
                ),
        )
        .child(
            div()
                .pl(px(indent))
                .text_size(px(sizes::S12))
                .line_height(relative(1.5))
                .text_color(palette.dim())
                .child(paragraph(how)),
        )
        .child(actions)
        .children(code);
    Flow::new(6.0, 6.0, body)
}

/// The field for the code of a sign-in. It is kept while its card is scrolled
/// out of sight.
pub struct CodeField {
    field: Entity<InputState>,
    is_sent: Cell<bool>,
    _listens: Subscription,
}

impl CodeField {
    fn new(ink: &Ink, window: &mut Window, cx: &mut App) -> Rc<Self> {
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Paste the code from the browser")
                .context_menu(false)
        });
        Rc::new_cyclic(|this: &Weak<Self>| {
            let (this, view) = (this.clone(), window.current_view());
            let (state, session) = (ink.state.clone(), ink.session.clone());
            let listens = cx.subscribe(&field, move |_, event: &InputEvent, cx| {
                if let (Some(this), InputEvent::PressEnter { .. }) = (this.upgrade(), event) {
                    this.submit(&state, &session, cx);
                    cx.notify(view);
                }
            });
            Self {
                field,
                is_sent: Cell::new(false),
                _listens: listens,
            }
        })
    }

    fn code(&self, cx: &App) -> String {
        self.field.read(cx).value().trim().to_owned()
    }

    fn submit(&self, state: &Entity<AppState>, session: &str, cx: &mut App) {
        let code = self.code(cx);
        if code.is_empty() || self.is_sent.replace(true) {
            return;
        }
        let chat = state.update(cx, |state, cx| state.chat(session, cx));
        chat.send_auth_code(&code);
    }
}

/// Takes the code of the sign-in at `url`.
fn code_field(url: &str, ink: &Ink, window: &mut Window, cx: &mut App) -> AnyElement {
    let palette = ink.palette;
    let kept = ink.kept.code(url, || CodeField::new(ink, window, cx));
    if kept.is_sent.get() {
        return div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(sizes::S12))
            .text_color(palette.med())
            .child(icon(Icon::Check, 12.0))
            .child(label("Code sent — completing sign-in…"))
            .into_any_element();
    }
    let field = kept.field.clone();
    field.update(cx, |field, _| {
        field.set_editor_style(InputEditorStyle {
            foreground: palette.high(),
            muted_foreground: palette.ghost(),
            caret: palette.high(),
            selection: palette.fg(0.2),
            ..InputEditorStyle::default()
        });
    });
    let has_code = !kept.code(cx).is_empty();
    let (state, session) = (ink.state.clone(), ink.session.clone());
    let view = window.current_view();
    let (words, under) = if has_code {
        let color = palette.theme.color;
        (hsla(color.surface.card), palette.high())
    } else {
        (palette.dim(), palette.high().opacity(0.0))
    };
    div()
        .flex()
        .items_stretch()
        .max_w(px(420.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(ink.line())
        .bg(hsla(palette.theme.color.surface.active))
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(9.0))
                .py(px(6.0))
                .text_size(px(sizes::S11_5))
                .font_family(ink.mono.clone())
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.prevent_default();
                })
                .child(Input::new(&field)),
        )
        .child(
            Ink::held(pressable(ink.id("submit"), "Submit"))
                .flex_none()
                .px(px(12.0))
                .border_l_1()
                .border_color(ink.line())
                .bg(under)
                .text_size(px(sizes::S11_5))
                .font_weight(SEMIBOLD)
                .text_color(words)
                .child(label("Submit"))
                .on_click(move |_, _, cx| {
                    kept.submit(&state, &session, cx);
                    cx.notify(view);
                }),
        )
        .into_any_element()
}

/// An agent that isn't signed in. The settings sign it in.
fn cli_login(login: &CliLogin, ink: &Ink) -> Option<Flow> {
    if login.signed_in {
        return None;
    }
    let title = format!("Sign in to {}", login.provider);
    let how = "You can sign in from Settings → Providers.";
    Some(plain_card(&title, Some(how), ink))
}

fn plain_card(title: &str, below: Option<&'static str>, ink: &Ink) -> Flow {
    let palette = ink.palette;
    let card = div()
        .flex()
        .flex_col()
        .gap(px(9.0))
        .max_w(px(520.0))
        .px(px(13.0))
        .py(px(11.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(ink.line())
        .bg(palette.srf())
        .child(
            div()
                .text_size(px(sizes::S13))
                .font_weight(SEMIBOLD)
                .text_color(palette.high())
                .child(paragraph(title.to_owned())),
        )
        .children(below.map(|below| {
            div()
                .text_size(px(sizes::S11_5))
                .line_height(relative(1.5))
                .text_color(palette.dim())
                .child(paragraph(below))
        }));
    Flow::new(6.0, 6.0, card)
}
