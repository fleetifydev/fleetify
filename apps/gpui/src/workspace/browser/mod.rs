//! Web pages beside a chat (`workspace/views/browser-view.tsx`). This window
//! can't hold a web page so far, so that a page opens in the user's own browser
//! (docs/native/adr/0008-webview-strategy.md); what leads to one is here.

mod menu;

use std::rc::Rc;

use fleetify_host::browser::{refusal, Browser};
use fleetify_viewmodel::workspace::browser::{
    host_of, is_address, target, Address, BrowserSettings, DevServer, Visit,
};
use fleetify_viewmodel::workspace::View;
use gpui::{
    deferred, div, prelude::*, px, ClipboardItem, Context, DismissEvent, Div, Entity, Focusable,
    FontWeight, MouseButton, SharedString, Stateful, Window,
};
use gpui_base::input::{Escape, InputEvent, InputState};

use super::quick_menu::{self, placed, At, Entry, QuickMenu, Spot};
use super::tasks::measured;
use super::{empty, icon_of};
use crate::assets::Icon;
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::field::{field, hinted};
use crate::ui::icon::icon;
use crate::ui::menu::float_shadows;
use crate::ui::motion::Hover;
use crate::ui::text::{label, lettered};
use crate::ui::tooltip::titled;
use menu::{Known, KnownMenu};

/// Narrower than this, the bar has no room for what is rarely used.
const ROOMY: f32 = 360.0;
/// How wide the menu of what can be done is.
const MORE: f32 = 248.0;

pub struct BrowserView {
    state: Entity<AppState>,
    session: String,
    browser: Browser,
    settings: BrowserSettings,
    address: Entity<InputState>,
    /// The user typed there since the keyboard came.
    is_typing: bool,
    /// Visited pages that fit what is typed.
    suggested: Vec<Visit>,
    /// The page that was opened last.
    opened: Option<String>,
    /// Why one wasn't.
    trouble: Option<&'static str>,
    servers: Vec<DevServer>,
    known: Option<(Known, Entity<KnownMenu>)>,
    more: Option<Entity<QuickMenu>>,
    pages_at: At,
    servers_at: At,
    more_at: At,
    bar_at: At,
    width: f32,
}

impl BrowserView {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address = field("Search or enter URL", window, cx);
        cx.subscribe_in(&address, window, Self::address_changed)
            .detach();
        let own = state.read(cx);
        let (browser, settings) = (own.browser.clone(), own.remembered.get().browser);
        let mut this = Self {
            state,
            session: session.to_owned(),
            browser,
            settings,
            address,
            is_typing: false,
            suggested: Vec::new(),
            opened: None,
            trouble: None,
            servers: Vec::new(),
            known: None,
            more: None,
            pages_at: At::default(),
            servers_at: At::default(),
            more_at: At::default(),
            bar_at: At::default(),
            width: 0.0,
        };
        this.find_servers();
        this
    }

    /// The browser is one for all sessions, but for their dev servers.
    pub fn turn_to(&mut self, session: &str) {
        if self.session != session {
            session.clone_into(&mut self.session);
            self.find_servers();
        }
    }

    /// It shows again: a server may have started.
    pub fn come_back(&mut self) {
        self.find_servers();
    }

    fn find_servers(&mut self) {
        self.servers = self.browser.servers_of(&self.session);
    }

    fn address_changed(
        &mut self,
        address: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let typed = address.read(cx).value();
                self.is_typing = address.read(cx).focus_handle(cx).is_focused(window);
                self.suggested = if typed.trim().is_empty() {
                    Vec::new()
                } else {
                    self.browser.suggest(&typed)
                };
            }
            InputEvent::PressEnter { .. } => {
                let typed = address.read(cx).value().to_string();
                self.go(&typed, window, cx);
            }
            InputEvent::Focus | InputEvent::Blur => self.is_typing = false,
        }
        cx.notify();
    }

    fn typed(&self, cx: &gpui::App) -> String {
        self.address.read(cx).value().trim().to_owned()
    }

    /// Opens what was typed: an address, or what is searched for.
    pub fn go(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        if typed.trim().is_empty() {
            return;
        }
        let address = target(typed);
        self.is_typing = false;
        self.address.update(cx, |field, cx| {
            field.set_value(address.clone(), window, cx);
            if field.focus_handle(cx).is_focused(window) {
                window.blur(cx);
            }
        });
        self.trouble = refusal(&address);
        if self.trouble.is_none() {
            self.browser.visit(&address);
            cx.open_url(&address);
            self.opened = Some(address);
        }
        cx.notify();
    }

    fn write_address(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.address.update(cx, |field, cx| {
            field.focus_handle(cx).focus(window, cx);
            // As in a browser: what is typed goes in its place.
            field.select_all(window, cx);
        });
        cx.notify();
    }

    fn set(&mut self, change: impl Fn(&mut BrowserSettings), cx: &mut Context<Self>) {
        let remembered = &self.state.read(cx).remembered;
        remembered.update(|kept| change(&mut kept.browser));
        self.settings = remembered.get().browser;
        cx.notify();
    }

    // ── The menus ──

    fn turn_known(&mut self, which: Known, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((open, menu)) = self.known.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            if open == which {
                return;
            }
        }
        self.find_servers();
        let bar = self.bar_at.clone();
        let button = match which {
            Known::Pages => self.pages_at.clone(),
            Known::Servers => self.servers_at.clone(),
        };
        let menu = KnownMenu::open(
            cx.weak_entity(),
            &self.state,
            which,
            bar,
            button,
            window,
            cx,
        );
        cx.subscribe(&menu, |this, closed, _: &DismissEvent, cx| {
            this.known.take_if(|(_, menu)| *menu == closed);
            cx.notify();
        })
        .detach();
        self.known = Some((which, menu));
        cx.notify();
    }

    fn turn_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.more.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let entries = self.entries(cx);
        let spot = Spot::Under(self.more_at.clone(), 5.0);
        let menu = quick_menu::open(&self.state, spot, MORE, entries, window, cx);
        cx.subscribe(&menu, |this, closed, _: &DismissEvent, cx| {
            this.more.take_if(|menu| *menu == closed);
            cx.notify();
        })
        .detach();
        self.more = Some(menu);
        cx.notify();
    }

    fn entries(&self, cx: &Context<Self>) -> Vec<Entry> {
        let address = Rc::new(self.typed(cx));
        let has_none = address.is_empty();
        let this = cx.weak_entity();
        let act = |act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let this = this.clone();
            move |window: &mut Window, cx: &mut gpui::App| {
                let _ = this.update(cx, |this, cx| act(this, window, cx));
            }
        };
        let copied = address.clone();
        let copy = Entry::new("Copy link", move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string()));
        });
        let open = act(|this, window, cx| {
            let typed = this.typed(cx);
            this.go(&typed, window, cx);
        });
        let workspace = |change: fn(&mut fleetify_viewmodel::workspace::Workspace)| {
            act_on(self.state.clone(), change)
        };
        let has_terminal = super::listed(self.state.read(cx)).contains(&View::Terminal);
        let settings = vec![
            Entry::switch(
                "Show bookmark bar",
                self.settings.has_bar,
                act(|this, _, cx| this.set(|kept| kept.has_bar = !kept.has_bar, cx)),
            ),
            Entry::new(
                "Clear history",
                act(|this, _, _| this.browser.forget_history()),
            ),
            Entry::new(
                "Close browser",
                workspace(|workspace| workspace.close_view(View::Browser)),
            ),
        ];
        vec![
            copy.disabled(has_none),
            Entry::new("Open in your browser", open).disabled(has_none),
            Entry::Line,
            Entry::new(
                "Show dev server logs",
                workspace(|workspace| workspace.open(View::Terminal)),
            )
            .disabled(!has_terminal),
            Entry::page("More settings", settings),
        ]
    }

    // ── How it looks ──

    fn bar(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let is_open = |which: Known| {
            let open = self.known.as_ref();
            open.is_some_and(|(open, _)| *open == which)
        };
        let servers = button(
            "Servers",
            Icon::Server,
            1.75,
            is_open(Known::Servers),
            palette,
        )
        .child(placed(&self.servers_at))
        .on_click(cx.listener(|this, _, window, cx| this.turn_known(Known::Servers, window, cx)));
        let more = button("More", Icon::Ellipsis, 1.9, self.more.is_some(), palette)
            .child(placed(&self.more_at))
            .on_click(cx.listener(|this, _, window, cx| this.turn_more(window, cx)));
        let field = self.address(is_open(Known::Pages), palette, window, cx);
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(38.0))
            .pl(px(10.0))
            .pr(px(8.0))
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .child(placed(&self.bar_at))
            .child(field)
            .child(titled(servers, "Servers"))
            .child(titled(more, "More"))
    }

    fn address(
        &self,
        has_menu: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = Hover::of("address hover", window, cx);
        let is_writing = self.address.read(cx).focus_handle(cx).is_focused(window);
        let is_quiet = !hover.is_on(cx) && !is_writing;
        let address = self.typed(cx);
        let has_room = self.width >= ROOMY;
        let pages = has_room.then(|| {
            let name = "History & bookmarks";
            let button = small(name, icon(Icon::History, 14.0), has_menu, palette)
                .relative()
                .child(placed(&self.pages_at))
                .when(is_quiet && !has_menu, |button| button.opacity(0.0))
                .on_click(
                    cx.listener(|this, _, window, cx| this.turn_known(Known::Pages, window, cx)),
                );
            titled(button, name)
        });
        let mark = (has_room && !address.is_empty()).then(|| {
            let is_marked = self.settings.bookmarks.contains(&address);
            let (name, star) = if is_marked {
                ("Remove bookmark", icon(Icon::Star, 13.0).filled())
            } else {
                ("Bookmark", icon(Icon::Star, 13.0))
            };
            let address = address.clone();
            let button = small(name, star, is_marked, palette)
                .when(is_quiet && !is_marked, |button| button.opacity(0.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|kept| kept.turn_bookmark(&address), cx);
                }));
            titled(button, name)
        });
        let out = {
            let name = "Open in your browser";
            let out = small(
                name,
                icon(Icon::ExternalLink, 14.0).stroke(1.75),
                false,
                palette,
            );
            if address.is_empty() {
                out.opacity(0.35)
            } else {
                titled(out, name).on_click(cx.listener(|this, _, window, cx| {
                    let typed = this.typed(cx);
                    this.go(&typed, window, cx);
                }))
            }
        };
        let suggestions = (is_writing && self.is_typing && !address.is_empty())
            .then(|| self.suggestions(&address, palette, cx));
        div()
            .id("address")
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(2.0))
            .h(px(28.0))
            .mr(px(8.0))
            .px(px(3.0))
            .rounded(px(8.0))
            .bg(palette.fg(if is_writing { 0.08 } else { 0.075 }))
            .on_hover(hover.listen())
            .when(is_writing, |field| {
                field.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(palette.fg(0.22)),
                )
            })
            .children(pages)
            .child(self.field(&address, is_writing, palette, cx))
            .children(mark)
            .child(out)
            .children(suggestions)
    }

    /// The address as it reads, or the field to write it in.
    fn field(
        &self,
        address: &str,
        is_writing: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let field = div()
            .id("field")
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .px(px(6.0))
            .text_size(px(13.5))
            .overflow_hidden();
        if is_writing {
            let written = hinted(&self.address, palette.dim(), palette, cx);
            return field
                .on_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.is_typing = false;
                    window.blur(cx);
                    cx.notify();
                }))
                .child(div().flex_1().min_w_0().child(written));
        }
        let shown = if address.is_empty() {
            let hint = label("Search or enter URL").cut();
            div().min_w_0().text_color(palette.dim()).child(hint)
        } else {
            let Address { host, rest } = Address::of(address);
            div()
                .flex()
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.high())
                        .child(label(host).spacing(-0.005)),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(palette.dim())
                        .child(label(rest).spacing(-0.005).cut()),
                )
        };
        field
            .justify_center()
            .cursor_text()
            .child(shown)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // The press would take the keyboard away again.
                    window.prevent_default();
                    this.write_address(window, cx);
                }),
            )
    }

    fn suggestions(
        &self,
        typed: &str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_address = is_address(typed);
        let (says, which) = if is_address {
            ("Go to", Icon::Globe)
        } else {
            ("Search Google for", Icon::Search)
        };
        let whole = SharedString::from(typed.to_owned());
        let first = div()
            .flex()
            .min_w_0()
            .gap(px(4.0))
            .child(div().flex_none().child(label(says)))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(whole.clone()).cut()),
            );
        let go = |address: String| {
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.go(&address, window, cx);
            })
        };
        let first = menu::page_row("typed", whole, Some(which), first, None, palette)
            .on_click(go(typed.to_owned()));
        let rows: Vec<_> = self
            .suggested
            .iter()
            .map(|visit| {
                let id = SharedString::from(visit.address.clone());
                let name = div().min_w_0().child(label(visit.title.clone()).cut());
                let title = visit.title.clone().into();
                let host = Some(visit.host.clone());
                menu::page_row(id, title, Some(Icon::Globe), name, host, palette)
                    .on_click(go(visit.address.clone()))
            })
            .collect();
        let list = lettered(div(), palette)
            .id("suggestions")
            .absolute()
            .top(px(34.0))
            .left_0()
            .right_0()
            .occlude()
            .p(px(5.0))
            .rounded(px(12.0))
            .bg(hsla(palette.theme.color.surface.float))
            .shadow(float_shadows(palette))
            // The field keeps the keyboard until a row is picked.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(first)
            .children(rows);
        deferred(list).with_priority(1)
    }

    fn bookmarks(&self, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let kept = &self.settings.bookmarks;
        let nothing = kept.is_empty().then(|| {
            div()
                .px(px(4.0))
                .text_size(px(12.0))
                .text_color(palette.dim())
                .child(label("No bookmarks yet — click the ☆ to add this page"))
        });
        let marks: Vec<_> = kept
            .iter()
            .map(|address| {
                let id = SharedString::from(address.clone());
                let go = address.clone();
                let mark = pressable(id.clone(), id.clone())
                    .flex_none()
                    .gap(px(5.0))
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .text_size(px(12.5))
                    .text_color(palette.med())
                    .hover(|mark| mark.bg(palette.fg(0.07)).text_color(palette.high()))
                    .child(
                        div()
                            .text_color(palette.dim())
                            .child(icon(Icon::Globe, 12.0)),
                    )
                    .child(label(host_of(address)))
                    .on_click(cx.listener(move |this, _, window, cx| this.go(&go, window, cx)));
                titled(mark, id)
            })
            .collect();
        div()
            .id("bookmarks")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .h(px(34.0))
            .px(px(8.0))
            .overflow_x_scroll()
            .border_b_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .children(nothing)
            .children(marks)
    }

    fn page(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let globe = icon_of(View::Browser);
        if let Some(why) = self.trouble {
            return empty(globe, "Couldn't open the browser", why, palette);
        }
        let shown = match &self.opened {
            Some(address) => empty(globe, "Opened in your browser", &host_of(address), palette),
            None => {
                let text = if self.servers.is_empty() {
                    "Type a URL above and press Enter — it opens in your browser."
                } else {
                    "Open one of your dev servers, or type an address above."
                };
                empty(globe, "No page open", text, palette)
            }
        };
        let servers = self.servers.iter().take(3).map(|server| {
            let id = SharedString::from(server.address.clone());
            let address = server.address.clone();
            pressable(id, server.host.clone())
                .flex_none()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(palette.fg(0.08))
                .hover(|button| button.bg(palette.fg(0.13)))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .child(icon(Icon::Server, 13.0))
                .child(label(server.host.clone()))
                .on_click(cx.listener(move |this, _, window, cx| this.go(&address, window, cx)))
        });
        let servers: Vec<_> = servers.collect();
        shown.when(!servers.is_empty(), |shown| {
            shown.child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(6.0))
                    .mt(px(8.0))
                    .children(servers),
            )
        })
    }
}

/// Does something to what is open beside the chat.
fn act_on(
    state: Entity<AppState>,
    change: fn(&mut fleetify_viewmodel::workspace::Workspace),
) -> impl Fn(&mut Window, &mut gpui::App) + 'static {
    move |_, cx| state.update(cx, |state, cx| state.change_workspace(change, cx))
}

/// A button of the bar, 30 by 28 px.
fn button(
    name: &'static str,
    which: Icon,
    stroke: f32,
    is_on: bool,
    palette: Palette,
) -> Stateful<Div> {
    let (fill, text) = if is_on {
        (palette.fg(0.08), palette.high())
    } else {
        (palette.fg(0.0), palette.med())
    };
    pressable(name, name)
        .relative()
        .flex_none()
        .justify_center()
        .w(px(30.0))
        .h(px(28.0))
        .rounded(px(7.0))
        .bg(fill)
        .text_color(text)
        .hover(|button| button.bg(palette.fg(0.08)).text_color(palette.high()))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(icon(which, 15.0).stroke(stroke))
}

/// A button in the address field.
fn small(
    name: &'static str,
    shown: impl IntoElement,
    is_on: bool,
    palette: Palette,
) -> Stateful<Div> {
    let (fill, text) = if is_on {
        (palette.fg(0.09), palette.high())
    } else {
        (palette.fg(0.0), palette.med())
    };
    pressable(name, name)
        .flex_none()
        .justify_center()
        .w(px(24.0))
        .h(px(22.0))
        .rounded(px(6.0))
        .bg(fill)
        .text_color(text)
        .hover(|button| button.bg(palette.fg(0.09)).text_color(palette.high()))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(shown)
}

impl Render for BrowserView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let measured = measured(cx.weak_entity(), |this: &mut Self| &mut this.width);
        let bar = self.bar(palette, window, cx);
        let bookmarks = self.settings.has_bar.then(|| self.bookmarks(palette, cx));
        let page = self.page(palette, cx);
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(measured)
            .child(bar)
            .children(bookmarks)
            .child(div().flex_1().min_h_0().child(page))
    }
}
