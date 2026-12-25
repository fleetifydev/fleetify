//! What is installed (`installed/InstalledTab.tsx`).

use std::rc::Rc;
use std::time::Duration;

use fleetify_client::protocol::PluginInstall;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::plugins::{self, amount, components, scopes, Address, Plugins};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, FontWeight, Hsla, SharedString, Stateful, Window,
};
use gpui_base::motion::transition;

use super::card::Icons;
use super::connections::row_button;
use super::kit::{
    button, card, edge, hint, loading, mark_button, switch, words, wrong, Skin, CAUTION, FRESH,
};
use super::review::{backups, notices};
use super::{open_uninstall, tell_failure, PluginsPage};
use crate::assets::{mono, Icon};
use crate::settings::parts::{filled, line, RED};
use crate::theme::Palette;
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable};
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::picture::{tile, PluginIcon};
use crate::ui::rich::{rich, Look, Wrap};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// What a row says of a plugin.
pub struct Installed {
    id: String,
    address: Address,
    title: SharedString,
    picture: Option<PluginIcon>,
    /// Where it is active: the name of the place, and its folder.
    scopes: Vec<(SharedString, Option<SharedString>)>,
    /// How much is in it, and its version.
    about: SharedString,
    /// From which version to which it can be updated.
    update: Option<SharedString>,
    /// Whether the user should look at the update before it is put in.
    wants_a_look: bool,
    /// Why an update waits, or didn't work.
    held: Option<SharedString>,
    failure: Option<SharedString>,
    pub is_on: bool,
    /// Whether Fleetify keeps it installed.
    is_kept: bool,
    pub servers: Vec<String>,
}

impl Installed {
    pub fn of(install: &PluginInstall, known: &Plugins, icons: &mut Icons) -> Self {
        let update = known.update_for(install);
        let held = known.held(&install.id).filter(|_| update.is_some());
        let count = amount(components(&install.manifest.declares), "component");
        let failure = known.failure(&install.id);
        let scope = |(name, folder): (&str, Option<&str>)| {
            let folder = folder.map(|folder| folder.to_owned().into());
            (name.to_owned().into(), folder)
        };
        Self {
            id: install.id.clone(),
            address: Address::of_install(install),
            title: plugins::title(&install.manifest).to_owned().into(),
            picture: icons.of(install.manifest.icon.as_deref()),
            scopes: scopes(install).into_iter().map(scope).collect(),
            about: format!("{count} · v{}", install.version).into(),
            wants_a_look: held.is_some()
                || update.as_ref().is_some_and(|update| update.wants_a_look()),
            held: held.map(|why| format!("Update waiting for you: it {}", why.join("; ")).into()),
            update: update.map(|update| format!("v{} → v{}", install.version, update.to).into()),
            failure: failure.map(|why| format!("Update failed: {why}").into()),
            is_on: install.master_enabled,
            is_kept: known.is_kept(install),
            servers: install.mcp_servers.clone(),
        }
    }
}

impl PluginsPage {
    pub(super) fn installed(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const NONE: &str = "Nothing installed yet";
        const FIND: &str =
            "Go to Discover and pick something useful — an MCP, a skill, a workflow.";
        let store = self.store.read(cx);
        let has_installs = store.known().has_installs();
        let error = store.installs_error();
        if !has_installs && error.is_none() {
            return loading("Loading installed plugins…", palette);
        }
        let error = error.map(|why| wrong(why, 12.0).mb(px(10.0)));
        let notices = notices(&self.store, palette, window, cx);
        let backups = backups(&self.store, palette, cx);
        let page = div().children(notices).children(backups).children(error);
        if self.installed.is_empty() {
            let mark = div()
                .text_color(palette.ghost())
                .child(icon(Icon::Package, 14.0));
            let none = hint(Some(mark.into_any_element()), NONE, Some(FIND), palette);
            return page.children(has_installs.then_some(none));
        }
        let updates = self.installed.iter().filter(|row| row.update.is_some());
        let updates = updates.count();
        let updates = (updates > 0).then(|| self.updates(updates, palette, window, cx));
        let mut rows = Vec::with_capacity(self.installed.len());
        for (nth, row) in self.installed.iter().enumerate() {
            let is_last = nth + 1 == self.installed.len();
            rows.push(self.install(row, is_last, palette, window, cx));
        }
        page.child(card(palette).children(updates).children(rows))
    }

    /// How many can be updated, and the button that does it.
    fn updates(
        &self,
        count: usize,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = Skin::solid(6.0, palette);
        let all = button("Update all", skin, true, window, cx)
            .py(px(4.0))
            .px(px(12.0));
        let all = words(all, "Update all", 11.5, FontWeight::SEMIBOLD).on_click(
            cx.listener(|this, _, _, cx| this.store.update(cx, |store, cx| store.update_all(cx))),
        );
        div()
            .flex()
            .items_center()
            .justify_between()
            .py(px(10.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(edge(palette))
            .text_size(px(12.5))
            .text_color(palette.med())
            .child(label(format!("{} available", amount(count, "update"))))
            .child(all)
    }

    fn install(
        &self,
        row: &Rc<Installed>,
        is_last: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const FILLS: Duration = Duration::from_millis(80);
        // What is in the corner of the card.
        const CORNER: f32 = 9.0;
        window.with_id(SharedString::from(row.id.clone()), |window| {
            let hover = Hover::of("hover", window, cx);
            let fill = palette
                .srf()
                .opacity(if hover.is_on(cx) { 1.0 } else { 0.0 });
            let fill = palette.srf().opacity(0.0).blend(fill);
            let fill = faded("fill", fill, FILLS, window, cx);
            let focus = own_focus("focus", window, cx).tab_stop(true);
            let ring = own_ring(is_ringed(&focus, window, cx), CORNER, 0.0);
            let sight = self.scroll.follow(&focus, None, window, cx);
            let is_first = self
                .installed
                .first()
                .is_some_and(|first| Rc::ptr_eq(first, row) && first.update.is_none());
            let address = row.address.clone();
            pressable(SharedString::from(row.id.clone()), row.title.clone())
                .track_focus(&focus)
                .relative()
                .w_full()
                .gap(px(14.0))
                .py(px(14.0))
                .px(px(16.0))
                .when(is_first, |row| row.rounded_t(px(CORNER)))
                .when(is_last, |row| row.rounded_b(px(CORNER)))
                .when(!is_last, |row| row.border_b_1().border_color(edge(palette)))
                .bg(fill)
                .on_hover(hover.listen())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open(address.clone(), cx);
                }))
                .child(tile(row.picture.as_ref(), [30.0, 7.0, 18.0, 14.0], palette))
                .child(says(row, palette, window, cx))
                .children(self.controls(row, palette, window, cx))
                .children(sight)
                .children(ring)
                .into_any_element()
        })
    }

    /// What the user can do with a plugin without going to its page.
    fn controls(
        &self,
        row: &Rc<Installed>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        const ON: &str = "Plugin enabled — click to unmaterialise everywhere";
        const OFF: &str = "Plugin disabled — click to re-materialise";
        let is_on = row.is_on;
        let is_busy = self.store.read(cx).is_switching(&row.id);
        let (does, title) = if is_on {
            ("Disable plugin", ON)
        } else {
            ("Enable plugin", OFF)
        };
        let switches = switch(does, title, is_on, is_busy, window, cx);
        let switches = switches.on_click(cx.listener({
            let row = row.clone();
            move |this, _, window, cx| {
                cx.stop_propagation();
                if is_busy {
                    return;
                }
                let does = if is_on { "disable" } else { "enable" };
                let title = format!("Couldn't {does} {}", row.title);
                let id = row.id.clone();
                let done = this
                    .store
                    .update(cx, |store, cx| store.switch(id, !is_on, cx));
                tell_failure(&this.state, title, done, window, cx);
            }
        }));
        let mut all = vec![switches.into_any_element()];
        if is_on {
            let servers = &row.servers;
            all.extend(row_button(
                &self.connections,
                servers,
                &self.state,
                window,
                cx,
            ));
        }
        if row.update.is_some() {
            let update = update_button(row.wants_a_look, window, cx);
            let id = row.id.clone();
            let update = update.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.store
                    .update(cx, |store, cx| store.update(id.clone(), None, cx));
            }));
            all.push(update.into_any_element());
        }
        let address = row.address.clone();
        let opens = mark_button("Open detail", Icon::Settings, palette.dim(), window, cx);
        let opens = opens.on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open(address.clone(), cx);
        }));
        all.push(opens.into_any_element());
        if !row.is_kept {
            let red = gpui::rgb(RED).into();
            let id = row.id.clone();
            let removes = mark_button("Uninstall…", Icon::Trash2, red, window, cx);
            let removes = removes.on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let install = this.store.read(cx).known().install(&id).cloned();
                if let Some(install) = install {
                    open_uninstall(&this.state, &this.over, &install, window, cx);
                }
            }));
            all.push(removes.into_any_element());
        }
        all
    }
}

fn update_button(
    wants_a_look: bool,
    window: &mut Window,
    cx: &mut Context<PluginsPage>,
) -> Stateful<Div> {
    let fresh: Hsla = gpui::rgb(FRESH).into();
    let skin = Skin::still(fresh, None, Some(fresh.opacity(0.45)), 5.0);
    let update = button("Update", skin, true, window, cx)
        .py(px(3.0))
        .px(px(9.0));
    let title = if wants_a_look {
        "Review & update"
    } else {
        "Update"
    };
    words(titled(update, title), "Update", 11.0, FontWeight::SEMIBOLD)
}

/// A plugin's name, where it is active, and what there is to say of it.
fn says(
    row: &Installed,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<PluginsPage>,
) -> Div {
    const DIMS: Duration = Duration::from_millis(150);
    let title = div()
        .flex()
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.high())
        .child(label(row.title.clone()).cut());
    let shown = if row.is_on { 1.0 } else { 0.45 };
    let shown = transition("shown", shown, over(DIMS, easing::EASE), window, cx);
    let update = row.update.clone().map(|update| {
        div()
            .ml(px(8.0))
            .text_color(gpui::rgb(FRESH))
            .child(label(update))
    });
    let about = div()
        .flex()
        .text_size(px(11.0))
        .text_color(palette.ghost())
        .child(label(row.about.clone()))
        .children(update);
    let note = |text: &SharedString, color: u32| {
        let text = rich(vec![(text.clone(), Look::default())]).wrap(Wrap::Letters);
        div()
            .mt(px(3.0))
            .text_size(px(11.0))
            .text_color(gpui::rgb(color))
            .child(text)
    };
    div()
        .flex_1()
        .min_w_0()
        .child(high(17.55, title, palette).mb(px(4.0)))
        .child(places(row, palette, cx).opacity(shown))
        .child(high(16.5, about, palette).mt(px(4.0)))
        .children(row.held.as_ref().map(|why| note(why, CAUTION)))
        .children(row.failure.as_ref().map(|why| note(why, RED)))
}

/// Where a plugin is active.
fn places(row: &Installed, palette: Palette, cx: &Context<PluginsPage>) -> Div {
    const EVERYWHERE: &str = "Active in every project: per-project scopes aren't enforced yet";
    if row.scopes.is_empty() {
        let none = div()
            .flex()
            .text_size(px(11.5))
            .text_color(palette.dim())
            .child(label("No active scopes"));
        return high(17.25, none, palette);
    }
    let places = row.scopes.iter().enumerate().map(|(nth, (name, folder))| {
        let title = folder.clone().unwrap_or(EVERYWHERE.into());
        let place = div()
            .id(("place", nth))
            .flex()
            .min_w_0()
            .max_w_full()
            .items_center()
            .h(px(18.0))
            .pl(px(8.0))
            .pr(px(6.0))
            .rounded_full()
            .border_1()
            .border_color(line(palette))
            .bg(filled(palette))
            .font_family(mono(cx))
            .text_size(px(10.0))
            .text_color(palette.high())
            .child(label(name.clone()).cut());
        titled(place, title)
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .children(places)
}
