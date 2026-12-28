//! The sidebar (`layout/sidebar.tsx`): the way back and forward, Fleet's two
//! views, the pages, the agents and the account.

mod card;
mod devices;
pub mod footer;
mod list;
pub mod menus;

pub use list::Dragged;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_host::ui_state::FleetView;
use fleetify_tokens::{motion::easing, CubicBezier};
use fleetify_viewmodel::navigation::Page;
use fleetify_viewmodel::settings::devices::OtherDevice;
use fleetify_viewmodel::tour::Spot;
use gpui::{
    div, prelude::*, px, relative, AnyElement, App, Bounds, Context, Div, Entity, FontWeight, Hsla,
    Pixels, SharedString, Stateful, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};
use gpui_base::motion::transition;

use crate::assets::Icon;
use crate::command_palette;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, mixed, palette, Palette};
use crate::ui::button::{faded, focus_ring, is_ringed, own_focus, pressable, ringed};
use crate::ui::field;
use crate::ui::icon::icon;
use crate::ui::mark::{fleet_glyph, FleetPlace};
use crate::ui::motion::{over, Hover};
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;
use crate::ui::tooltip::titled;
use crate::ui::{in_turn, nudged, strut};

use self::footer::{ask_for_feedback, open_docs, AccountRow};

/// How wide the strip is at its edge that makes it wider.
pub const EDGE: f32 = 4.0;

/// `transition: … .12s`
const QUICK: Duration = Duration::from_millis(120);

pub struct Sidebar {
    state: Entity<AppState>,
    scroll: SmoothScroll,
    /// Where the window draws Fleet's mark while agents work.
    fleet_place: FleetPlace,
    search: Entity<InputState>,
    searching: bool,
    account: Entity<AccountRow>,
    /// The account's other devices with sessions open.
    others: Arc<Vec<OtherDevice>>,
    _follows_others: Task<()>,
    /// The session whose row the pointer is on.
    hovered: Option<String>,
    /// The session that is dragged.
    dragged: Option<String>,
    /// Where the rows are, for the card beside one.
    rows: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The session whose card shows.
    carded: Option<String>,
    card_opens: Task<()>,
    card_closes: Task<()>,
}

impl Sidebar {
    pub fn new(
        state: Entity<AppState>,
        fleet_place: FleetPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.follow_search(window, cx);
            if this.state.read(cx).is_covered() {
                this.leave_row(cx);
            }
            this.drop_stale_card(cx);
            cx.notify();
        })
        .detach();
        let search = field::field("Search…", window, cx);
        cx.subscribe(&search, |this, search, event, cx| {
            if let InputEvent::Change = event {
                let text = search.read(cx).value();
                this.state.read(cx).vm.search(&text);
            }
        })
        .detach();
        Self {
            account: cx.new(|_| AccountRow::new(state.clone(), false)),
            others: Arc::default(),
            _follows_others: Self::follow_others(&state, cx),
            state,
            scroll: SmoothScroll::default(),
            fleet_place,
            search,
            searching: false,
            hovered: None,
            dragged: None,
            rows: Rc::default(),
            carded: None,
            card_opens: Task::ready(()),
            card_closes: Task::ready(()),
        }
    }

    /// Takes the keyboard to the search field as it opens, and empties it as
    /// it closes.
    fn follow_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.state.read(cx).search_open;
        if std::mem::replace(&mut self.searching, open) == open {
            return;
        }
        self.search.update(cx, |search, cx| {
            if open {
                search.focus(window, cx);
            } else {
                search.set_value("", window, cx);
            }
        });
        if !open {
            window.blur(cx);
        }
    }

    fn top_row(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (back, forward) = {
            let history = &self.state.read(cx).history;
            (history.can_go_back(), history.can_go_forward())
        };
        let going_back = self.state.clone();
        let going_forward = self.state.clone();
        div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(44.0))
            .px(px(12.0))
            .child(
                arrow("Back", Icon::ChevronLeft, back, palette, window, cx).when(back, |arrow| {
                    arrow.on_click(move |_, _, cx| {
                        going_back.update(cx, |state, cx| state.go_back(cx));
                    })
                }),
            )
            .child(
                arrow("Forward", Icon::ChevronRight, forward, palette, window, cx).when(
                    forward,
                    |arrow| {
                        arrow.on_click(move |_, _, cx| {
                            going_forward.update(cx, |state, cx| state.go_forward(cx));
                        })
                    },
                ),
            )
            .child(div().flex_1())
            .child(self.view_switch(palette, window, cx))
            .into_any_element()
    }

    /// Fleet's map or its chat (`.side-mode`).
    fn view_switch(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        /// Browsers leave their `flex-basis` of 33 px out of the switch's own
        /// width, so they shrink to their least.
        const BUTTON: (f32, f32) = (22.0, 22.0);
        /// It goes a little too far, and comes back.
        const SLIDE: CubicBezier = CubicBezier {
            x1: 0.3,
            y1: 1.25,
            x2: 0.5,
            y2: 1.0,
        };
        let view = self.state.read(cx).fleet_view();
        let side = if view == FleetView::Map {
            0.0
        } else {
            BUTTON.0
        };
        // Solid, for its shadow would show through it: the sidebar, with the
        // track's ink and its own on it.
        let color = &palette.theme.color;
        let on_track = 1.0 - (1.0 - 0.075) * (1.0 - 0.14);
        let sliding = over(Duration::from_millis(340), SLIDE);
        let left = transition("view-thumb", px(side), sliding, window, cx);
        let thumb = div()
            .absolute()
            .left(px(2.0) + left)
            .top(px(2.0))
            .w(px(BUTTON.0))
            .h(px(BUTTON.1))
            .rounded(px(8.0))
            .bg(mixed(color.surface.sidebar, color.ink, on_track))
            .shadow(vec![
                palette.ring(palette.fg(0.18), true),
                cast(gpui::black().opacity(0.35), [0.0, 1.0], 2.0, 0.0),
            ]);
        let mut button = |id: &'static str, title: &'static str, shown, of: FleetView| {
            window.with_id(id, |window| {
                let hover = Hover::of("hover", window, cx);
                let color = if of == view {
                    palette.high()
                } else if hover.is_on(cx) {
                    palette.fg(0.8)
                } else {
                    palette.fg(0.55)
                };
                let color = faded("color", color, Duration::from_millis(200), window, cx);
                let focus = own_focus("focus", window, cx);
                let state = self.state.clone();
                titled(pressable(id, title), title)
                    .track_focus(&focus)
                    .relative()
                    .justify_center()
                    .flex_none()
                    .w(px(BUTTON.0))
                    .h(px(BUTTON.1))
                    .rounded(px(8.0))
                    .text_color(color)
                    .on_hover(hover.listen())
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| state.show_fleet(of, cx));
                    })
                    .child(icon(shown, 17.0).stroke(1.7))
                    .children(focus_ring(is_ringed(&focus, window, cx), 8.0, palette))
            })
        };
        let map = button("map", "Map view", Icon::Network, FleetView::Map);
        let chat = button("chat", "Chat view", Icon::MessageSquare, FleetView::Chat);
        div()
            .relative()
            .flex_none()
            .flex()
            .h(px(26.0))
            .p(px(2.0))
            .rounded(px(10.0))
            .bg(palette.fg(0.075))
            .child(thumb)
            .child(map)
            .child(chat)
            .into_any_element()
    }

    fn search_field(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let search = field::show(&self.search, palette, cx);
        let close = self.state.clone();
        let cancel = self.state.clone();
        div()
            .flex_none()
            .px(px(8.0))
            .pb(px(6.0))
            .on_action(move |_: &Cancel, _, cx| {
                cancel.update(cx, |state, cx| state.set_search(false, cx));
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .py(px(5.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(palette.fg(palette.pick(0.1, 0.11)))
                    .bg(palette.srf())
                    .text_color(palette.ghost())
                    .child(icon(Icon::Search, 14.0))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .text_color(palette.high())
                            // A line and a half, which the field rounds up.
                            .child(strut(18.75, palette.scale))
                            .child(div().absolute().top_0().w_full().child(search)),
                    )
                    .child(
                        pressable("close-search", "Close search")
                            .child(icon(Icon::X, 14.0))
                            .on_click(move |_, _, cx| {
                                close.update(cx, |state, cx| state.set_search(false, cx));
                            }),
                    ),
            )
    }

    /// The pages, and what else opens from there.
    fn pages(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 6] {
        let (page, count, working) = {
            let state = self.state.read(cx);
            // Without its search, the list has every agent there is.
            let count = state.agent_count();
            (state.page(), count, state.is_fleet_working())
        };
        let fleet = Hover::of("fleet", window, cx);
        let glyph = if working {
            self.fleet_place.keep().into_any_element()
        } else {
            fleet_glyph(fleet.is_on(cx))
        };
        let go = |to: Page| {
            let state = self.state.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |state, cx| state.show(to, cx));
            }
        };
        let icon_of = |which| icon(which, 16.0).into_any_element();
        let plus = icon(Icon::Plus, 16.0).stroke(2.2).into_any_element();
        [
            SideRow::new("New session", plus)
                .show(palette, window, cx)
                .child(self.state.read(cx).spots.mark(Spot::NewSession))
                .on_click({
                    let state = self.state.clone();
                    move |_, _, cx| state.update(cx, |state, cx| state.new_session(cx))
                })
                .into_any_element(),
            SideRow::new("Search", icon_of(Icon::Search))
                .hint(&shortcut("K"))
                .show(palette, window, cx)
                .on_click({
                    let state = self.state.clone();
                    move |_, window, cx| command_palette::open(&state, window, cx)
                })
                .into_any_element(),
            SideRow::new("Fleet", glyph)
                .active(page == Some(Page::Fleet))
                .count(count)
                .watched(fleet)
                .show(palette, window, cx)
                .on_click(go(Page::Fleet))
                .into_any_element(),
            SideRow::new("Routines", icon_of(Icon::Repeat))
                .active(page == Some(Page::Routines))
                .show(palette, window, cx)
                .on_click(go(Page::Routines))
                .into_any_element(),
            SideRow::new("Plugins", icon_of(Icon::Store))
                .active(page == Some(Page::Plugins))
                .show(palette, window, cx)
                .on_click(go(Page::Plugins))
                .into_any_element(),
            SideRow::new("Library", icon_of(Icon::Library))
                .show(palette, window, cx)
                .on_click({
                    let state = self.state.clone();
                    move |_, _, cx| state.update(cx, |state, cx| state.open_library(cx))
                })
                .into_any_element(),
        ]
    }
}

/// A shortcut as `formatShortcut` writes it on Windows and Linux.
fn shortcut(key: &str) -> String {
    format!("Ctrl+{key}")
}

/// Back or forward (`.side-icon`).
fn arrow(
    title: &'static str,
    shown: Icon,
    enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Sidebar>,
) -> gpui::Stateful<gpui::Div> {
    window.with_id(title, |window| {
        let hover = Hover::of("hover", window, cx);
        let on = enabled && hover.is_on(cx);
        let color = match (enabled, on) {
            (false, _) => palette.fg(0.38),
            (true, true) => palette.high(),
            (true, false) => palette.fg(0.82),
        };
        let color = faded("color", color, QUICK, window, cx);
        let background = palette.fg(if on { 0.08 } else { 0.0 });
        let background = faded("background", background, QUICK, window, cx);
        let focus = own_focus("focus", window, cx).tab_stop(enabled);
        titled(pressable(title, title), title)
            .track_focus(&focus)
            .relative()
            .justify_center()
            .flex_none()
            .size(px(28.0))
            .rounded(px(7.0))
            .text_color(color)
            .bg(background)
            .when(!enabled, |arrow| arrow.cursor_default())
            .on_hover(hover.listen())
            .child(icon(shown, 20.0).stroke(1.75))
            .children(focus_ring(is_ringed(&focus, window, cx), 7.0, palette))
    })
}

/// What a sidebar is on (`.shell-sidebar`): the app's own, and that of a page
/// that takes its place.
pub fn panel(width: f32, palette: Palette) -> Div {
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h_full()
        .border_r_1()
        .border_color(line(palette))
        .bg(mixed(
            palette.theme.color.surface.card,
            palette.theme.color.surface.sidebar,
            palette.pick(0.52, 0.62),
        ))
}

/// The lines on it.
pub fn line(palette: Palette) -> Hsla {
    palette.fg(palette.pick(0.1, 0.11))
}

/// The sidebar of what takes the whole window (`PageSidebar` in
/// `layout/sidebar-shell.tsx`): its name, its parts, and the account.
pub struct PageSidebar {
    state: Entity<AppState>,
    title: &'static str,
    parts: SmoothScroll,
    account: Entity<AccountRow>,
}

impl PageSidebar {
    pub fn new(
        state: Entity<AppState>,
        title: &'static str,
        in_settings: bool,
        cx: &mut App,
    ) -> Self {
        Self {
            account: cx.new(|_| AccountRow::new(state.clone(), in_settings)),
            state,
            title,
            parts: SmoothScroll::default(),
        }
    }

    /// The sidebar with these `rows` for the parts.
    pub fn show(
        &self,
        rows: Vec<Stateful<Div>>,
        palette: Palette,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        type Leads = fn(&Entity<AppState>, &mut Window, &mut App);
        let help: [(&'static str, Icon, Leads); 2] = [
            ("Get Help", Icon::Help, open_docs),
            ("Give Feedback", Icon::MessageCircle, ask_for_feedback),
        ];
        let help = help.map(|(name, shown, leads)| {
            let state = self.state.clone();
            SideRow::new(name, icon(shown, 16.0).into_any_element())
                .show(palette, window, cx)
                .on_click(move |_, window, cx| leads(&state, window, cx))
                .into_any_element()
        });
        let width = self.state.read(cx).sidebar_width;
        let title = div()
            .flex_none()
            .flex()
            .pt(px(12.0 + 6.0))
            .px(px(16.0))
            .pb(px(10.0))
            .text_size(px(15.0))
            .line_height(relative(1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.high())
            .child(label(self.title).spacing(-0.01));
        let parts = self
            .parts
            .area("names", window, cx)
            .child(div().px(px(6.0)).children(rows));
        let parts = self.parts.with_thumb("names", parts, palette);
        let account = footer::footer(help.into(), self.account.clone(), palette);
        panel(width, palette).child(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(title)
                .child(parts.flex_1().min_h_0().w_full())
                .child(account),
        )
    }
}

/// A row of the sidebar's top part (`layout/sidebar-shell.tsx`).
pub struct SideRow {
    name: &'static str,
    icon: AnyElement,
    is_active: bool,
    count: usize,
    hint: Option<SharedString>,
    hover: Option<Hover>,
}

impl SideRow {
    pub fn new(name: &'static str, icon: AnyElement) -> Self {
        Self {
            name,
            icon,
            is_active: false,
            count: 0,
            hint: None,
            hover: None,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.is_active = active;
        self
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    fn hint(mut self, hint: &str) -> Self {
        self.hint = Some(hint.to_owned().into());
        self
    }

    /// Has `hover` say whether the pointer is on it.
    fn watched(mut self, hover: Hover) -> Self {
        self.hover = Some(hover);
        self
    }

    pub fn show(self, palette: Palette, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        let active = self.is_active;
        // GPUI's own hover stays on a row that came up under the pointer, as those
        // of the page that a row opens do, once the pointer goes.
        let hover = self
            .hover
            .unwrap_or_else(|| Hover::of(self.name, window, cx));
        let is_under = hover.is_on(cx);
        ringed(pressable(self.name, self.name), self.name, 8.0, window, cx)
            .w_full()
            .h(px(32.0))
            .gap(px(11.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .text_size(px(13.5))
            .map(|row| {
                if active {
                    row.font_weight(FontWeight::MEDIUM)
                        .text_color(palette.high())
                        .bg(palette.fg(0.085))
                } else if is_under {
                    row.text_color(palette.high()).bg(palette.fg(0.05))
                } else {
                    row.text_color(palette.med())
                }
            })
            .on_hover(hover.listen())
            .child(
                div()
                    .flex_none()
                    .flex()
                    .text_color(if active {
                        palette.high()
                    } else {
                        palette.dim()
                    })
                    .child(self.icon),
            )
            .child(div().flex_1().child(label(self.name).spacing(-0.006)))
            .when(self.count > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .line_height(relative(1.0))
                        .text_color(if active {
                            palette.dim()
                        } else {
                            palette.ghost()
                        })
                        .child(label(self.count.to_string()).tabular().spacing(-0.006)),
                )
            })
            .children(self.hint.map(|hint| {
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(palette.ghost())
                    .child(label(hint).spacing(0.02))
            }))
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        if !cx.has_active_drag() {
            self.dragged = None;
        }
        let top_row = self.top_row(palette, window, cx);
        let search = self
            .searching
            .then(|| self.search_field(palette, cx).into_any_element());
        let pages = self.pages(palette, window, cx);
        let agents = self.agents(palette, window, cx);
        let others = self.other_devices(palette, window, cx);
        let footer = footer::footer(Vec::new(), self.account.clone(), palette);
        let list = self.scroll.area("sidebar", window, cx).child(
            div()
                .pt(px(4.0))
                .px(px(6.0))
                .children(pages)
                .child(in_turn(1).child(agents))
                .children(others),
        );
        let content = nudged()
            .flex()
            .flex_col()
            .child(top_row)
            .children(search)
            .child(
                self.scroll
                    // The strip that makes the sidebar wider is at the edge.
                    .with_thumb_like("sidebar", list, palette, |thumb| thumb.right(px(EDGE)))
                    .flex_1()
                    .min_h_0()
                    .w_full(),
            )
            .child(in_turn(2).flex_none().child(footer));
        div().size_full().overflow_hidden().child(content)
    }
}

/// A CSS `transition: opacity .15s ease` between shown and not.
fn revealed(on: bool, window: &mut Window, cx: &mut App) -> f32 {
    let fading = over(Duration::from_millis(150), easing::EASE);
    transition("revealed", if on { 1.0 } else { 0.0 }, fading, window, cx)
}
