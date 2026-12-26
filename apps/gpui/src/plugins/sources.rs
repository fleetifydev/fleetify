//! Where plugins come from (`sources/SourcesTab.tsx`).

use fleetify_client::protocol::PluginSource;
use fleetify_viewmodel::plugins::web_address;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, FontWeight, SharedString, Window};

use super::kit::{
    button, card, edge, loading, mark_button, switch, web_link, words, wrong, Skin, TURNS,
};
use super::source_dialog::SourceDialog;
use super::{tell_failure, PluginsPage};
use crate::assets::{mono, Icon};
use crate::settings::parts::{small_text, GREEN, RED};
use crate::theme::Palette;
use crate::ui::dialog::Question;
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::mark::turning;
use crate::ui::rich::{rich, Frame, Look};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

impl PluginsPage {
    pub(super) fn sources(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let store = self.store.read(cx);
        let error = store.sources_error();
        let (is_known, is_reading) = (store.known().has_sources(), error.is_none());
        let all = store.known().sources().to_vec();
        let add = button("Add source", Skin::solid(7.0, palette), true, window, cx)
            .gap(px(5.0))
            .py(px(6.0))
            .px(px(12.0))
            .child(icon(Icon::Plus, 12.0));
        let add = words(add, "Add source", 12.5, FontWeight::SEMIBOLD)
            .on_click(cx.listener(|this, _, window, cx| this.add_source(window, cx)));
        let page = div()
            .child(div().flex().justify_end().mb(px(14.0)).child(add))
            .children(error.map(|why| wrong(why, 12.0).mb(px(14.0))));
        if !is_known {
            return page.children(is_reading.then(|| loading("Loading sources…", palette)));
        }
        let mut rows = Vec::with_capacity(all.len());
        for (nth, source) in all.iter().enumerate() {
            let is_last = nth + 1 == all.len();
            rows.push(self.source(source, is_last, palette, window, cx));
        }
        let none = all.is_empty().then(|| no_sources(palette, cx));
        page.child(card(palette).children(none).children(rows))
    }

    fn add_source(&self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| SourceDialog::new(self.state.clone(), window, cx));
        self.over
            .update(cx, |over, cx| over.open_dialog(&dialog, window, cx));
    }

    fn source(
        &self,
        source: &PluginSource,
        is_last: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(source.id.clone());
        window.with_id(id.clone(), |window| {
            let says = self.about_source(source, palette, window, cx);
            let controls = self.source_controls(source, palette, window, cx);
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(14.0))
                .py(px(14.0))
                .px(px(16.0))
                .when(!is_last, |row| row.border_b_1().border_color(edge(palette)))
                .child(says)
                .children(controls)
                .into_any_element()
        })
    }

    fn about_source(
        &self,
        source: &PluginSource,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const OFFICIAL: &str = "Fleet Official — verified source";
        let mark = source.is_official.then(|| {
            let mark = div()
                .id("official")
                .flex_none()
                .text_color(gpui::rgb(GREEN))
                .child(icon(Icon::ShieldCheck, 13.0).stroke(2.2));
            titled(mark, OFFICIAL)
        });
        let name = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .child(label(source.name.clone()).cut())
            .children(mark);
        let about = source.description.clone().filter(|text| !text.is_empty());
        let about = about.map(|about| {
            let about = div()
                .flex()
                .text_size(px(12.0))
                .text_color(palette.low())
                .child(label(about).cut());
            high(18.0, about, palette).mt(px(3.0))
        });
        let place = div()
            .flex()
            .mt(px(4.0))
            .font_family(mono(cx))
            .text_size(px(11.0))
            .text_color(palette.ghost());
        let url = label(source.repo_url.clone()).cut();
        let place = match web_address(&source.repo_url) {
            Some(to) => place.child(
                web_link(source.repo_url.clone(), to, window, cx)
                    .min_w_0()
                    .gap(px(4.0))
                    .text_color(palette.ghost())
                    .child(url)
                    .child(icon(Icon::ExternalLink, 9.0)),
            ),
            None => place.child(url),
        };
        div()
            .flex_1()
            .min_w_0()
            .child(high(17.55, name, palette))
            .children(about)
            .child(place)
    }

    fn source_controls(
        &self,
        source: &PluginSource,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (id, name) = (source.id.clone(), source.name.clone());
        let is_on = source.enabled;
        let title = if is_on { "Enabled" } else { "Disabled" };
        let switches = switch(title, title, is_on, false, window, cx);
        let switches = switches.on_click(cx.listener({
            let (id, name) = (id.clone(), name.clone());
            move |this, _, window, cx| {
                let does = if is_on { "disable" } else { "enable" };
                let title = format!("Couldn't {does} “{name}”");
                let id = id.clone();
                let done = this
                    .store
                    .update(cx, |store, cx| store.enable_source(id, !is_on, cx));
                tell_failure(&this.state, title, done, window, cx);
            }
        }));
        let is_refreshing = self.store.read(cx).is_refreshing(&id);
        const REFRESH: &str = "Refresh catalog";
        let skin = Skin::still(palette.dim(), None, None, 5.0);
        let mark = Icon::RefreshCw;
        let mark = if is_refreshing {
            turning(mark, 12.0, palette.dim(), TURNS).into_any_element()
        } else {
            icon(mark, 12.0).into_any_element()
        };
        let refreshes = button(REFRESH, skin, !is_refreshing, window, cx);
        let refreshes =
            titled(refreshes, REFRESH)
                .size(px(24.0))
                .child(mark)
                .when(!is_refreshing, |button| {
                    let (id, name) = (id.clone(), name.clone());
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        let title = format!("Couldn't refresh “{name}”");
                        let id = id.clone();
                        let done = this
                            .store
                            .update(cx, |store, cx| store.refresh_source(&id, cx));
                        tell_failure(&this.state, title, done, window, cx);
                    }))
                });
        let mut all = vec![switches.into_any_element(), refreshes.into_any_element()];
        if !source.is_official {
            let red = gpui::rgb(RED).into();
            let removes = mark_button("Delete source", Icon::Trash2, red, window, cx);
            let removes = removes.on_click(cx.listener(move |this, _, window, cx| {
                this.remove_source(id.clone(), &name, window, cx);
            }));
            all.push(removes.into_any_element());
        }
        all
    }

    fn remove_source(&self, id: String, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        const STAYS: &str = "Plugins from this source will remain installed but updates will stop.";
        let question = Question {
            title: format!("Remove the source “{name}”?").into(),
            message: Some(STAYS.into()),
            agree: "Remove".into(),
            is_destructive: true,
            ..Question::default()
        };
        let (state, store) = (self.state.clone(), self.store.clone());
        let title = format!("Couldn't remove “{name}”");
        let overlays = self.state.read(cx).overlays.clone();
        let remove = move |_, window: &mut Window, cx: &mut gpui::App| {
            let done = store.update(cx, |store, cx| store.remove_source(id, cx));
            tell_failure(&state, title, done, window, cx);
        };
        overlays.update(cx, |overlays, cx| {
            overlays.ask(question, remove, window, cx);
        });
    }
}

/// What shows in place of the sources when there are none.
fn no_sources(palette: Palette, cx: &Context<PluginsPage>) -> Div {
    let strong = Look {
        weight: Some(FontWeight::BOLD),
        ..Look::default()
    };
    let file = Look {
        family: Some(mono(cx)),
        scale: Some(0.92),
        color: Some(palette.med()),
        framed: Some(Frame {
            background: palette.srf(),
            border: None,
            radius: 3.0,
            beside: 5.0,
            above: 1.0,
        }),
        ..Look::default()
    };
    let how = vec![
        ("Click ".into(), Look::default()),
        ("Add source".into(), strong),
        (
            " to point Fleet at a GitHub repo containing a ".into(),
            Look::default(),
        ),
        ("plugins.json".into(), file),
        (".".into(), Look::default()),
    ];
    div()
        .flex()
        .flex_col()
        .items_center()
        .py(px(24.0))
        .px(px(16.0))
        .text_color(palette.low())
        .child(small_text("No sources configured.", palette.low()).text_size(px(12.5)))
        .child(
            div()
                .mt(px(4.0))
                .text_size(px(11.5))
                .text_color(palette.ghost())
                .child(rich(how)),
        )
}
