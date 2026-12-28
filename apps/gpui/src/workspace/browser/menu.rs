//! What the browser knows: the bookmarks with the pages that were visited, and
//! the dev servers.

use fleetify_viewmodel::workspace::browser::{target, Pages, Visit};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, Context, DismissEvent, Div, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, MouseDownEvent, SharedString, Stateful,
    WeakEntity, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::BrowserView;
use crate::assets::Icon;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::button::pressable;
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::menu::{coming_in, float, note, row, separator, Kind};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, paragraph};
use crate::workspace::quick_menu::At;

const TALLEST: f32 = 360.0;

/// Which of the menus it is.
#[derive(Clone, Copy, PartialEq)]
pub enum Known {
    Pages,
    Servers,
}

pub struct KnownMenu {
    browser: WeakEntity<BrowserView>,
    state: Entity<AppState>,
    which: Known,
    /// The bar that it is under, and the button that closes it itself.
    bar: At,
    button: At,
    /// Looks for a page, or takes a server's address.
    field: Entity<InputState>,
    /// The field for a server's address shows.
    is_adding: bool,
    scroll: SmoothScroll,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for KnownMenu {}

impl Focusable for KnownMenu {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.which {
            Known::Pages => self.field.read(cx).focus_handle(cx),
            Known::Servers => self.focus.clone(),
        }
    }
}

/// A row that leads to a page.
pub fn page_row(
    id: impl Into<gpui::ElementId>,
    title: SharedString,
    which: Option<Icon>,
    name: Div,
    host: Option<String>,
    palette: Palette,
) -> Stateful<Div> {
    let which = which.map(|which| {
        div()
            .flex_none()
            .text_color(palette.dim())
            .child(icon(which, 14.0))
    });
    let host = host.map(|host| {
        div()
            .flex_none()
            .max_w(gpui::relative(0.4))
            .text_size(px(12.5))
            .text_color(palette.dim())
            .child(label(host).cut())
    });
    pressable(id, title)
        .w_full()
        .gap(px(8.0))
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .text_size(px(13.5))
        .text_color(palette.fg(0.92))
        .hover(|row| row.bg(palette.fg(0.085)))
        .children(which)
        .child(div().flex().flex_1().min_w_0().child(name))
        .children(host)
}

impl KnownMenu {
    pub fn open(
        browser: WeakEntity<BrowserView>,
        state: &Entity<AppState>,
        which: Known,
        bar: At,
        button: At,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let hint = match which {
            Known::Pages => "Search",
            Known::Servers => "localhost:3000",
        };
        let menu = cx.new(|cx| {
            let field = field(hint, window, cx);
            cx.subscribe_in(
                &field,
                window,
                |this: &mut Self, field, event, window, cx| {
                    if this.is_adding && matches!(event, InputEvent::PressEnter { .. }) {
                        let typed = field.read(cx).value().to_string();
                        this.add_server(&typed, window, cx);
                    }
                    cx.notify();
                },
            )
            .detach();
            Self {
                browser,
                state: state.clone(),
                which,
                bar,
                button,
                field,
                is_adding: false,
                scroll: SmoothScroll::default(),
                focus: cx.focus_handle(),
            }
        });
        let overlays = state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        menu
    }

    fn add_server(&self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        if typed.trim().is_empty() {
            return;
        }
        let address = target(typed);
        cx.emit(DismissEvent);
        let browser = self.browser.clone();
        window.defer(cx, move |window, cx| {
            let _ = browser.update(cx, |browser, cx| {
                browser.browser.add_server(&browser.session, &address);
                browser.find_servers();
                browser.go(&address, window, cx);
            });
        });
    }

    /// Closes the menu, and opens a page.
    fn goes(
        &self,
        address: &str,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (menu, browser) = (cx.weak_entity(), self.browser.clone());
        let address = address.to_owned();
        move |_, window, cx| {
            let _ = menu.update(cx, |_, cx| cx.emit(DismissEvent));
            // After the menu gave the keyboard back.
            let (browser, address) = (browser.clone(), address.clone());
            window.defer(cx, move |window, cx| {
                let _ = browser.update(cx, |browser, cx| browser.go(&address, window, cx));
            });
        }
    }

    fn caption(says: &'static str, palette: Palette) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(26.0))
            .px(px(10.0))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.dim())
            .child(label(says))
            .into_any_element()
    }

    fn search(&self, which: Icon, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let shown = hinted(&self.field, palette.dim(), palette, cx);
        div()
            .flex_none()
            .px(px(2.0))
            .pt(px(2.0))
            .pb(px(5.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .h(px(28.0))
                    .px(px(9.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(palette.fg(0.22))
                    .bg(palette.fg(0.06))
                    .text_size(px(13.0))
                    .child(div().text_color(palette.dim()).child(icon(which, 13.0)))
                    .child(div().flex_1().min_w_0().child(shown)),
            )
            .into_any_element()
    }

    fn pages(&self, palette: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let query = self.field.read(cx).value().to_string();
        let remembered = self.state.read(cx).remembered.clone();
        let Some(browser) = self.browser.upgrade() else {
            return Vec::new();
        };
        let known = browser.read(cx).browser.pages(&remembered, &query);
        let Pages {
            bookmarks,
            recent,
            older,
        } = known;
        let mut rows = Vec::new();
        if !bookmarks.is_empty() {
            rows.push(Self::caption("Bookmarks", palette));
        }
        for address in &bookmarks {
            let title = SharedString::from(address.clone());
            let id = SharedString::from(format!("bookmark {address}"));
            let name = div().min_w_0().child(label(title.clone()).cut());
            let row = page_row(id, title, None, name, None, palette);
            // Its star comes first.
            let star = div()
                .flex_none()
                .text_color(palette.dim())
                .child(icon(Icon::Star, 13.0).filled());
            let row = div()
                .relative()
                .child(row.pl(px(31.0)).on_click(self.goes(address, cx)))
                .child(star.absolute().left(px(10.0)).top(px(8.5)));
            rows.push(row.into_any_element());
        }
        let is_empty = recent.is_empty() && older.is_empty();
        let parts: [(&str, Vec<Visit>); 2] = [("Last 7 days", recent), ("Older", older)];
        for (says, visits) in parts {
            if !visits.is_empty() {
                rows.push(Self::caption(says, palette));
            }
            for visit in visits {
                let title = SharedString::from(visit.title.clone());
                let id = SharedString::from(visit.address.clone());
                let name = div().min_w_0().child(label(title.clone()).cut());
                let row = page_row(id, title, Some(Icon::Globe), name, None, palette);
                let row = row.on_click(self.goes(&visit.address, cx));
                rows.push(row.into_any_element());
            }
        }
        if is_empty {
            rows.push(note("No history yet", palette).into_any_element());
        }
        rows
    }

    fn servers(&self, palette: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(browser) = self.browser.upgrade() else {
            return Vec::new();
        };
        let (servers, now) = {
            let browser = browser.read(cx);
            (browser.servers.clone(), browser.typed(cx))
        };
        let mut rows = vec![Self::caption("Servers", palette)];
        if servers.is_empty() {
            let says = "No dev server found yet. Start one in the terminal, or add its address.";
            let says = div()
                .px(px(10.0))
                .py(px(6.0))
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(paragraph(says));
            rows.push(says.into_any_element());
        }
        for server in servers {
            let is_shown = server.address.trim_end_matches('/') == now.trim_end_matches('/');
            let dot = div()
                .flex_none()
                .size(px(7.0))
                .rounded_full()
                .bg(if is_shown {
                    gpui::rgb(0x003f_b950).into()
                } else {
                    palette.fg(0.3)
                });
            let id = SharedString::from(server.address.clone());
            let name = div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(8.0))
                .child(dot)
                .child(div().min_w_0().child(label(server.name.clone()).cut()));
            let host = Some(server.host.clone());
            let row = page_row(id, server.name.into(), None, name, host, palette);
            let row = row.on_click(self.goes(&server.address, cx));
            rows.push(row.into_any_element());
        }
        rows.push(separator(Kind::Words, palette).into_any_element());
        if self.is_adding {
            rows.push(self.search(Icon::Server, palette, cx));
        } else {
            let this = cx.weak_entity();
            let add = row(Kind::Words, "Add server").on_press(move |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.is_adding = true;
                    let field = this.field.read(cx).focus_handle(cx);
                    // It has a place once it was drawn.
                    window.on_next_frame(move |window, cx| field.focus(window, cx));
                    cx.notify();
                });
            });
            rows.push(add.into_any_element());
        }
        rows
    }
}

impl Render for KnownMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (search, rows) = match self.which {
            Known::Pages => {
                let search = self.search(Icon::Search, palette, cx);
                (Some(search), self.pages(palette, cx))
            }
            Known::Servers => (None, self.servers(palette, cx)),
        };
        let bar = self.bar.get();
        let (edge, view) = (px(8.0), window.viewport_size());
        let (left, width) = match self.which {
            // From the left end of the address.
            Known::Pages => (bar.left() + px(10.0), px(300.0)),
            Known::Servers => {
                // As wide as its words, where there are no servers.
                let has_servers = self
                    .browser
                    .upgrade()
                    .is_some_and(|browser| !browser.read(cx).servers.is_empty());
                let width = px(if has_servers { 300.0 } else { 400.0 });
                (bar.right() - px(40.0) - width, width)
            }
        };
        let left = left.min(view.width - width - edge).max(edge);
        let button = self.button.clone();
        let rows = self
            .scroll
            .area("known", window, cx)
            .max_h(px(TALLEST - 10.0))
            .children(rows);
        let menu = float("known menu", palette)
            .role(gpui::Role::Menu)
            .track_focus(&self.focus)
            .top(bar.top() + px(40.0))
            .left(left)
            .w(width)
            .p(px(5.0))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !button.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                if std::mem::take(&mut this.is_adding) {
                    this.focus.focus(window, cx);
                    cx.notify();
                } else {
                    cx.emit(DismissEvent);
                }
            }))
            .children(search)
            .child(rows);
        coming_in("known menu coming", menu)
    }
}
