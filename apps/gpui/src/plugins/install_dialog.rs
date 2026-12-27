//! What a plugin brings, and what it needs, before it is installed
//! (`install/InstallDialog.tsx`).

use fleetify_client::protocol::{PluginManifest, PluginOrder, PluginReview};
use fleetify_viewmodel::plugins::{self, promises};
use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle,
    Focusable, SharedString, Window,
};

use super::kit::{
    buttons, cross, dialog, follow_field, only_choice, over_part, points, title, wrong, Agree,
    Begun, Dialog, Frame, Parts,
};
use super::review::found_in;
use super::secrets::SecretField;
use crate::assets::{mono, Icon};
use crate::settings::parts::{line, GREEN};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::follow::Follower;
use crate::ui::icon::icon;
use crate::ui::text::label;

/// A plugin that can be installed, and where it is from.
#[derive(Clone)]
pub struct Offer {
    pub source_id: String,
    pub source_name: String,
    pub is_official: bool,
    pub path: String,
    pub manifest: PluginManifest,
}

pub struct InstallDialog {
    state: Entity<AppState>,
    focus: FocusHandle,
    follower: Follower,
    offer: Offer,
    secrets: Vec<SecretField>,
    is_busy: bool,
    error: Option<SharedString>,
    /// What is really in the plugin, once the backend found more than it says:
    /// the next press agrees to that.
    review: Option<PluginReview>,
}

impl InstallDialog {
    pub fn new(
        state: Entity<AppState>,
        offer: Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let secrets = offer.manifest.requires_secrets.iter();
        let secrets: Vec<_> = secrets
            .map(|about| SecretField::new(about.clone(), window, cx))
            .collect();
        for secret in &secrets {
            follow_field(&secret.field, Self::agree, window, cx);
        }
        Self {
            state,
            focus: cx.focus_handle(),
            follower: Follower::default(),
            offer,
            secrets,
            is_busy: false,
            error: None,
            review: None,
        }
    }

    fn head(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let offer = &self.offer;
        let dim = palette.dim();
        let name = format!("Install {}", plugins::title(&offer.manifest));
        let version = div()
            .flex_none()
            .font_family(mono(cx))
            .text_size(px(11.0))
            .text_color(palette.ghost())
            .child(label(format!("v{}", offer.manifest.version)));
        let name = div()
            .flex()
            .items_baseline()
            .gap(px(8.0))
            .mb(px(4.0))
            .child(title(name, palette))
            .child(version);
        let author = offer.manifest.author.as_ref();
        let author = author.map(|author| author.name.as_str());
        let author = author.filter(|name| !name.is_empty()).unwrap_or("Unknown");
        let source = div()
            .flex()
            .items_center()
            .gap(px(3.0))
            .when(offer.is_official, |source| {
                source
                    .text_color(gpui::rgb(GREEN))
                    .child(icon(Icon::ShieldCheck, 11.0))
            })
            .child(label(offer.source_name.clone()));
        let from = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(11.0))
            .text_color(dim)
            .child(label(format!("by {author}")))
            .child(div().text_color(palette.ghost()).child(label("·")))
            .child(source);
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.0))
            .child(div().min_w_0().child(name).child(from))
            .child(cross(palette, window, cx))
    }
}

/// A part of the dialog under its name.
fn part(name: &str, palette: Palette) -> Div {
    div().child(over_part(name, 10.0, palette.ghost()).mb(px(8.0)))
}

impl EventEmitter<DismissEvent> for InstallDialog {}

impl Focusable for InstallDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for InstallDialog {
    fn is_busy(&self, _: &App) -> bool {
        self.is_busy
    }

    fn is_filled(&self, cx: &App) -> bool {
        let is_typed = |secret: &SecretField| !secret.field.read(cx).value().is_empty();
        self.secrets.iter().any(is_typed)
    }

    fn follower(&mut self) -> &mut Follower {
        &mut self.follower
    }

    fn settle(&mut self, why: Option<SharedString>) {
        self.is_busy = false;
        self.error = why;
    }

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let secrets = self.secrets.iter().filter_map(|secret| {
            let value = secret.field.read(cx).value().to_string();
            (!value.is_empty()).then(|| (secret.about.key.clone(), value))
        });
        let mut shown = plugins::shown(&self.offer.manifest);
        shown.confirmed = self
            .review
            .as_ref()
            .map(|review| review.fingerprint.clone());
        let order = PluginOrder {
            source_id: self.offer.source_id.clone(),
            plugin_path: self.offer.path.clone(),
            secrets: secrets.collect(),
            shown,
        };
        self.is_busy = true;
        self.error = None;
        let store = self.state.read(cx).plugins.clone();
        let installed = store.update(cx, |store, cx| store.install(order, cx));
        let begun = Begun {
            fails: format!("Couldn't install {}", plugins::title(&self.offer.manifest)),
            overlays: self.state.read(cx).overlays.clone(),
            call: installed,
        };
        let later = |found: Option<_>| {
            found.map(|_| "It ships more than its listing shows. Install it again to look.")
        };
        begun.wait(later, window, cx, |this, found, cx| match found {
            None => cx.emit(DismissEvent),
            found => this.review = found,
        });
        cx.notify();
    }
}

impl Render for InstallDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const FRAME: Frame = Frame {
            width: 480.0,
            gap: 18.0,
            comes_in: true,
        };
        let palette = palette(window, cx);
        let mut parts = Parts::default();
        parts.extend([self.head(palette, window, cx).into_any_element()]);
        let brings = promises(&self.offer.manifest);
        if !brings.is_empty() {
            let brings = brings
                .into_iter()
                .map(|line| label(line).into_any_element());
            let brings = points(brings, [12.5, 1.7]).text_color(palette.high());
            let brings = part("This will add to your Fleet", palette).child(brings);
            parts.extend([brings.into_any_element()]);
        }
        if let Some(review) = &self.review {
            let review = found_in(review, FRAME.room(&self.state, window, cx), palette, cx);
            parts.extend([review.into_any_element()]);
        }
        // Each a part of its own, so that the one with the keyboard is in sight.
        let last = self.secrets.len().saturating_sub(1);
        for (nth, secret) in self.secrets.iter().enumerate() {
            let shown = secret.show(true, palette, window, cx);
            let shown = if nth == 0 {
                part("Required secrets", palette).child(shown)
            } else {
                div().child(shown)
            };
            // They are closer together than the parts are.
            let gap = if nth == last { 0.0 } else { 10.0 - FRAME.gap };
            parts.extend([shown.mb(px(gap)).into_any_element()]);
        }
        const ALL: &str = "All my projects";
        const MEANS: &str = "Every Fleet session, including projects you haven't opened yet";
        let scope = only_choice(ALL, MEANS, line(palette), palette);
        let scope = part("Activate for", palette).child(scope);
        parts.extend([scope.into_any_element()]);
        let error = self.error.clone().map(|why| wrong(why, 12.0));
        parts.extend(error.map(IntoElement::into_any_element));
        let agree = Agree {
            says: match (&self.review, self.is_busy) {
                (_, true) => "Installing…",
                (Some(_), false) => "Install anyway",
                (None, false) => "Install",
            },
            can: !self.is_busy,
            is_dangerous: false,
        };
        parts.extend([buttons(&agree, palette, window, cx).into_any_element()]);
        let focus = self.focus.clone();
        dialog(self, &FRAME, &focus, parts, window, cx)
    }
}
