//! The library (`library-page.tsx`): what the user wrote for the agents, and
//! what the installed plugins bring.

mod agents;
mod body;
mod files;
mod hook_dialog;
mod item_dialog;
mod kit;
mod names;
mod row;
mod rule_dialog;
mod scope;
mod store;

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

use fleetify_client::protocol::{LibraryItem, LibraryKind};
use fleetify_desktop::system;
use fleetify_viewmodel::library::{is_found, kind_name, Section};
use fleetify_viewmodel::navigation::Page;
use gpui::{
    div, prelude::*, px, relative, AnyElement, AsyncWindowContext, ClipboardItem, Context, Div,
    Entity, FontWeight, Image, ManagedView, Pixels, SharedString, Window,
};
use gpui_base::input::InputState;

use self::hook_dialog::HookDialog;
use self::item_dialog::ItemDialog;
use self::kit::{high, text_field, DANGER};
use self::row::{Pick, LOOK};
use self::rule_dialog::RuleDialog;
pub use self::store::LibraryStore;
use crate::assets::{mono, Icon};
use crate::overlays::Overlays;
use crate::settings::parts::{line, small_text};
use crate::settings::tools::press;
use crate::settings::Tab;
use crate::sidebar::{PageSidebar, SideRow};
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::actions::Actions;
use crate::ui::dashes::dashed;
use crate::ui::dialog::Question;
use crate::ui::field::hinted;
use crate::ui::icon::icon;
use crate::ui::picture::plugin_icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};
use crate::ui::{in_turn, nudged};

fn mark(section: Section) -> Icon {
    match section {
        Section::Prompts => Icon::FileText,
        Section::Skills => Icon::Sparkles,
        Section::Subagents => Icon::Bot,
        Section::Hooks => Icon::Webhook,
        Section::Rules => Icon::ScrollText,
        Section::Workflows => Icon::Workflow,
        Section::Templates => Icon::LayoutTemplate,
        Section::Mcp => Icon::Cable,
    }
}

pub struct LibraryPage {
    state: Entity<AppState>,
    store: Entity<LibraryStore>,
    shows: Section,
    /// What the items of a section are looked for by. It stays while the user
    /// goes from one list to another.
    query: Entity<InputState>,
    /// The menus of the items, by their ids.
    menus: HashMap<String, Actions<Pick>>,
    /// The icons of the plugins, by their ids.
    icons: HashMap<String, Arc<Image>>,
    sidebar: PageSidebar,
    scroll: SmoothScroll,
}

impl LibraryPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = state.read(cx).library.clone();
        store.update(cx, LibraryStore::read);
        cx.observe(&store, |this, _, cx| this.follow(cx)).detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let mut page = Self {
            sidebar: PageSidebar::new(state.clone(), "Library", false, cx),
            state,
            store,
            shows: Section::default(),
            query: text_field("", "", window, cx),
            menus: HashMap::new(),
            icons: HashMap::new(),
            scroll: SmoothScroll::default(),
        };
        page.show(Section::default(), window, cx);
        page.follow(cx);
        page
    }

    /// Looks at what is known now.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let known = self.store.read(cx).known();
        self.menus.retain(|id, _| known.item(id).is_some());
        let plugins = known.contributors(Section::Workflows).into_iter();
        let icons = plugins.filter_map(|(plugin, _)| {
            let icon = plugin_icon(plugin.manifest.icon.as_deref()?)?;
            Some((plugin.id.clone(), icon))
        });
        self.icons = icons.collect();
        cx.notify();
    }

    fn show(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.shows = section;
        self.query.update(cx, |query, cx| match section.kind() {
            Some(kind) => {
                let hint = format!("Search {}s by name…", kind_name(kind));
                query.set_placeholder(hint, window, cx);
            }
            None => query.set_value("", window, cx),
        });
        cx.notify();
    }

    /// What the items are looked for by.
    fn query(&self, cx: &Context<Self>) -> SharedString {
        self.query.read(cx).value()
    }

    /// Opens the form of something new, or of `item`.
    fn write(
        &self,
        kind: LibraryKind,
        item: Option<&LibraryItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (state, store) = (self.state.clone(), self.store.clone());
        match kind {
            LibraryKind::Rule => {
                let dialog = cx.new(|cx| RuleDialog::new(state, store, item, window, cx));
                self.open(&dialog, window, cx);
            }
            LibraryKind::Hook => {
                let dialog = cx.new(|cx| HookDialog::new(state, store, item, window, cx));
                self.open(&dialog, window, cx);
            }
            _ => {
                let dialog = cx.new(|cx| ItemDialog::new(state, store, kind, item, window, cx));
                self.open(&dialog, window, cx);
            }
        }
    }

    fn open<M: ManagedView>(
        &self,
        dialog: &Entity<M>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_dialog(dialog, window, cx));
    }

    fn turn_menu(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(item) = store.known().item(id) else {
            return;
        };
        let items = Pick::items(item);
        let (this, of) = (cx.weak_entity(), id.to_owned());
        let run = move |pick, window: &mut Window, cx: &mut gpui::App| {
            let _ = this.update(cx, |this, cx| this.act(&of, pick, window, cx));
        };
        let state = self.state.clone();
        let menu = self.menus.entry(id.to_owned()).or_default();
        let kept: (fn(&mut Self) -> &mut _, _) = (|this| &mut this.menus, id.to_owned());
        menu.turn((&state, LOOK), items, kept, run, window, cx);
    }

    fn act(&mut self, id: &str, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        // It may be gone since the menu opened.
        let item = self.store.read(cx).known().item(id);
        let Some(item) = item.cloned() else { return };
        let path = item.primary_path.clone().unwrap_or_default();
        match pick {
            Pick::Reveal => {
                let shown = system::show_item_in_folder(path);
                self.hand_over(shown, "Couldn't open the file's location", window, cx);
            }
            Pick::Open => {
                let opened = system::open_path(path);
                self.hand_over(opened, "Couldn't open the file", window, cx);
            }
            Pick::Copy => cx.write_to_clipboard(ClipboardItem::new_string(path)),
            Pick::Edit => self.write(item.kind, Some(&item), window, cx),
            Pick::Delete => self.ask_to_delete(&item, window, cx),
        }
    }

    /// Has another program take a file, and says so if none does.
    fn hand_over(
        &self,
        call: impl Future<Output = serde_json::Value> + Send + 'static,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = self.store.read(cx).runtime().spawn(call);
        let overlays = self.state.read(cx).overlays.clone();
        let handed = window.spawn(cx, async move |cx| {
            let why = match done.await {
                Ok(answer) if answer["ok"] == true => return,
                Ok(answer) => answer["error"].as_str().unwrap_or_default().to_owned(),
                Err(error) => error.to_string(),
            };
            tell(&overlays, title, why, cx);
        });
        handed.detach();
    }

    fn ask_to_delete(&self, item: &LibraryItem, window: &mut Window, cx: &mut Context<Self>) {
        const GOES: &str = "What it wrote for your agents goes too.";
        let (id, name) = (item.id.clone(), item.name.clone());
        let question = Question {
            title: format!("Delete {} “{name}”?", kind_name(item.kind)).into(),
            message: Some(GOES.into()),
            agree: "Delete".into(),
            is_destructive: true,
            ..Question::default()
        };
        let overlays = self.state.read(cx).overlays.clone();
        let (store, tells) = (self.store.clone(), overlays.clone());
        let delete = move |_, window: &mut Window, cx: &mut gpui::App| {
            let removed = store.update(cx, |store, cx| store.remove(id, cx));
            let deleted = window.spawn(cx, async move |cx| {
                let Err(why) = removed.await else { return };
                tell(&tells, format!("Couldn't delete “{name}”"), why, cx);
            });
            deleted.detach();
        };
        overlays.update(cx, |overlays, cx| {
            overlays.ask(question, delete, window, cx);
        });
    }

    fn sidebar(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = Section::ALL.map(|section| {
            let count = self.store.read(cx).known().count(section);
            SideRow::new(section.name(), icon(mark(section), 16.0).into_any_element())
                .active(section == self.shows)
                .count(count)
                .show(palette, window, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.show(section, window, cx)))
        });
        self.sidebar.show(rows.into(), palette, window, cx)
    }

    /// The section's name, with how much it has, and what it is for.
    fn head(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let count = self.store.read(cx).known().count(self.shows);
        let count = div()
            .flex()
            .font_family(mono(cx))
            .text_size(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.dim())
            // On the line that the name stands on.
            .mb(px(4.0))
            .child(label(count.to_string()).spacing(-0.022 * 24.0 / 14.0));
        let name = div()
            .flex()
            .items_end()
            .gap(px(12.0))
            .mb(px(6.0))
            .text_size(px(24.0))
            .line_height(relative(1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label(self.shows.name()).spacing(-0.022))
            .child(count);
        let about = small_text(self.shows.about(), palette.low()).text_size(px(12.5));
        let about = high(18.75, about, palette).mb(px(24.0));
        div().child(name).child(about)
    }

    /// The field to look for items with.
    fn search(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mark = div()
            .absolute()
            .left(px(10.0))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .text_color(palette.dim())
            .child(icon(Icon::Search, 13.0));
        let clear = (!self.query(cx).is_empty()).then(|| {
            let clear = press("Clear search", [2.0, 0.0], true, window, cx)
                .text_color(palette.dim())
                .child(icon(Icon::X, 13.0))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.query.update(cx, |query, cx| {
                        query.set_value("", window, cx);
                        query.focus(window, cx);
                    });
                    cx.notify();
                }));
            div()
                .absolute()
                .right(px(7.0))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(clear)
        });
        let query = self.query.clone();
        let hint = palette.high().opacity(0.5);
        div()
            .relative()
            .mb(px(12.0))
            .py(px(7.0))
            .pl(px(30.0))
            .pr(px(28.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(12.5))
            .text_color(palette.high())
            .cursor_text()
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                query.update(cx, |query, cx| query.focus(window, cx));
            })
            .child(high(18.75, hinted(&self.query, hint, palette, cx), palette))
            .child(mark)
            .children(clear)
    }

    /// The items of a kind, with what makes a new one over them.
    fn items(
        &mut self,
        kind: LibraryKind,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let store = self.store.read(cx);
        let (known, error) = (store.known(), store.error());
        let is_listed = known.is_listed();
        let all: Vec<_> = known.of_kind(kind).into_iter().cloned().collect();
        let new = press("New", [7.0, 0.0], true, window, cx)
            .gap(px(6.0))
            .py(px(5.0))
            .px(px(11.0))
            .bg(palette.high())
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(palette.theme.color.surface.card))
            .child(icon(Icon::Plus, 13.0))
            .child(label("New"))
            .on_click(cx.listener(move |this, _, window, cx| this.write(kind, None, window, cx)));
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .mb(px(12.0))
            .child(
                div()
                    .flex()
                    .mb(px(10.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.dim())
                    .child(label("ITEMS").spacing(0.06)),
            )
            .child(new);
        let kinds = format!("{}s", kind_name(kind));
        let query = self.query(cx);
        let search = (!all.is_empty()).then(|| self.search(palette, window, cx));
        let has_some = !all.is_empty();
        let mut rows = Vec::with_capacity(all.len());
        for item in all.iter().filter(|item| is_found(item, &query)) {
            rows.push(self.row(item, window, cx));
        }
        let none = if !rows.is_empty() || !is_listed {
            // Nothing is known to be missing before it is read.
            None
        } else if has_some {
            Some(format!("No {kinds} match “{query}”."))
        } else {
            Some(format!("No {kinds} yet — create one or install a plugin."))
        };
        div()
            .child(head)
            .children(error.map(|why| wrong(why, palette)))
            .children(search)
            .children(none.map(|none| {
                nothing(palette)
                    .p(px(24.0))
                    .text_size(px(12.5))
                    .child(label(none).cut())
            }))
            .child(div().flex().flex_col().gap(px(8.0)).children(rows))
    }

    /// The plugins that bring workflows.
    fn plugins(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let store = self.store.read(cx);
        let error = store.plugins_error().map(|why| wrong(why, palette));
        let all = store.known().contributors(self.shows);
        let all: Vec<_> = all
            .into_iter()
            .map(|(plugin, count)| (plugin.clone(), count))
            .collect();
        if !store.known().has_plugins() {
            let loading = error.is_none().then(|| {
                div()
                    .flex()
                    .justify_center()
                    .py(px(60.0))
                    .px(px(20.0))
                    .text_size(px(12.5))
                    .text_color(palette.low())
                    .child(label("Loading installed plugins…"))
            });
            return div().children(error).children(loading);
        }
        if all.is_empty() {
            let kinds = self.shows.name().to_lowercase();
            let state = self.state.clone();
            let browse = lead("Browse plugins", palette, window, cx).on_click(move |_, _, cx| {
                state.update(cx, |state, cx| state.lead_to(Page::Plugins, cx));
            });
            let notice = notice(
                Icon::Package,
                format!("No {kinds} installed yet."),
                format!(
                    "Install a plugin from Plugins that ships {kinds} and they'll appear here \
                     automatically."
                ),
                browse,
                palette,
            );
            return div().children(error).child(notice);
        }
        let rows: Vec<_> = all
            .iter()
            .map(|(plugin, count)| self.plugin(plugin, *count, window, cx))
            .collect();
        div()
            .children(error)
            .child(div().flex().flex_col().gap(px(8.0)).children(rows))
    }

    /// Where the MCP servers are instead.
    fn servers(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ABOUT: &str = "MCP servers are shared across every agent. Add, edit, and \
                             authenticate them in Settings → Tools & MCPs.";
        let state = self.state.clone();
        let manage = lead("Manage in Settings", palette, window, cx).on_click(move |_, _, cx| {
            state.update(cx, |state, cx| state.open_settings(Tab::Tools, cx));
        });
        notice(
            Icon::Cable,
            "MCP servers live in Settings",
            ABOUT,
            manage,
            palette,
        )
    }
}

/// Says that something went wrong, also once the library is closed.
fn tell(
    overlays: &Entity<Overlays>,
    title: impl Into<SharedString>,
    why: String,
    cx: &mut AsyncWindowContext,
) {
    // It fails only without the window, and then nobody can be told.
    let _ = cx.update(|window, cx| {
        overlays.update(cx, |overlays, cx| overlays.tell(title, why, window, cx));
    });
}

/// What went wrong the last time that something was read.
fn wrong(why: SharedString, palette: Palette) -> Div {
    small_text(why, gpui::rgb(DANGER).into())
        .mb(px(12.0))
        .py(px(8.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
}

/// The box that shows in place of a list with nothing in it.
fn nothing(palette: Palette) -> Div {
    dashed(div(), 10.0, line(palette))
        .flex()
        .flex_col()
        .items_center()
        .text_color(palette.low())
}

/// The same, with what can be done about it.
fn notice(
    mark: Icon,
    title: impl Into<SharedString>,
    about: impl Into<SharedString>,
    leads: impl IntoElement,
    palette: Palette,
) -> Div {
    /// How wide its text can be.
    const ABOUT: Pixels = px(380.0);
    let mark = div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(40.0))
        .mb(px(14.0))
        .rounded_full()
        .bg(palette.srf())
        .text_color(palette.dim())
        .child(icon(mark, 18.0));
    nothing(palette)
        .py(px(32.0))
        .px(px(24.0))
        .child(mark)
        .child(
            div()
                .flex()
                .mb(px(6.0))
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(label(title)),
        )
        .child(
            div()
                .w_full()
                .max_w(ABOUT)
                .mb(px(16.0))
                .text_size(px(12.5))
                .line_height(relative(1.5))
                .text_center()
                .child(paragraph(about).within(ABOUT)),
        )
        .child(leads)
}

/// A button that leads out of the library.
fn lead(
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<LibraryPage>,
) -> gpui::Stateful<Div> {
    press(name, [7.0, 0.0], true, window, cx)
        .py(px(6.0))
        .px(px(14.0))
        .bg(palette.high())
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(palette.theme.color.surface.card))
        .child(label(name))
}

impl Render for LibraryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let sidebar = self.sidebar(palette, window, cx);
        let section: AnyElement = match (self.shows, self.shows.kind()) {
            (_, Some(kind)) => self.items(kind, palette, window, cx).into_any_element(),
            (Section::Mcp, None) => self.servers(palette, window, cx).into_any_element(),
            (_, None) => self.plugins(palette, window, cx).into_any_element(),
        };
        let content = div()
            .w_full()
            .max_w(px(760.0))
            .mx_auto()
            .pt(px(8.0))
            .px(px(40.0))
            .pb(px(56.0))
            .child(self.head(palette, cx))
            .child(section);
        let area = self.scroll.area("library", window, cx).child(content);
        let page = self.scroll.with_thumb("library", area, palette);
        nudged().flex().child(sidebar).child(
            in_turn(1)
                .flex_1()
                .min_w_0()
                .h_full()
                .pr(px(8.0))
                .flex()
                .child(page.flex_1().min_w_0().h_full()),
        )
    }
}
