//! What the user is told before the modes that never ask can be picked
//! (`settings/general/permissions-card.tsx`).

use gpui::{
    div, prelude::*, px, relative, rgba, App, Context, DismissEvent, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, SharedString, Stateful, Window,
};

use crate::assets::Icon;
use crate::shell::Cancel;
use crate::theme::{cast, hsla, palette};
use crate::ui::button::{is_ringed, own_ring, pressable};
use crate::ui::icon::icon;
use crate::ui::text::{label, paragraph};

const WIDTH: f32 = 440.0;
/// The least room between the panel and the window's edges.
const AROUND: f32 = 20.0;

const WARNINGS: [&str; 3] = [
    "In Bypass permissions mode the agent does not ask before it runs commands, edits or deletes \
     files, or reaches the network. Nothing stops a wrong or harmful command.",
    "Use it only in a sandbox: a container or VM with limited internet access that you can easily \
     restore if something breaks.",
    "By turning it on, you take responsibility for everything an agent does in this mode.",
];

pub struct Warning {
    accept: Box<dyn Fn(&mut App)>,
    no: FocusHandle,
    yes: FocusHandle,
}

impl Warning {
    /// `accept` is called when the user accepts it.
    pub fn new(accept: impl Fn(&mut App) + 'static, cx: &mut Context<Self>) -> Self {
        Self {
            accept: Box::new(accept),
            no: cx.focus_handle().tab_stop(true),
            yes: cx.focus_handle().tab_stop(true),
        }
    }
}

impl EventEmitter<DismissEvent> for Warning {}

impl Focusable for Warning {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.no.clone()
    }
}

impl Render for Warning {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let [on_no, on_yes] = [&self.no, &self.yes].map(|focus| is_ringed(focus, window, cx));
        let button = |name: &'static str, focus: &FocusHandle, on| -> Stateful<gpui::Div> {
            pressable(name, name)
                .track_focus(focus)
                .relative()
                .h(px(27.0))
                .px(px(11.0))
                .rounded(px(7.0))
                .border_1()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .child(label(SharedString::new_static(name)))
                .children(own_ring(on, 7.0, 1.0))
        };
        let no = button("No, keep it off", &self.no, on_no)
            .border_color(hsla(palette.theme.color.border.sidebar))
            .text_color(palette.high())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)));
        let yes = button("Yes, I accept", &self.yes, on_yes)
            .bg(rgba(0xe5_53_4b_29))
            .border_color(rgba(0xe5_53_4b_66))
            .text_color(gpui::rgb(0xf0_8c_84))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.emit(DismissEvent);
                (this.accept)(cx);
            }));
        let title: Hsla = gpui::rgb(0xf0_71_68).into();
        let panel = div()
            .id("bypass-warning")
            .occlude()
            .w_full()
            .max_w(px(WIDTH))
            .p(px(18.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(rgba(0xe5_53_4b_73))
            .bg(hsla(palette.theme.color.surface.sidebar))
            .shadow(vec![cast(
                gpui::black().opacity(0.45),
                [0.0, 20.0],
                50.0,
                0.0,
            )])
            // A press on the panel isn't one on what is around it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(title)
                    .child(icon(Icon::TriangleAlert, 15.0))
                    .child(label("Bypass permissions mode")),
            )
            .child(
                div()
                    .mt(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .text_size(px(12.5))
                    .line_height(relative(1.55))
                    .text_color(palette.med())
                    .children(WARNINGS.map(paragraph)),
            )
            .child(
                div()
                    .mt(px(18.0))
                    .flex()
                    .justify_end()
                    .gap(px(6.0))
                    .child(no)
                    .child(yes),
            );
        div()
            .id("bypass-scrim")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(AROUND))
            .bg(gpui::black().opacity(0.55))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(panel)
    }
}
