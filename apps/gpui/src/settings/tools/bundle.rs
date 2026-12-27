//! What an MCP bundle is, and the settings that it asks for before it is
//! installed (`settings/mcpb-install-dialog.tsx`).

use fleetify_client::protocol::McpBundle;
use fleetify_viewmodel::mcp::{about, settings, Setting, SettingKind};
use gpui::{
    div, prelude::*, px, relative, App, Context, DismissEvent, Div, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, SharedString, Window,
};
use gpui_base::input::InputState;
use serde_json::{Map, Value};

use super::kit::{buttons, dialog, over, segment, segments, show_field, title, Dialog, RED};
use crate::mcp::McpStore;
use crate::settings::providers::kit::{prose, secret};
use crate::theme::{palette, Palette};
use crate::ui::field::field;
use crate::ui::rich::{rich, Look};

const WIDTH: f32 = 480.0;

/// What a setting is set with.
enum Set {
    Typed(Entity<InputState>),
    /// Nothing until the user picks one.
    Turned(Option<bool>),
}

pub struct BundleDialog {
    store: Entity<McpStore>,
    id: String,
    name: SharedString,
    version: Option<SharedString>,
    description: Option<SharedString>,
    about: SharedString,
    settings: Vec<(Setting, Set)>,
    error: Option<SharedString>,
    is_installing: bool,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for BundleDialog {}

impl Focusable for BundleDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for BundleDialog {
    fn agree(&mut self, cx: &mut Context<Self>) {
        self.install(cx);
    }

    fn is_busy(&self) -> bool {
        self.is_installing
    }
}

impl BundleDialog {
    pub fn new(
        store: Entity<McpStore>,
        bundle: &McpBundle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let some = |text: &Option<String>| {
            let text = text.clone().filter(|text| !text.is_empty());
            text.map(SharedString::from)
        };
        let settings = settings(bundle).into_iter().map(|setting| {
            let hint = setting.hint.clone();
            let set = match setting.kind {
                SettingKind::YesOrNo => Set::Turned(None),
                _ if setting.is_secret => Set::Typed(secret(hint, window, cx)),
                _ => Set::Typed(field(hint, window, cx)),
            };
            (setting, set)
        });
        let settings = settings.collect();
        Self {
            store,
            id: bundle.id.clone(),
            name: some(&bundle.display_name).unwrap_or_else(|| bundle.name.clone().into()),
            version: some(&bundle.version),
            description: some(&bundle.description),
            about: about(bundle).into(),
            settings,
            error: None,
            is_installing: false,
            focus: cx.focus_handle(),
        }
    }

    /// What the user set, by key.
    fn values(&self, cx: &App) -> Result<Map<String, Value>, String> {
        let mut values = Map::new();
        for (setting, set) in &self.settings {
            let value = match set {
                Set::Typed(field) => setting.value(&field.read(cx).value())?,
                Set::Turned(is_on) => setting.turned(*is_on),
            };
            if let Some(value) = value {
                values.insert(setting.key.clone(), value);
            }
        }
        Ok(values)
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        if self.is_installing {
            return;
        }
        cx.notify();
        let values = match self.values(cx) {
            Ok(values) => values,
            Err(why) => {
                self.error = Some(why.into());
                return;
            }
        };
        self.error = None;
        self.is_installing = true;
        let id = self.id.clone();
        let installed = self
            .store
            .update(cx, |store, cx| store.install(id, values, cx));
        cx.spawn(async move |this, cx| {
            let answer = installed.await;
            let _ = this.update(cx, |this, cx| {
                this.is_installing = false;
                match answer {
                    Ok(()) => cx.emit(DismissEvent),
                    Err(why) => this.error = Some(why.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn setting(&self, nth: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = palette(window, cx);
        let (setting, set) = &self.settings[nth];
        let needs = if setting.is_required { " *" } else { "" };
        let part = match set {
            Set::Typed(field) => show_field(field, false, palette, window, cx),
            Set::Turned(is_on) => {
                let picked = is_on.unwrap_or(setting.is_on);
                segments([(true, "Yes"), (false, "No")].map(|(is_on, name)| {
                    segment(name, is_on == picked, palette, window, cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.settings[nth].1 = Set::Turned(Some(is_on));
                            cx.notify();
                        },
                    ))
                }))
            }
        };
        let about = setting.about.clone().map(|about| {
            prose(about, 11.0, palette.dim())
                .mt(px(4.0))
                .line_height(relative(1.45))
        });
        div()
            .mb(px(12.0))
            .child(over(format!("{}{needs}", setting.title), 0.0, palette))
            .child(part)
            .children(about)
    }

    fn title(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut words = vec![(self.name.clone(), Look::default())];
        words.extend(self.version.as_ref().map(|version| {
            let quiet = Look {
                color: Some(palette.dim()),
                weight: Some(FontWeight::NORMAL),
                ..Look::default()
            };
            (format!(" · {version}").into(), quiet)
        }));
        let words = div().flex_1().min_w_0().child(rich(words));
        title(words, palette, window, cx).mb(px(6.0))
    }
}

impl Render for BundleDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let title = self.title(palette, window, cx);
        let description = self.description.clone().map(|text| {
            prose(text, 12.5, palette.low())
                .line_height(relative(1.5))
                .mb(px(12.0))
        });
        let about = prose(self.about.clone(), 11.5, palette.dim()).mb(px(14.0));
        let settings: Vec<_> = (0..self.settings.len())
            .map(|nth| {
                let id = ElementId::from(("setting", nth));
                let shown = window.with_id(id.clone(), |window| self.setting(nth, window, cx));
                div().id(id).child(shown)
            })
            .collect();
        let error = self.error.clone();
        let error = error.map(|why| prose(why, 12.0, gpui::rgb(RED).into()).my(px(8.0)));
        let buttons = buttons(["Install", "Installing…"], self.is_installing, window, cx);
        let parts = div()
            .child(title)
            .children(description)
            .child(about)
            .children(settings)
            .children(error)
            .child(buttons.mt(px(10.0)));
        dialog(WIDTH, &self.focus, parts, window, cx)
    }
}
