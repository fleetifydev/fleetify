//! The account's row and its menu (`layout/account-footer.tsx`).

use fleetify_desktop::system;
use fleetify_host::ui_state::ThemeMode;
use fleetify_tokens::Color;
use fleetify_viewmodel::tour::Spot;
use gpui::{
    div, point, prelude::*, px, relative, AnyElement, App, Bounds, BoxShadow, Context,
    DismissEvent, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Pixels, Window,
};

use super::{line, shortcut, QUICK};
use crate::assets::Icon;
use crate::feedback;
use crate::settings::Tab;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, mixed, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::menu::{coming_in, page, row, separator, Kind, MenuRow};
use crate::ui::motion::Hover;
use crate::ui::text::label;

const DOCS: &str = "https://fleetify.dev/docs";

/// The row's place at the window's bottom left.
const ROW_LEFT: f32 = 6.0;
const ROW_BOTTOM: f32 = 8.0;
const ROW_HEIGHT: f32 = 34.0;

fn row_width(state: &AppState) -> f32 {
    // The sidebar's own edge is 1 px.
    state.sidebar_width - 1.0 - 2.0 * ROW_LEFT
}

/// What is at a sidebar's bottom, under a line: `rows`, and the account's.
pub fn footer(rows: Vec<AnyElement>, account: Entity<AccountRow>, palette: Palette) -> Div {
    let rows = div()
        .border_t_1()
        .border_color(line(palette))
        .pt(px(6.0))
        .children(rows)
        .child(account);
    div()
        .flex_none()
        .pt(px(6.0))
        .px(px(ROW_LEFT))
        .pb(px(ROW_BOTTOM))
        .child(rows)
}

/// The row that says who is signed in, and opens the menu.
pub struct AccountRow {
    state: Entity<AppState>,
    /// The settings show, so their menu doesn't lead there.
    in_settings: bool,
    menu: Option<Entity<AccountMenu>>,
}

impl Render for AccountRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let account = self.state.read(cx).account.clone();
        let is_open = self.menu.is_some();
        let row = window.with_id("account", |window| {
            let hover = Hover::of("hover", window, cx);
            let on = is_open || hover.is_on(cx);
            let background = palette.fg(if on { 0.07 } else { 0.0 });
            let background = faded("background", background, QUICK, window, cx);
            let button = pressable("row", account.name().to_owned());
            ringed(button, "row", 8.0, window, cx)
                .w_full()
                .h(px(ROW_HEIGHT))
                .gap(px(9.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .bg(background)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.high())
                .on_hover(hover.listen())
        });
        let avatar = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(22.0))
            .rounded_full()
            .bg(palette.fg(0.09))
            .shadow(vec![palette.ring(palette.fg(0.12), true)])
            .text_size(px(9.0))
            .text_color(palette.fg(0.82))
            .child(label(account.initials()).spacing(0.03));
        let spot = (!self.in_settings).then(|| self.state.read(cx).spots.mark(Spot::Settings));
        row.children(spot)
            .child(avatar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(account.name().to_owned()).spacing(-0.005).cut()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(18.0))
                    .text_color(palette.ghost())
                    .child(icon(Icon::ChevronsUpDown, 13.0)),
            )
            .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(window, cx)))
    }
}

impl AccountRow {
    pub fn new(state: Entity<AppState>, in_settings: bool) -> Self {
        Self {
            state,
            in_settings,
            menu: None,
        }
    }

    fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            cx.notify();
            return;
        }
        let menu = cx.new(|cx| AccountMenu {
            state: self.state.clone(),
            in_settings: self.in_settings,
            is_themes: false,
            focus: cx.focus_handle(),
        });
        cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.menu = None;
            cx.notify();
        })
        .detach();
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        self.menu = Some(menu);
        cx.notify();
    }
}

pub fn open_docs(state: &Entity<AppState>, _: &mut Window, cx: &mut App) {
    let runtime = &state.read(cx).runtime;
    runtime.spawn(system::open_external(DOCS.to_owned()));
}

pub fn ask_for_feedback(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    feedback::open(state, window, cx);
}

fn open_settings(state: &Entity<AppState>, tab: Tab, cx: &mut App) {
    state.update(cx, |state, cx| state.open_settings(tab, cx));
}

const THEMES: [(ThemeMode, &str, Icon); 3] = [
    (ThemeMode::System, "System", Icon::Monitor),
    (ThemeMode::Light, "Light", Icon::Sun),
    (ThemeMode::Dark, "Dark", Icon::Moon),
];

struct AccountMenu {
    state: Entity<AppState>,
    in_settings: bool,
    /// Appearance's page shows.
    is_themes: bool,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for AccountMenu {}

impl Focusable for AccountMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AccountMenu {
    fn turn(&self, row: MenuRow, to_themes: bool, cx: &mut Context<Self>) -> MenuRow {
        row.on_press(cx.listener(move |this, _, _, cx| {
            this.is_themes = to_themes;
            cx.notify();
        }))
    }

    fn run(
        &self,
        row: MenuRow,
        run: impl Fn(&Entity<AppState>, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> MenuRow {
        row.on_press(cx.listener(move |this, _, window, cx| {
            cx.emit(DismissEvent);
            run(&this.state, window, cx);
        }))
    }

    fn main(&self, mode: ThemeMode, palette: Palette, cx: &mut Context<Self>) -> Div {
        let email = self.state.read(cx).account.email.clone();
        let of = |shown, name: &'static str| row(Kind::Icons, name).icon(shown);
        let (_, theme, theme_icon) = THEMES
            .into_iter()
            .find(|(of, _, _)| *of == mode)
            .unwrap_or(THEMES[0]);
        div()
            .children(email.map(|email| {
                div()
                    .flex()
                    .pt(px(5.0))
                    .px(px(9.0))
                    .pb(px(4.0))
                    .text_size(px(12.5))
                    .text_color(palette.dim())
                    .child(label(email).cut())
            }))
            .when(!self.in_settings, |menu| {
                menu.child(self.run(
                    of(Icon::Settings, "Settings").key(shortcut(",")),
                    |state, _, cx| open_settings(state, Tab::General, cx),
                    cx,
                ))
                .child(self.run(of(Icon::Help, "Help").leads_out(), open_docs, cx))
                .child(self.run(
                    of(Icon::MessageCircle, "Send feedback"),
                    ask_for_feedback,
                    cx,
                ))
            })
            .child(self.turn(of(theme_icon, "Appearance").key(theme).more(), true, cx))
            .child(self.run(
                of(Icon::UserRound, "Account"),
                |state, _, cx| open_settings(state, Tab::Account, cx),
                cx,
            ))
            .child(separator(Kind::Icons, palette))
            .child(self.run(
                of(Icon::LogOut, "Log out"),
                |state, _, cx| state.update(cx, |state, cx| state.sign_out(cx)),
                cx,
            ))
    }

    fn themes(&self, mode: ThemeMode, palette: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .child(self.turn(row(Kind::Icons, "Appearance").back(), false, cx))
            .child(separator(Kind::Icons, palette))
            .children(THEMES.map(|(of, name, shown)| {
                row(Kind::Icons, name)
                    .icon(shown)
                    .ticked(of == mode)
                    .on_press(cx.listener(move |this, _, window, cx| {
                        this.state
                            .update(cx, |state, cx| state.set_theme(of, window, cx));
                    }))
            }))
    }
}

/// The menu's frosted surface is all but opaque: what shows through it is what
/// the sidebar's own colour adds.
fn surface(palette: Palette) -> (gpui::Hsla, Vec<BoxShadow>) {
    let color = &palette.theme.color;
    let cast =
        |alpha, down, blur, spread| cast(gpui::black().opacity(alpha), [0.0, down], blur, spread);
    if palette.dark {
        (
            mixed(color.surface.sidebar, Color::rgb(0x26_26_28), 0.97),
            vec![
                cast(0.65, 16.0, 40.0, -8.0),
                palette.ring(gpui::white().opacity(0.12), false),
            ],
        )
    } else {
        (
            mixed(color.surface.sidebar, color.surface.popover, 0.96),
            vec![
                cast(0.1, 2.0, 6.0, 0.0),
                cast(0.3, 12.0, 32.0, -6.0),
                palette.ring(palette.fg(0.16), false),
            ],
        )
    }
}

impl Render for AccountMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let (mode, width) = {
            let state = self.state.read(cx);
            (state.remembered.get().theme, row_width(state))
        };
        // A browser starts a menu on a whole pixel, and its bottom is then a
        // part of one lower than the CSS says.
        let (id, content, lower) = if self.is_themes {
            ("themes", self.themes(mode, palette, cx), 0.5)
        } else {
            ("main", self.main(mode, palette, cx), 0.25)
        };
        let height = window.viewport_size().height;
        let row_top = height - px(ROW_BOTTOM + ROW_HEIGHT);
        let row = Bounds::<Pixels>::new(
            point(px(ROW_LEFT), row_top),
            gpui::size(px(width), px(ROW_HEIGHT)),
        );
        let (background, shadows) = surface(palette);
        let menu = div()
            .id("account-menu")
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .left(row.left())
            .bottom(relative((height - row_top + px(6.0 - lower)) / height))
            .w(px(width))
            .p(px(5.0))
            .rounded(px(12.0))
            .bg(background)
            .shadow(shadows)
            // The row closes it itself.
            .on_mouse_down_out(cx.listener(move |_, event: &gpui::MouseDownEvent, _, cx| {
                if !row.contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .child(page(id, content));
        coming_in("account-menu-in", menu)
    }
}
