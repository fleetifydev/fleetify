//! What an MCP server is added or changed with (`settings/mcp-edit-dialog.tsx`).

use fleetify_client::protocol::McpServer;
use fleetify_viewmodel::mcp::{Form, Kind, SignIn};
use gpui::{
    div, prelude::*, px, relative, App, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, SharedString, Toggled, Window,
};
use gpui_base::input::{InputEditorStyle, InputState, TextareaState};

use super::kit::{
    buttons, dialog, error_box, outline, over, press, segment, segments, show_field, title, Dialog,
    FIELD,
};
use crate::assets::mono;
use crate::mcp::McpStore;
use crate::settings::parts::{filled, line};
use crate::settings::providers::kit::secret;
use crate::theme::{palette, Palette};
use crate::ui::field::{area, field, show_area};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

const WIDTH: f32 = 520.0;
/// How far apart the letters over a field are.
const APART: f32 = 0.02;

/// The fields to type in.
struct Fields {
    name: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<TextareaState>,
    url: Entity<InputState>,
    client_id: Entity<InputState>,
    client_secret: Entity<InputState>,
    metadata_url: Entity<InputState>,
    helper: Entity<InputState>,
}

/// Names with a value each, in fields of their own.
#[derive(Default)]
struct Pairs {
    all: Vec<(usize, [Entity<InputState>; 2])>,
    /// How many there ever were.
    made: usize,
}

impl Pairs {
    fn add(
        &mut self,
        [name, value]: [&str; 2],
        window: &mut Window,
        cx: &mut Context<ServerDialog>,
    ) {
        let fields = [("KEY", name), ("value", value)];
        let fields = fields.map(|(hint, value)| filled_in(hint, value, window, cx));
        self.all.push((self.made, fields));
        self.made += 1;
    }

    fn read(&self, cx: &App) -> Vec<(String, String)> {
        let fields = self.all.iter().map(|(_, [name, value])| {
            let value = value.read(cx).value().to_string();
            (name.read(cx).value().to_string(), value)
        });
        fields.collect()
    }
}

/// Which of the two groups of pairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Env,
    Headers,
}

pub struct ServerDialog {
    store: Entity<McpStore>,
    /// The server to change.
    server: Option<McpServer>,
    /// What isn't in a field of its own is here.
    form: Form,
    fields: Fields,
    env: Pairs,
    headers: Pairs,
    error: Option<SharedString>,
    is_saving: bool,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for ServerDialog {}

impl Focusable for ServerDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for ServerDialog {
    fn agree(&mut self, cx: &mut Context<Self>) {
        self.save(cx);
    }

    fn is_busy(&self) -> bool {
        self.is_saving
    }
}

/// A field with `value` in it, that shows `hint` while it has none.
fn filled_in(
    hint: &'static str,
    value: &str,
    window: &mut Window,
    cx: &mut Context<ServerDialog>,
) -> Entity<InputState> {
    let state = field(hint, window, cx);
    set(&state, value, window, cx);
    state
}

fn set(
    field: &Entity<InputState>,
    value: &str,
    window: &mut Window,
    cx: &mut Context<ServerDialog>,
) {
    let value = value.to_owned();
    field.update(cx, |field, cx| field.set_value(value, window, cx));
}

/// An address like the one that a server of this kind has.
fn address(kind: Kind) -> &'static str {
    if kind == Kind::Ws {
        "wss://mcp.example.com/ws"
    } else {
        "https://mcp.example.com/mcp"
    }
}

impl ServerDialog {
    /// To change `server`, or for a new one.
    pub fn new(
        store: Entity<McpStore>,
        server: Option<McpServer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        const METADATA: &str = "https://auth.example.com/.well-known/oauth-authorization-server";
        const HELPER: &str = "a command that prints a JSON object of headers";
        let form = server.as_ref().map(Form::of).unwrap_or_default();
        let args = cx.new(|cx| area(window, cx).rows(3));
        let lines = form.args.clone();
        args.update(cx, |args, cx| args.set_value(lines, window, cx));
        let client_secret = secret("", window, cx);
        set(&client_secret, &form.client_secret, window, cx);
        let mut input = |hint, value: &str| filled_in(hint, value, window, cx);
        let fields = Fields {
            name: input("filesystem", &form.name),
            command: input("npx", &form.command),
            args,
            url: input(address(form.kind), &form.url),
            client_id: input("", &form.client_id),
            client_secret,
            metadata_url: input(METADATA, &form.metadata_url),
            helper: input(HELPER, &form.helper),
        };
        let mut paired = |pairs: &[(String, String)]| {
            let mut shown = Pairs::default();
            for (name, value) in pairs {
                shown.add([name, value], window, cx);
            }
            shown
        };
        Self {
            env: paired(&form.env),
            headers: paired(&form.headers),
            store,
            server,
            form,
            fields,
            error: None,
            is_saving: false,
            focus: cx.focus_handle(),
        }
    }

    /// The form as it is filled in now.
    fn filled(&self, cx: &App) -> Form {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let fields = &self.fields;
        Form {
            name: text(&fields.name),
            command: text(&fields.command),
            args: fields.args.read(cx).value().to_string(),
            env: self.env.read(cx),
            url: text(&fields.url),
            headers: self.headers.read(cx),
            client_id: text(&fields.client_id),
            client_secret: text(&fields.client_secret),
            metadata_url: text(&fields.metadata_url),
            helper: text(&fields.helper),
            ..self.form.clone()
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        cx.notify();
        let form = self.filled(cx);
        let saved = self.server.as_ref().map(|server| &server.config);
        let is_new = saved.is_none();
        let config = match form.config(saved) {
            Ok(config) => config,
            Err(why) => {
                self.error = Some(why.into());
                return;
            }
        };
        self.error = None;
        self.is_saving = true;
        let name = form.name;
        let saved = self
            .store
            .update(cx, |store, cx| store.save(name, config, is_new, cx));
        // Goes on whether this is still open or not.
        cx.spawn(async move |this, cx| {
            let answer = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.is_saving = false;
                match answer {
                    Ok(()) => cx.emit(DismissEvent),
                    Err(why) => this.error = Some(why.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.form.kind = kind;
        self.fields.url.update(cx, |url, cx| {
            url.set_placeholder(address(kind), window, cx);
        });
        cx.notify();
    }

    /// One of the fields under its name.
    fn field(
        &self,
        name: &'static str,
        field: &Entity<InputState>,
        is_mono: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = palette(window, cx);
        named(
            name,
            show_field(field, is_mono, palette, window, cx),
            palette,
        )
    }

    fn name(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(server) = &self.server else {
            return self.field("Name", &self.fields.name, false, window, cx);
        };
        // The name of a saved one stays.
        let name = div()
            .flex()
            .py(px(FIELD.y))
            .px(px(FIELD.x))
            .rounded(px(FIELD.radius))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(FIELD.size))
            .text_color(palette.high())
            .child(label(server.name.clone()).cut());
        named("Name", name, palette)
    }

    /// The arguments, one on each line.
    fn args(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        self.fields.args.update(cx, |args, _| {
            args.set_editor_style(InputEditorStyle {
                foreground: palette.high(),
                caret: palette.high(),
                selection: palette.fg(0.2),
                ..InputEditorStyle::default()
            });
        });
        let args = div()
            .py(px(FIELD.y))
            .px(px(FIELD.x))
            .rounded(px(FIELD.radius))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .font_family(mono(cx))
            .text_size(px(FIELD.size))
            .text_color(palette.high())
            .child(show_area(&self.fields.args));
        // It stands on a line of text there.
        named(
            "Args (one per line)",
            div().pb(px(5.5)).child(args),
            palette,
        )
    }

    fn pairs(&self, group: Group, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = palette(window, cx);
        let (name, pairs) = match group {
            Group::Env => ("Env", &self.env),
            Group::Headers => ("Headers", &self.headers),
        };
        let rows = pairs.all.iter().map(|(id, [key, value])| {
            let id = *id;
            window.with_id(("pair", id), |window| {
                let remove = outline("Remove", "×", palette, window, cx)
                    .py(px(4.0))
                    .px(px(10.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.group(group).all.retain(|(of, _)| *of != id);
                        cx.notify();
                    }));
                let mut half = |field, grows| {
                    show_field(field, false, palette, window, cx)
                        .flex_basis(px(0.0))
                        .map(|mut half| {
                            half.style().flex_grow = Some(grows);
                            half
                        })
                };
                let row = div()
                    .flex()
                    .gap(px(6.0))
                    .child(half(key, 1.0))
                    .child(half(value, 2.0))
                    .child(remove);
                div().id(("pair", id)).child(row)
            })
        });
        let rows: Vec<_> = rows.collect();
        let add = outline("Add", "+ add", palette, window, cx).on_click(cx.listener(
            move |this, _, window, cx| {
                let mut pairs = std::mem::take(this.group(group));
                pairs.add(["", ""], window, cx);
                *this.group(group) = pairs;
                cx.notify();
            },
        ));
        let part = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(rows)
            .child(div().flex().child(add));
        named(name, part, palette)
    }

    fn group(&mut self, group: Group) -> &mut Pairs {
        match group {
            Group::Env => &mut self.env,
            Group::Headers => &mut self.headers,
        }
    }

    /// How the app signs in to the server.
    fn sign_in(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const AUTOMATIC: &str = "Fleetify finds the server's sign-in and registers itself, or \
                                 uses the headers below.";
        const OWN: &str =
            "For servers that need a client you registered with their authorization server.";
        let palette = palette(window, cx);
        let is_own = self.form.sign_in == SignIn::Own;
        let ways = [
            (SignIn::Automatic, "Automatic"),
            (SignIn::Own, "My own OAuth client"),
        ];
        let ways = ways.map(|(way, name)| {
            let is_on = way == self.form.sign_in;
            segment(name, is_on, palette, window, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.form.sign_in = way;
                    cx.notify();
                },
            ))
        });
        let hint = div()
            .mt(px(6.0))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_color(palette.dim())
            .child(paragraph(if is_own { OWN } else { AUTOMATIC }).in_room_of(440.0));
        let ways = div().child(segments(ways)).child(hint);
        let client = is_own.then(|| {
            const SECRET: &str = "Client secret (if the client has one)";
            const METADATA: &str = "Authorization server metadata URL";
            let fields = &self.fields;
            div()
                .child(self.field("Client ID", &fields.client_id, false, window, cx))
                .child(self.field(SECRET, &fields.client_secret, false, window, cx))
                .child(self.field(METADATA, &fields.metadata_url, false, window, cx))
        });
        let helper = &self.fields.helper;
        div()
            .child(named("Sign-in", ways, palette))
            .children(client)
            .child(self.field("Headers helper (optional)", helper, true, window, cx))
    }

    /// The tools that the server is known to have, to let run without asking.
    fn tools(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let tools = &self.server.as_ref()?.status.tools;
        if tools.is_empty() {
            return None;
        }
        let chips = tools.iter().map(|tool| {
            let is_on = self.form.unasked.contains(&tool.name);
            let (fill, text) = if is_on {
                (filled(palette), palette.high())
            } else {
                (gpui::transparent_black(), palette.low())
            };
            let name = tool.name.clone();
            let chip = press(name.clone(), [6.0, 1.0], true, window, cx)
                .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
                .py(px(4.0))
                .px(px(9.0))
                .border_1()
                .border_color(line(palette))
                .bg(fill)
                .font_family(mono(cx))
                .text_size(px(11.5))
                .text_color(text)
                .child(label(name.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let unasked = &mut this.form.unasked;
                    if is_on {
                        unasked.retain(|other| *other != name);
                    } else {
                        unasked.push(name.clone());
                    }
                    cx.notify();
                }));
            match tool.description.clone().filter(|about| !about.is_empty()) {
                Some(about) => titled(chip, about),
                None => chip,
            }
        });
        let chips: Vec<_> = chips.collect();
        let chips = div()
            // A tool may be called as another button is.
            .id("tools")
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .children(chips);
        Some(named("Run without asking", chips, palette))
    }
}

/// A part of the form under its name.
fn named(name: &'static str, part: impl IntoElement, palette: Palette) -> Div {
    div()
        .mb(px(12.0))
        .child(over(name, APART, palette))
        .child(part)
}

impl Render for ServerDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (says, does) = if self.server.is_some() {
            ("Edit MCP server", "Save")
        } else {
            ("Add MCP server", "Add")
        };
        let title = title(label(says), palette, window, cx).mb(px(12.0));
        let name = self.name(palette, window, cx);
        let kinds = Kind::ALL.map(|kind| {
            segment(kind.name(), kind == self.form.kind, palette, window, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.set_kind(kind, window, cx)))
        });
        let place = if self.form.kind == Kind::Stdio {
            div()
                .child(self.field("Command", &self.fields.command, false, window, cx))
                .child(self.args(palette, cx))
                .child(self.pairs(Group::Env, window, cx))
        } else {
            div()
                .child(self.field("URL", &self.fields.url, false, window, cx))
                .child(self.pairs(Group::Headers, window, cx))
                .child(self.sign_in(window, cx))
        };
        let tools = window.with_id("tools", |window| self.tools(palette, window, cx));
        let status = [(true, "On"), (false, "Off")].map(|(is_on, name)| {
            let is_picked = is_on == self.form.is_on;
            segment(name, is_picked, palette, window, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.form.is_on = is_on;
                    cx.notify();
                },
            ))
        });
        let error = self.error.clone();
        let error = error.map(|why| error_box(why, 10.0).my(px(10.0)));
        let buttons = buttons([does, "Saving…"], self.is_saving, window, cx);
        let parts = div()
            .child(title)
            .child(name)
            .child(named("Type", segments(kinds), palette))
            .child(place)
            .children(tools)
            .child(named("Status", segments(status), palette))
            .children(error)
            .child(buttons.mt(px(14.0)));
        dialog(WIDTH, &self.focus, parts, window, cx)
    }
}
