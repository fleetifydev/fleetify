//! Settings → Tools & MCPs: the MCP servers that every agent gets
//! (`settings/mcp-section.tsx`).

mod bundle;
mod card;
mod dialog;
mod kit;

use std::collections::HashMap;
use std::time::Duration;

use fleetify_client::protocol::{McpServer, McpStatus};
use fleetify_viewmodel::mcp::is_settled;
use gpui::{
    div, prelude::*, px, relative, svg, AnyElement, Context, Div, ElementId, Entity, FontWeight,
    Hsla, ManagedView, PathPromptOptions, SharedString, Stateful, Task, TimedTransformation,
    Transformation, Window,
};

use self::bundle::BundleDialog;
use self::card::Pick;
use self::dialog::ServerDialog;
use self::kit::error_box;
pub use self::kit::press;
use crate::assets::Icon;
use crate::mcp::McpStore;
use crate::settings::parts::{filled, line, strong_line};
use crate::state::{open_page, AppState};
use crate::theme::{hsla, palette, Palette};
use crate::ui::actions::Actions;
use crate::ui::button::faded;
use crate::ui::dialog::Question;
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// How often a server is looked at while the user signs in to it, and for how
/// long.
const LOOKS: Duration = Duration::from_secs(2);
const MOST_LOOKS: usize = 90;

pub struct Tools {
    state: Entity<AppState>,
    store: Entity<McpStore>,
    /// Where the servers are saved.
    file: Option<SharedString>,
    menus: HashMap<String, Actions<Pick>>,
    /// The sign-ins that go on, by server. Nobody waits for them once the page
    /// is closed.
    signing: HashMap<String, Task<()>>,
}

impl Tools {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let store = state.read(cx).mcp.clone();
        cx.observe(&store, |this, store, cx| {
            let known = store.read(cx).known();
            this.menus.retain(|name, _| known.get(name).is_some());
            this.signing.retain(|name, _| known.get(name).is_some());
            cx.notify();
        })
        .detach();
        store.update(cx, McpStore::read);
        let asked = store.read(cx).file();
        cx.spawn(async move |this, cx| {
            // The button works without it.
            let Ok(file) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.file = Some(file.into());
                cx.notify();
            });
        })
        .detach();
        Self {
            state,
            store,
            file: None,
            menus: HashMap::new(),
            signing: HashMap::new(),
        }
    }

    fn open<D: ManagedView>(
        &self,
        dialog: &Entity<D>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_dialog(dialog, window, cx));
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let dialog = cx.new(|cx| ServerDialog::new(store, None, window, cx));
        self.open(&dialog, window, cx);
    }

    fn edit(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let Some(server) = store.read(cx).known().get(name).cloned() else {
            return;
        };
        let dialog = cx.new(|cx| ServerDialog::new(store, Some(server), window, cx));
        self.open(&dialog, window, cx);
    }

    fn probe(&mut self, name: &str, cx: &mut Context<Self>) {
        // It goes on by itself.
        drop(self.store.update(cx, |store, cx| store.probe(name, cx)));
    }

    /// Says that something went wrong.
    fn tell(
        &self,
        title: impl Into<SharedString>,
        why: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.tell(title, why, window, cx));
    }

    /// Asks before `agreed` is done.
    fn ask(
        &self,
        question: Question,
        agreed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| {
            let answer = move |_, window: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |this, cx| agreed(this, window, cx));
            };
            overlays.ask(question, answer, window, cx);
        });
    }

    fn ask_to_delete(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: format!("Delete MCP server \"{name}\"?").into(),
            agree: "Delete".into(),
            is_destructive: true,
            ..Question::default()
        };
        let name = name.to_owned();
        let delete = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let removed = this.store.update(cx, |store, cx| store.remove(&name, cx));
            cx.spawn_in(window, async move |this, cx| {
                let Err(why) = removed.await else { return };
                let _ = this.update_in(cx, |this, window, cx| {
                    this.tell(format!("Couldn't delete \"{name}\""), why, window, cx);
                });
            })
            .detach();
        };
        self.ask(question, delete, window, cx);
    }

    fn ask_to_sign_out(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: format!("Sign out of \"{name}\"?").into(),
            agree: "Sign out".into(),
            ..Question::default()
        };
        let name = name.to_owned();
        let sign_out = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let answer = this.store.read(cx).sign_out(&name);
            cx.spawn_in(window, async move |this, cx| {
                let answer = answer.await;
                let _ = this.update_in(cx, |this, window, cx| match answer {
                    Ok(()) => this.probe(&name, cx),
                    Err(why) => {
                        this.tell(format!("Couldn't sign out of \"{name}\""), why, window, cx);
                    }
                });
            })
            .detach();
        };
        self.ask(question, sign_out, window, cx);
    }

    /// Has the user sign in to a server in the browser, and waits for it.
    fn sign_in(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        const NO_PAGE: &str = "The server names no page that can be opened.";
        let page = self.store.read(cx).sign_in(name);
        let of = name.to_owned();
        let signing = cx.spawn_in(window, async move |this, cx| {
            let mut opened = page.await;
            if let Ok(page) = &opened {
                match cx.update(|_, cx| open_page(page, cx)) {
                    Ok(true) => {}
                    Ok(false) => opened = Err(NO_PAGE.to_owned()),
                    Err(_) => return,
                }
            }
            if let Err(why) = opened {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.signing.remove(&of);
                    this.tell(format!("Couldn't sign in to \"{of}\""), why, window, cx);
                    cx.notify();
                });
                return;
            }
            // What was found out about its sign-in is saved with it.
            let _ = this.update(cx, |this, cx| {
                this.store.update(cx, McpStore::read_quietly);
            });
            for _ in 0..MOST_LOOKS {
                cx.background_executor().timer(LOOKS).await;
                let Ok(looked) = this.update(cx, |this, cx| {
                    this.store.update(cx, |store, cx| store.probe(&of, cx))
                }) else {
                    return;
                };
                looked.await;
                let is_over = this.update(cx, |this, cx| {
                    let server = this.store.read(cx).known().get(&of);
                    server.is_none_or(|server| is_settled(&server.status))
                });
                if is_over.unwrap_or(true) {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.signing.remove(&of);
                cx.notify();
            });
        });
        self.signing.insert(name.to_owned(), signing);
        cx.notify();
    }

    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.store.read(cx).open_file();
        cx.spawn_in(window, async move |this, cx| {
            let Err(why) = opened.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.tell("Couldn't open the file", why, window, cx);
            });
        })
        .detach();
    }

    /// Lets the user pick a bundle, and shows what it is.
    fn pick_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match picked.await {
                Ok(Ok(paths)) => paths.and_then(|paths| paths.into_iter().next()).map(Ok),
                Ok(Err(error)) => Some(Err(error.to_string())),
                Err(_) => None,
            };
            let read = match path {
                Some(Ok(path)) => {
                    let Ok(read) =
                        this.update(cx, |this, cx| this.store.read(cx).read_bundle(path))
                    else {
                        return;
                    };
                    read.await
                }
                Some(Err(why)) => Err(why),
                None => return,
            };
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(bundle) => {
                    let store = this.store.clone();
                    let dialog = cx.new(|cx| BundleDialog::new(store, &bundle, window, cx));
                    this.open(&dialog, window, cx);
                }
                Err(why) => this.tell("Couldn't read the bundle", why, window, cx),
            });
        })
        .detach();
    }

    fn head(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ABOUT: &str = "Model Context Protocol servers are shared across every agent \
                             (Claude Code, Codex, Gemini CLI, …). Add a server below; Fleet will \
                             probe it and inject it into every agent spawn.";
        let title = match &self.file {
            Some(file) => format!("Open raw JSON ({file})"),
            None => "Open raw JSON".to_owned(),
        };
        let mark = |shown| icon(shown, 14.0);
        let file = IconButton::new("file", title)
            .show(mark(Icon::FileBracesCorner), palette, window, cx)
            .on_click(cx.listener(|this, _, window, cx| this.open_file(window, cx)));
        let is_refreshing = self.store.read(cx).is_refreshing();
        let title = if is_refreshing {
            "Refreshing…"
        } else {
            "Refresh"
        };
        let turning = turning(is_refreshing, palette.med().opacity(0.5));
        let refresh = IconButton::new("refresh", title)
            .enabled(!is_refreshing)
            .show(turning, palette, window, cx)
            .when(!is_refreshing, |button| {
                button.on_click(cx.listener(|this, _, _, cx| {
                    this.store.update(cx, McpStore::refresh);
                }))
            });
        let bundle = IconButton::new("bundle", "Install an MCP bundle (.mcpb)")
            .show(mark(Icon::Package), palette, window, cx)
            .on_click(cx.listener(|this, _, window, cx| this.pick_bundle(window, cx)));
        let add = IconButton::new("add", "Add server")
            .primary()
            .show(mark(Icon::Plus), palette, window, cx)
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.0))
            .mb(px(14.0))
            .child(
                div()
                    .min_w_0()
                    .max_w(px(520.0))
                    .text_size(px(13.0))
                    .line_height(relative(1.5))
                    .text_color(palette.low())
                    .child(paragraph(ABOUT).in_room_of(520.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(4.0))
                    .child(file)
                    .child(refresh)
                    .child(bundle)
                    .child(add),
            )
    }

    fn list(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let store = self.store.read(cx);
        let known = store.known();
        if known.all().is_empty() {
            let shown = if store.is_reading() {
                Some(loading(palette))
            } else {
                known.is_listed().then(|| none(palette))
            };
            return shown
                .map(IntoElement::into_any_element)
                .into_iter()
                .collect();
        }
        let all = known.all().to_vec();
        let cards = all.into_iter().map(|mut server| {
            self.mask(&mut server);
            let id = ElementId::Name(server.name.clone().into());
            let card = window.with_id(id.clone(), |window| self.card(&server, window, cx));
            div().id(id).child(card).into_any_element()
        });
        cards.collect()
    }

    /// A server counts as looked at for as long as the user signs in to it.
    fn mask(&self, server: &mut McpServer) {
        if self.signing.contains_key(&server.name) {
            server.status.status = McpStatus::Checking;
        }
    }
}

/// A square button with a mark on it.
struct IconButton {
    /// Which it is, whatever it says.
    name: &'static str,
    title: SharedString,
    is_primary: bool,
    is_enabled: bool,
}

impl IconButton {
    fn new(name: &'static str, title: impl Into<SharedString>) -> Self {
        Self {
            name,
            title: title.into(),
            is_primary: false,
            is_enabled: true,
        }
    }

    fn primary(mut self) -> Self {
        self.is_primary = true;
        self
    }

    fn enabled(mut self, is_enabled: bool) -> Self {
        self.is_enabled = is_enabled;
        self
    }

    fn show(
        self,
        mark: impl IntoElement,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Tools>,
    ) -> Stateful<Div> {
        const FADES: Duration = Duration::from_millis(100);
        let (fill, text, hover) = window.with_id(self.name, |window| {
            let hover = Hover::of("hover", window, cx);
            let is_on = self.is_enabled && hover.is_on(cx);
            let (fill, text): (Hsla, Hsla) = if self.is_primary {
                // This one changes at once.
                let shown = if is_on { 0.85 } else { 1.0 };
                let text = hsla(palette.theme.color.surface.card);
                return (palette.high().opacity(shown), text, hover);
            } else if is_on {
                (filled(palette), palette.high())
            } else {
                (filled(palette).opacity(0.0), palette.med())
            };
            let fill = faded("fill", fill, FADES, window, cx);
            (fill, faded("text", text, FADES, window, cx), hover)
        });
        let shown = if self.is_enabled { 1.0 } else { 0.5 };
        let border = if self.is_primary { 0.0 } else { 1.0 };
        let button = press(self.name, [7.0, border], self.is_enabled, window, cx)
            .aria_label(self.title.clone())
            .justify_center()
            .size(px(28.0))
            .when(!self.is_primary, |button| {
                button.border_1().border_color(line(palette).opacity(shown))
            })
            .bg(fill)
            .text_color(text.opacity(shown))
            .on_hover(hover.listen())
            .child(mark);
        titled(button, self.title)
    }
}

/// The mark of "Refresh", which turns in `color` while that goes on.
fn turning(is_on: bool, color: Hsla) -> AnyElement {
    if !is_on {
        return icon(Icon::RefreshCw, 14.0).into_any_element();
    }
    let turns =
        TimedTransformation::rotation(Duration::from_millis(800), Transformation::default());
    svg()
        .path(Icon::RefreshCw.path(2.0))
        .flex_none()
        .size(px(14.0))
        // It takes none from what it is in.
        .text_color(color)
        .with_timed_transformation(turns)
        .into_any_element()
}

fn loading(palette: Palette) -> Div {
    div()
        .flex()
        .justify_center()
        .py(px(32.0))
        .text_size(px(13.0))
        .text_color(palette.dim())
        .child(label("Loading servers…"))
}

/// What shows in place of the list while there are none.
fn none(palette: Palette) -> Div {
    let bold = div()
        .flex()
        .flex_none()
        .font_weight(FontWeight::BOLD)
        .child(label("Add Server"));
    div()
        .flex()
        .flex_col()
        .items_center()
        .py(px(40.0))
        .px(px(20.0))
        .rounded(px(10.0))
        .border_1()
        .border_dashed()
        .border_color(strong_line(palette))
        .text_size(px(13.0))
        .text_color(palette.dim())
        .child(label("No MCP servers yet."))
        .child(
            div()
                .flex()
                .child(label("Click "))
                .child(bold)
                .child(label(" to register your first one.")),
        )
}

impl Render for Tools {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let error = self.store.read(cx).error();
        div()
            .child(self.head(palette, window, cx))
            .children(error.map(|why| error_box(why, 12.0).mb(px(12.0))))
            .children(self.list(palette, window, cx))
    }
}
