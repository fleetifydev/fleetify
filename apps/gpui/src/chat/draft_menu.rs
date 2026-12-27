//! The menu under the title of a session that isn't started yet
//! (`SessionBreadcrumb` in `chat/session-details.tsx`).

use fleetify_desktop::system;
use fleetify_viewmodel::draft::{is_on_this_machine, Draft};
use fleetify_viewmodel::sessions::list::folder_name;
use gpui::{
    div, prelude::*, px, App, ClipboardItem, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, Pixels, Point, Window,
};

use crate::assets::Icon;
use crate::shell::Cancel;
use crate::sidebar::menus::{Rename, FILES};
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::icon::icon;
use crate::ui::menu::{coming_in, float, row, separator, Kind};
use crate::ui::text::label;

struct DraftMenu {
    state: Entity<AppState>,
    folder: Option<String>,
    at: Point<Pixels>,
    rename: Rename,
    focus: FocusHandle,
}

/// Opens it at `at`. `rename` changes the title in place.
pub fn open_draft_menu(
    state: &Entity<AppState>,
    at: Point<Pixels>,
    rename: Rename,
    window: &mut Window,
    cx: &mut App,
) {
    let folder = state.read(cx).draft().and_then(Draft::folder);
    let folder = folder.map(str::to_owned);
    let menu = cx.new(|cx| DraftMenu {
        state: state.clone(),
        folder,
        at,
        rename,
        focus: cx.focus_handle(),
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
}

impl EventEmitter<DismissEvent> for DraftMenu {}

impl Focusable for DraftMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DraftMenu {
    fn show_folder(&self, folder: String, cx: &App) {
        self.state.read(cx).runtime.spawn(async {
            let answer = system::show_item_in_folder(folder).await;
            if answer["ok"] != true {
                tracing::warn!(error = %answer["error"], "couldn't show a folder");
            }
        });
    }
}

impl Render for DraftMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let place = self.folder.as_deref().map(|folder| {
            div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .pt(px(6.0))
                .pb(px(4.0))
                .px(px(10.0))
                .text_size(px(12.5))
                .text_color(palette.dim())
                .child(div().flex_none().child(icon(Icon::FolderOpen, 13.0)))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .child(label(folder_name(folder).to_owned()).cut()),
                )
        });
        let line = place.is_some().then(|| separator(Kind::Words, palette));
        let rename = row(Kind::Words, "Rename").on_press(cx.listener(|this, _, window, cx| {
            cx.emit(DismissEvent);
            (this.rename)(window, cx);
        }));
        let here = self.folder.clone().filter(|own| is_on_this_machine(own));
        let show = here.map(|folder| {
            row(Kind::Words, format!("Show in {FILES}")).on_press(cx.listener(
                move |this, _, _, cx| {
                    cx.emit(DismissEvent);
                    this.show_folder(folder.clone(), cx);
                },
            ))
        });
        let copy = self.folder.clone().map(|folder| {
            row(Kind::Words, "Copy path").on_press(cx.listener(move |_, _, _, cx| {
                cx.emit(DismissEvent);
                cx.write_to_clipboard(ClipboardItem::new_string(folder.clone()));
            }))
        });
        let menu = float("draft-menu", palette)
            .track_focus(&self.focus)
            .left(self.at.x)
            .top(self.at.y)
            .w(px(240.0))
            .p(px(5.0))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(place)
            .children(line)
            .child(rename)
            .children(show)
            .children(copy);
        coming_in("draft-menu-in", menu)
    }
}
