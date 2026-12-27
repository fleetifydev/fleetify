//! The fields for what a plugin has to be given (`install/InstallDialog.tsx`,
//! `detail/SecretsEditor.tsx`). What is typed in them is nowhere else until it
//! is sent.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use fleetify_client::protocol::PluginSecret;
use fleetify_viewmodel::plugins::{title, web_address};
use gpui::{
    div, prelude::*, px, relative, Context, Div, Entity, Focusable, FontWeight, Hsla, SharedString,
    Stateful, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::kit::{button, ground, web_link, words, Boxed, Skin, FRESH};
use super::store::PluginStore;
use crate::assets::Icon;
use crate::overlays::{tell, Overlays};
use crate::settings::parts::{line, small_text};
use crate::settings::providers::kit::secret;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

/// A secret, and what is typed for it.
pub struct SecretField {
    pub about: PluginSecret,
    pub field: Entity<InputState>,
}

impl SecretField {
    pub fn new<V: 'static>(about: PluginSecret, window: &mut Window, cx: &mut Context<V>) -> Self {
        let field = secret(about.key.clone(), window, cx);
        Self { about, field }
    }

    /// The field under its name. `is_lit` says whether its edge changes while
    /// it has the keyboard.
    pub fn show<V: 'static>(
        &self,
        is_lit: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Stateful<Div> {
        let about = &self.about;
        let saved = about.is_set.then(|| {
            let fresh: Hsla = gpui::rgb(FRESH).into();
            div()
                .flex()
                .flex_none()
                .px(px(5.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(fresh.opacity(0.4))
                .text_size(px(10.0))
                .text_color(fresh)
                .child(label("saved"))
        });
        let id = SharedString::from(about.key.clone());
        let link = web_address(about.url.as_deref().unwrap_or_default());
        let link = link.map(|to| {
            window.with_id(id.clone(), |window| {
                let hover = Hover::of("get", window, cx);
                let is_dim = is_lit && !hover.is_on(cx);
                let color = if is_dim {
                    palette.dim()
                } else {
                    palette.high()
                };
                let color = if is_lit { color } else { palette.dim() };
                let get = web_link(format!("Get {}", about.label), to, window, cx);
                div().id("over").flex().on_hover(hover.listen()).child(
                    words(get, "Get", 11.0, FontWeight::NORMAL)
                        .gap(px(3.0))
                        .text_color(color)
                        .child(icon(Icon::ExternalLink, 9.0)),
                )
            })
        });
        let name = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .mb(px(5.0))
            .text_size(px(12.0))
            .text_color(palette.med())
            .child(label(about.label.clone()))
            .children(saved)
            .children(link);
        let boxed = Boxed {
            is_lit,
            ..Boxed::SECRET
        };
        div()
            .id(id)
            .child(name)
            .child(boxed.show(&self.field, palette, window, cx))
    }
}

/// What an installed plugin's page has for its secrets.
pub struct SecretsEditor {
    store: Entity<PluginStore>,
    /// Where to say what didn't work once the page is gone.
    overlays: Entity<Overlays>,
    /// What the page around it scrolls with.
    scroll: SmoothScroll,
    /// The install.
    id: String,
    fields: Vec<SecretField>,
    /// The secrets that something was typed for: also those where it is gone
    /// again, which stands for none.
    edited: HashSet<String>,
    is_saving: bool,
    /// What came of it, for a while.
    says: Option<(SharedString, Task<()>)>,
}

impl SecretsEditor {
    /// `asked` is what the plugin says it wants, until the backend has said
    /// what there is.
    pub fn new(
        state: &Entity<AppState>,
        scroll: SmoothScroll,
        id: String,
        asked: &[PluginSecret],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (store, overlays) = {
            let state = state.read(cx);
            (state.plugins.clone(), state.overlays.clone())
        };
        let all = store.read(cx).secrets(id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let all = match all.await {
                Ok(all) => all,
                Err(why) => return tracing::debug!(why, "couldn't list a plugin's secrets"),
            };
            let _ = this.update_in(cx, |this, window, cx| this.list(all, window, cx));
        })
        .detach();
        let mut this = Self {
            store,
            overlays,
            scroll,
            id,
            fields: Vec::new(),
            edited: HashSet::new(),
            is_saving: false,
            says: None,
        };
        this.list(asked.to_vec(), window, cx);
        this
    }

    /// Shows a field for each secret. One that shows already keeps what is typed
    /// in it.
    fn list(&mut self, all: Vec<PluginSecret>, window: &mut Window, cx: &mut Context<Self>) {
        if all.is_empty() {
            return;
        }
        let mut before = std::mem::take(&mut self.fields);
        self.fields = all
            .into_iter()
            .map(|about| {
                let known = before.iter().position(|field| field.about.key == about.key);
                if let Some(nth) = known {
                    let field = before.swap_remove(nth).field;
                    return SecretField { about, field };
                }
                let key = about.key.clone();
                let shown = SecretField::new(about, window, cx);
                cx.subscribe_in(&shown.field, window, move |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.edited.insert(key.clone());
                        cx.notify();
                    }
                })
                .detach();
                shown
            })
            .collect();
        let fields = &self.fields;
        self.edited
            .retain(|key| fields.iter().any(|field| field.about.key == *key));
        cx.notify();
    }

    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        const LASTS: Duration = Duration::from_secs(2);
        let gone = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LASTS).await;
            let _ = this.update(cx, |this, cx| {
                this.says = None;
                cx.notify();
            });
        });
        self.says = Some((text.into(), gone));
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        if self.edited.is_empty() {
            return self.say("No changes", cx);
        }
        let edited = std::mem::take(&mut self.edited);
        let changed: BTreeMap<String, String> = self
            .fields
            .iter()
            .filter(|field| edited.contains(&field.about.key))
            .map(|field| {
                let value = field.field.read(cx).value().to_string();
                (field.about.key.clone(), value)
            })
            .collect();
        self.is_saving = true;
        self.says = None;
        let store = self.store.read(cx);
        let of = store.known().install(&self.id);
        let of = of.map_or(self.id.as_str(), |install| title(&install.manifest));
        let fails = format!("Couldn't save the secrets of {of}");
        let saved = store.set_secrets(self.id.clone(), changed);
        let overlays = self.overlays.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = saved.await;
            if this.upgrade().is_none() {
                if let Err(why) = answer {
                    tell(&overlays, fails, why, cx);
                }
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_saving = false;
                match answer {
                    Ok(all) => {
                        // What was typed since then isn't saved yet.
                        for field in &this.fields {
                            let key = &field.about.key;
                            if edited.contains(key) && !this.edited.contains(key) {
                                let field = field.field.clone();
                                field.update(cx, |field, cx| field.set_value("", window, cx));
                            }
                        }
                        this.list(all, window, cx);
                        this.say("Saved", cx);
                    }
                    Err(why) => {
                        this.edited.extend(edited);
                        this.say(why, cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for SecretsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const ABOUT: &str = "Edit this plugin's secrets. Values are write-only — a stored secret \
                             is marked below; leave a field blank to keep it, or clear a stored \
                             one to remove it.";
        let palette = palette(window, cx);
        if self.fields.is_empty() {
            return super::detail::empty("This plugin has no configurable secrets.", palette);
        }
        let about = small_text(ABOUT, palette.low())
            .text_size(px(12.5))
            .line_height(relative(1.6));
        let is_saving = self.is_saving;
        let skin = if is_saving {
            Skin::still(palette.dim(), None, Some(line(palette)), 6.0)
        } else {
            Skin::still(
                palette.high(),
                Some(ground(palette)),
                Some(palette.high()),
                6.0,
            )
        };
        let text = if is_saving { "Saving…" } else { "Save" };
        let save = button("save", skin, !is_saving, window, cx)
            .aria_label(text)
            .h(px(28.0))
            .px(px(14.0));
        let save = words(save, text, 12.0, FontWeight::SEMIBOLD)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let says = self.says.as_ref().map(|(says, _)| {
            small_text(says.clone(), palette.low())
                .min_w_0()
                .text_size(px(11.5))
        });
        let mut fields = Vec::with_capacity(self.fields.len());
        for field in &self.fields {
            let shown = field.show(false, palette, window, cx);
            let focus = field.field.focus_handle(cx);
            let sight = self.scroll.follow(&focus, None, window, cx);
            fields.push(div().relative().child(shown).children(sight));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(about)
            .children(fields)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(save)
                    .children(says),
            )
    }
}
