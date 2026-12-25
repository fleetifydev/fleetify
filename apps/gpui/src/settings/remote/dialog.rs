//! What a server is added or changed with
//! (`settings/remote/connection-dialog.tsx`).

use fleetify_client::protocol::{ConfigHost, Server, ServerSetup, ServerTest};
use fleetify_viewmodel::remote::{system, where_it_is, Form, Source, MODES, POLICIES};
use gpui::{
    div, prelude::*, px, relative, App, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, SharedString, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::details::details;
use super::kit::{choice, error_box, error_color, over, pressed_by, Kind};
use crate::assets::Icon;
use crate::remote::RemoteServers;
use crate::settings::parts::{card, line, row, small_text, switch};
use crate::settings::providers::kit::{typed, Boxed, GREEN};
use crate::settings::providers::select::{self, Select};
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::dialog::scrim;
use crate::ui::field::field;
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::text::{label, paragraph};

const WIDTH: f32 = 500.0;
const PADDING: f32 = 20.0;
const PICK: &str = "Pick a host";

/// The fields to type in.
struct Fields {
    name: Entity<InputState>,
    host: Entity<InputState>,
    user: Entity<InputState>,
    port: Entity<InputState>,
    key_file: Entity<InputState>,
    folder: Entity<InputState>,
}

pub struct ServerDialog {
    servers: Entity<RemoteServers>,
    /// The server to change.
    id: Option<String>,
    /// What isn't in a field of its own is here.
    form: Form,
    fields: Fields,
    alias: Entity<Select>,
    /// The hosts to pick from that aren't in the ssh config, or not any more.
    given: Vec<String>,
    hosts: Vec<ConfigHost>,
    /// The name is the picked host's until the user types one.
    is_name_typed: bool,
    error: Option<SharedString>,
    is_saving: bool,
    /// Trying the server out stops when this is dropped.
    testing: Option<Task<()>>,
    tested: Option<(ServerSetup, ServerTest)>,
    shows_details: bool,
}

impl EventEmitter<DismissEvent> for ServerDialog {}

impl Focusable for ServerDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.fields.name.focus_handle(cx)
    }
}

impl ServerDialog {
    /// To change `server`, or for a new one, at the host `alias` where there is
    /// one.
    pub fn new(
        state: Entity<AppState>,
        server: Option<&Server>,
        alias: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        const HOSTS: select::Shape = select::Shape {
            y: 7.0,
            before: 11.0,
            after: 30.0,
            radius: 8.0,
            size: 12.5,
            arrow: 10.0,
            mark: 14.0,
            is_mono: false,
            is_flat: true,
            is_wide: true,
        };
        let form = server.map_or_else(|| Form::new(alias), |server| Form::of(&server.setup));
        let mut input = |hint: &'static str, value: &str| {
            let input = field(hint, window, cx);
            input.update(cx, |input, cx| {
                input.set_value(value.to_owned(), window, cx);
            });
            cx.subscribe(&input, Self::hear).detach();
            input
        };
        let fields = Fields {
            name: input("staging", &form.name),
            host: input("staging.example.com", &form.host),
            user: input("ubuntu", &form.user),
            port: input("22", &form.port),
            key_file: input("~/.ssh/id_ed25519", &form.key_file),
            folder: input("/home/ubuntu/app", &form.folder),
        };
        let given: Vec<String> = (!form.alias.is_empty())
            .then(|| form.alias.clone())
            .into_iter()
            .collect();
        let (servers, overlays) = {
            let state = state.read(cx);
            (state.remote.clone(), state.overlays.clone())
        };
        let picked = form.alias.clone();
        let options = to_pick(&given, &[]);
        let alias = cx.new(|_| {
            Select::new(overlays, "Host", HOSTS, options)
                .hinted()
                .lit()
                .picked(&picked)
        });
        cx.observe_in(&alias, window, |this, alias, window, cx| {
            let picked = alias.read(cx).value().unwrap_or_default().to_owned();
            if picked == this.form.alias {
                return;
            }
            if !this.is_name_typed {
                let name = picked.clone();
                this.fields
                    .name
                    .update(cx, |field, cx| field.set_value(name, window, cx));
            }
            this.change(cx, |form| form.alias = picked);
        })
        .detach();

        let asked = servers.read(cx).hosts();
        cx.spawn(async move |this, cx| {
            // Without an ssh config the fields still work.
            let Ok(hosts) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.hosts = hosts;
                let options = to_pick(&this.given, &this.hosts);
                this.alias.update(cx, |alias, cx| alias.offer(options, cx));
                cx.notify();
            });
        })
        .detach();
        Self {
            servers,
            id: server.map(|server| server.id.clone()),
            form,
            fields,
            alias,
            given,
            hosts: Vec::new(),
            is_name_typed: server.is_some(),
            error: None,
            is_saving: false,
            testing: None,
            tested: None,
            shows_details: false,
        }
    }

    fn hear(&mut self, of: Entity<InputState>, event: &InputEvent, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                self.is_name_typed |= of == self.fields.name;
                self.change(cx, |_| ());
            }
            InputEvent::PressEnter { .. } => self.save(cx),
            _ => {}
        }
    }

    /// Changes the form, which has not been tried out as it is then.
    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Form)) {
        change(&mut self.form);
        self.tested = None;
        cx.notify();
    }

    /// The form as it is filled in now.
    fn filled(&self, cx: &App) -> Form {
        let Fields {
            name,
            host,
            user,
            port,
            key_file,
            folder,
        } = &self.fields;
        Form {
            name: typed(name, cx),
            host: typed(host, cx),
            user: typed(user, cx),
            port: typed(port, cx),
            key_file: typed(key_file, cx),
            folder: typed(folder, cx),
            ..self.form.clone()
        }
    }

    /// The server it describes. What is wrong with it is said.
    fn setup(&mut self, cx: &mut Context<Self>) -> Option<ServerSetup> {
        cx.notify();
        match self.filled(cx).setup() {
            Ok(setup) => {
                self.error = None;
                Some(setup)
            }
            Err(why) => {
                self.error = Some(why.into());
                None
            }
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        let Some(setup) = self.setup(cx) else { return };
        self.is_saving = true;
        let (id, tested) = (self.id.clone(), self.tested.clone());
        let saved = self.servers.update(cx, |servers, cx| {
            servers.save(id.as_deref(), setup, tested, cx)
        });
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

    /// Tries the server out as it is filled in.
    fn test(&mut self, cx: &mut Context<Self>) {
        if self.testing.is_some() {
            return;
        }
        let Some(setup) = self.setup(cx) else { return };
        self.tested = None;
        self.shows_details = false;
        let mut tried = setup.clone();
        if tried.name.is_empty() {
            // The whole form is checked, and ssh has no use for a name.
            "test".clone_into(&mut tried.name);
        }
        let form = self.filled(cx);
        let answer = self.servers.read(cx).test(tried);
        self.testing = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.testing = None;
                match answer {
                    // It says nothing of what was filled in since.
                    Ok(result) if this.filled(cx) == form => this.tested = Some((setup, result)),
                    Ok(_) => {}
                    Err(why) => this.error = Some(why.into()),
                }
                cx.notify();
            });
        }));
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.is_saving {
            cx.emit(DismissEvent);
        }
    }

    fn title(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let is_free = !self.is_saving;
        let title = if self.id.is_some() {
            "Edit server"
        } else {
            "Add server"
        };
        let close = pressed_by("Close", Kind::Plain, is_free, window, cx)
            .p(px(5.0))
            .child(icon(Icon::X, 15.0))
            .when(is_free, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            });
        div()
            .flex()
            .items_center()
            .justify_between()
            .mb(px(16.0))
            .child(
                div()
                    .flex()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label(title)),
            )
            .child(close)
    }

    /// Where the server is.
    fn place(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const KEY: &str = "Leave empty to use ssh-agent or your default key.";
        if self.form.source == Source::Config {
            let picked = self.hosts.iter().find(|host| host.alias == self.form.alias);
            let hint = if self.given.is_empty() && self.hosts.is_empty() {
                "No unsaved hosts in ~/.ssh/config.".to_owned()
            } else {
                picked.map(where_it_is).unwrap_or_default()
            };
            let hint = (!hint.is_empty()).then(|| hint.into());
            return named("Host", self.alias.clone(), hint, palette);
        }
        let fields = &self.fields;
        let host = text_field("Host", &fields.host, None, palette, window, cx);
        let user = text_field("User", &fields.user, None, palette, window, cx);
        let port = text_field("Port", &fields.port, None, palette, window, cx);
        let key = text_field("Key file", &fields.key_file, Some(KEY), palette, window, cx);
        div()
            .child(host)
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(user.flex_1().min_w_0())
                    .child(port.flex_none().w(px(96.0))),
            )
            .child(key)
    }

    /// What sessions do there.
    fn sessions(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const SENDS: &str = "Send my API keys to this server";
        const ABOUT: &str = "Agents that aren't signed in on this server get your API key for \
                             them from this machine. The key exists on the server while the agent \
                             runs. Leave off for shared servers.";
        let palette = palette(window, cx);
        let (mode, policy, sends) = (self.form.mode, self.form.policy, self.form.sends_keys);
        let this = cx.weak_entity();
        let modes = choice("New sessions", &MODES, mode, window, cx, {
            let this = this.clone();
            move |mode, _, cx| {
                let _ = this.update(cx, |this, cx| this.change(cx, |form| form.mode = mode));
            }
        });
        let policies = choice("Commands", &POLICIES, policy, window, cx, {
            let this = this.clone();
            move |policy, _, cx| {
                let _ = this.update(cx, |this, cx| this.change(cx, |form| form.policy = policy));
            }
        });
        let turn = switch(SENDS, sends, true, window, cx, move |_, cx| {
            let _ = this.update(cx, |this, cx| {
                this.change(cx, |form| form.sends_keys = !sends);
            });
        });
        div()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(24.0))
                    .child(modes)
                    .child(policies),
            )
            .child(card(palette).child(row(SENDS).about(ABOUT).last().turned_by(turn)))
    }

    /// What became of trying it out (`settings/remote/test-outcome.tsx`).
    fn outcome(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (_, tested) = self.tested.as_ref()?;
        let shown = match tested {
            ServerTest::Reached(found) => {
                let system = system(found);
                let says = if system.is_empty() {
                    "Connected".to_owned()
                } else {
                    format!("Connected — {system}")
                };
                let green: Hsla = gpui::rgb(GREEN).into();
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_color(green)
                    .child(icon(Icon::Check, 13.0))
                    .child(small_text(says, green).flex_1().min_w_0())
            }
            ServerTest::Failed(why) => {
                let this = cx.weak_entity();
                let is_open = self.shows_details;
                let details = details(&why.detail, is_open, window, cx, move |_, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.shows_details = !is_open;
                        cx.notify();
                    });
                });
                small_text(why.message.clone(), error_color(palette)).children(details)
            }
        };
        Some(shown.mt(px(-8.0)).mb(px(14.0)))
    }

    fn buttons(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = palette(window, cx);
        let is_testing = self.testing.is_some();
        let is_free = !self.is_saving;
        // As wide while it says that it goes on.
        let test = pressed_by("Test connection", Kind::Outline, !is_testing, window, cx)
            .min_w(px(128.0))
            .children(is_testing.then(|| loader(13.0, palette.med().opacity(0.5))))
            .child(label(if is_testing {
                "Testing…"
            } else {
                "Test connection"
            }))
            .when(!is_testing, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.test(cx)))
            });
        let cancel = pressed_by("Cancel", Kind::Plain, is_free, window, cx)
            .child(label("Cancel"))
            .when(is_free, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            });
        let save = pressed_by("Save", Kind::Primary, is_free, window, cx)
            .child(label(if is_free { "Save" } else { "Saving…" }))
            .when(is_free, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
            });
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(test)
            .child(div().flex_1())
            .child(cancel)
            .child(save)
    }
}

/// The hosts to pick from, after what says so.
fn to_pick(given: &[String], hosts: &[ConfigHost]) -> Vec<(String, SharedString)> {
    let mut options = vec![(String::new(), PICK.into())];
    let hosts = hosts.iter().map(|host| &host.alias);
    for alias in given.iter().chain(hosts) {
        if options.iter().all(|(known, _)| known != alias) {
            options.push((alias.clone(), alias.clone().into()));
        }
    }
    options
}

/// A part of the form under its name, with a hint under it.
fn named(
    name: &'static str,
    part: impl IntoElement,
    hint: Option<SharedString>,
    palette: Palette,
) -> Div {
    let hint = hint.map(|hint| {
        div()
            .mt(px(5.0))
            .text_size(px(11.5))
            .line_height(relative(1.45))
            .text_color(palette.dim())
            .child(paragraph(hint).within(px(WIDTH - 2.0 * (PADDING + 1.0))))
    });
    div()
        .mb(px(14.0))
        .child(over(name, palette))
        .child(part)
        .children(hint)
}

fn text_field(
    name: &'static str,
    field: &Entity<InputState>,
    hint: Option<&'static str>,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<ServerDialog>,
) -> Div {
    const BOX: Boxed = Boxed {
        radius: 8.0,
        y: 7.0,
        x: 11.0,
        size: 12.5,
        is_mono: false,
        is_flat: true,
        is_lit: true,
    };
    let shown = BOX.show(field, palette, window, cx);
    named(name, shown, hint.map(Into::into), palette)
}

impl Render for ServerDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const FOLDER: &str = "Where new sessions start. An absolute path on the server, such as \
                              /srv/app or C:\\work\\app.";
        let palette = palette(window, cx);
        let title = self.title(palette, window, cx);
        let name = text_field("Name", &self.fields.name, None, palette, window, cx);
        let this = cx.weak_entity();
        let source = self.form.source;
        let source = choice(
            "Server",
            &Source::ALL,
            source,
            window,
            cx,
            move |source, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.change(cx, |form| form.source = source);
                });
            },
        );
        let place = self.place(palette, window, cx);
        let folder = &self.fields.folder;
        let folder = text_field("Default folder", folder, Some(FOLDER), palette, window, cx);
        let sessions = self.sessions(window, cx);
        let error = self.error.clone();
        let error = error.map(|why| error_box(why, 10.0, palette).mt(px(-8.0)).mb(px(14.0)));
        let outcome = self.outcome(palette, window, cx);
        let buttons = self.buttons(window, cx);
        let shadow = cast(gpui::black().opacity(0.4), [0.0, 20.0], 60.0, 0.0);
        let panel = div()
            .id("server")
            .occlude()
            .w(px(WIDTH))
            .max_w_full()
            .max_h(window.viewport_size().height * 0.85)
            .overflow_y_scroll()
            .p(px(PADDING))
            .rounded(px(12.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.card))
            .shadow(vec![shadow])
            .child(title)
            .child(name)
            .child(source)
            .child(place)
            .child(folder)
            .child(sessions)
            .children(error)
            .children(outcome)
            .child(buttons);
        // A press beside it doesn't throw away what was typed.
        scrim(panel).on_action(cx.listener(|this, _: &Cancel, _, cx| this.close(cx)))
    }
}
