//! "On other devices": the sessions that are open on the account's other
//! installs (`layout/other-devices-section.tsx`). They run there, and can only be
//! opened there.

use fleetify_viewmodel::sessions::list::RowState;
use fleetify_viewmodel::settings::devices::{found, OtherDevice, OtherSession};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, Entity, FontWeight, SharedString, Task, Window,
};

use super::Sidebar;
use crate::assets::Icon;
use crate::command_palette::ring;
use crate::fleet::colored;
use crate::settings::parts::GREEN;
use crate::settings::Tab;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui::button::{pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// How large the headings are, and how high their lines.
const HEADING: f32 = 10.5;
const LINE: f32 = 1.5 * HEADING;

impl Sidebar {
    pub(super) fn follow_others(state: &Entity<AppState>, cx: &mut Context<Self>) -> Task<()> {
        let mut now = state.read(cx).other_devices.watch();
        cx.spawn(async move |this, cx| {
            while now.changed().await.is_ok() {
                let others = now.borrow_and_update().clone();
                let told = this.update(cx, |this, cx| {
                    this.others = others;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
    }

    /// Nothing without such sessions, or when the search finds none of them.
    pub(super) fn other_devices(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.state.read(cx);
        let devices = found(&self.others, &state.list().options.search);
        let count: usize = devices.iter().map(|device| device.sessions.len()).sum();
        if count == 0 {
            return None;
        }
        let is_folded = state.remembered.get().folds_other_devices;
        const NAME: &str = "On other devices";
        let chevron = if is_folded {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        };
        let heading = ringed(
            pressable("other-devices", NAME),
            "other-devices",
            6.0,
            window,
            cx,
        )
        .w_full()
        .gap(px(6.0))
        .pt(px(12.0))
        .px(px(10.0))
        .pb(px(4.0))
        .text_color(palette.ghost())
        .child(words(NAME))
        .child(
            div()
                .flex_none()
                .text_size(px(11.0))
                .line_height(px(11.0))
                .child(label(count.to_string()).tabular()),
        )
        .child(icon(chevron, 11.0))
        .on_click(cx.listener(|this, _, _, cx| {
            let remembered = &this.state.read(cx).remembered;
            remembered.update(|kept| kept.folds_other_devices = !kept.folds_other_devices);
            cx.notify();
        }));
        let mut section = div().pb(px(8.0)).child(heading);
        if !is_folded {
            for device in &devices {
                section = section.child(self.other_device(device, palette, window, cx));
            }
        }
        Some(section.into_any_element())
    }

    fn other_device(
        &self,
        device: &OtherDevice,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = SharedString::from(format!("other-device {}", device.id));
        let heading = ringed(
            pressable(id.clone(), device.name.clone()),
            id,
            6.0,
            window,
            cx,
        )
        .w_full()
        .gap(px(6.0))
        .pt(px(4.0))
        .px(px(10.0))
        .pb(px(2.0))
        .text_color(palette.ghost())
        .child(icon(Icon::Monitor, 11.0))
        .child(words(&device.name).opacity(0.8))
        .child(
            div()
                .flex_none()
                .size(px(6.0))
                .rounded_full()
                .bg(colored(GREEN)),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.state
                .update(cx, |state, cx| state.open_settings(Tab::Account, cx));
        }));
        div()
            .child(titled(heading, "Devices and sign-ins, in Settings"))
            .children(
                device
                    .sessions
                    .iter()
                    .map(|session| other_session(session, palette)),
            )
    }
}

/// A heading's words.
fn words(name: &str) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .text_size(px(HEADING))
        .line_height(px(LINE))
        .font_weight(FontWeight::MEDIUM)
        .child(label(name.to_uppercase()).spacing(0.5 / HEADING).cut())
}

fn other_session(session: &OtherSession, palette: Palette) -> impl IntoElement {
    let status = match session.state {
        RowState::Running | RowState::Starting => "running",
        RowState::Waiting => "waiting",
        RowState::Error => "error",
        RowState::Idle => "idle",
    };
    let color = if status == "running" {
        palette.high()
    } else {
        palette.med()
    };
    let row = div()
        .id(SharedString::from(format!("other {}", session.id)))
        .flex()
        .items_center()
        .gap(px(10.0))
        .py(px(6.0))
        .px(px(10.0))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(13.0))
                .child(ring(status, 11.0, palette)),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(color)
                .child(label(session.title.clone()).cut()),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .opacity(0.8)
                .child(logo(session.tool.clone(), 12.0)),
        );
    titled(row, session.hint.clone())
}
