//! What something is called, and the slug its files are named by.

use fleetify_viewmodel::library::{slug_of, Names};
use gpui::{prelude::*, App, Context, Entity, FocusHandle, Focusable, Window};
use gpui_base::input::{InputEvent, InputState};

use super::kit::{column, leading, named, remark, show_field, DANGER};
use crate::theme::palette;
use crate::ui::field::field;

pub struct NameFields {
    name: Entity<InputState>,
    slug: Entity<InputState>,
    /// The slug is made of the name until the user writes one.
    follows: bool,
}

impl Focusable for NameFields {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl NameFields {
    /// With `names` in them, whose slug stays once they are saved.
    pub fn new(
        hint: String,
        names: &Names,
        is_saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut filled = |hint: String, text: &str| {
            let field = field(hint, window, cx);
            field.update(cx, |field, cx| {
                field.set_value(text.to_owned(), window, cx);
            });
            field
        };
        let name = filled(hint, &names.name);
        let slug = filled(String::new(), &names.slug);
        slug.update(cx, |slug, cx| slug.set_disabled(is_saved, cx));
        cx.subscribe_in(&name, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.follow(window, cx);
            }
        })
        .detach();
        cx.subscribe(&slug, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                let names = this.names(cx);
                this.follows &= names.slug == slug_of(&names.name);
                cx.notify();
            }
        })
        .detach();
        Self {
            name,
            slug,
            follows: !is_saved,
        }
    }

    pub fn names(&self, cx: &App) -> Names {
        Names {
            name: self.name.read(cx).value().to_string(),
            slug: self.slug.read(cx).value().to_string(),
        }
    }

    pub fn rename(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |field, cx| {
            field.set_value(name.to_owned(), window, cx);
        });
        self.follow(window, cx);
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.follows {
            let names = self.names(cx);
            let slug = slug_of(&names.name);
            if slug != names.slug {
                self.slug
                    .update(cx, |field, cx| field.set_value(slug, window, cx));
            }
        }
        cx.notify();
    }
}

impl Render for NameFields {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const WRONG: &str = "Must match ^[a-z0-9][a-z0-9-]*$";
        let palette = palette(window, cx);
        let red = gpui::rgb(DANGER).into();
        let is_wrong = self.names(cx).has_wrong_slug();
        let name = show_field(&self.name, false, None, palette, cx);
        let slug = show_field(&self.slug, false, is_wrong.then_some(red), palette, cx);
        let name = named("Name", "", name, palette);
        let slug = named("Slug", "lowercase, digits, hyphens", slug, palette)
            .children(is_wrong.then(|| remark(WRONG, red)));
        let slug = if self.slug.read(cx).is_editable() {
            leading(slug, self.slug.focus_handle(cx))
        } else {
            slug
        };
        column()
            .child(leading(name, self.name.focus_handle(cx)))
            .child(slug)
    }
}
