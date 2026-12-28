//! What opens from the mark next to the field (`PresenceCard` in
//! `chat/presence.tsx`): the agent, what it did in this chat, how often the
//! user was here lately, and what to ask next.

use std::sync::Arc;
use std::time::Duration;

use fleetify_desktop::system::local_offset;
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::about::{says, About, Lately, Tile, Work};
use fleetify_viewmodel::chat::composer::Presence;
use fleetify_viewmodel::chat::Message;
use fleetify_viewmodel::sessions::list::folder_name;
use fleetify_viewmodel::steps::Names;
use gpui::{
    deferred, div, prelude::*, px, rgb, Animation, AnimationExt as _, AnyElement, Context, Div,
    ElementId, Entity, FontWeight, MouseButton, MouseDownEvent, Size, Stateful, Window,
};

use super::presence::{Mark, Place};
use super::{Composer, Open};
use crate::assets::Icon;
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, pressable, soft_ring};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, lettered};

const WIDTH: f32 = 300.0;
const COMES: Duration = Duration::from_millis(280);
/// How high it gets, and what it leaves of the window.
const MOST: f32 = 640.0;
const LEAVES: f32 = 160.0;
const MARK: Size<f32> = Size {
    width: 22.0,
    height: 22.0,
};
/// How strong the days' colours are, by how much went on.
const DAYS: [f32; 5] = [0.06, 0.16, 0.3, 0.5, 0.75];

const AMBER: u32 = 0xe2_ac_48;
const RED: u32 = 0xec_78_78;

/// The card while it is open.
pub(super) struct Card {
    /// When it opened: its times are of then.
    now: i64,
    lately: Lately,
    work: Work,
    /// What `work` was counted from.
    messages: Arc<Vec<Arc<Message>>>,
    context: u64,
    mark: Entity<Mark>,
    place: Place,
    scroll: SmoothScroll,
}

impl Composer {
    pub(super) fn is_card_open(&self) -> bool {
        matches!(self.open, Some(Open::Agent(_)))
    }

    pub(super) fn toggle_card(&mut self, cx: &mut Context<Self>) {
        if self.is_card_open() {
            self.close_menu(cx);
            return;
        }
        let now = chrono::Utc::now().timestamp_millis();
        let state = self.state.read(cx);
        let sessions = state.sessions().map(|session| &**session);
        let lately = Lately::of(sessions, &state.chats().prompted(), now, local_offset);
        let work = self.work(now, cx);
        let place = Place::default();
        let presence = self.says.0;
        let mark = cx.new(|cx| {
            let mut mark = Mark::new(place.clone());
            mark.show(presence, cx);
            mark
        });
        self.open = Some(Open::Agent(Card {
            now,
            lately,
            work,
            messages: self.seen.messages.clone(),
            context: self.context(cx).percent(),
            mark,
            place,
            scroll: SmoothScroll::default(),
        }));
        cx.notify();
    }

    /// Counts anew what the agent did, if the card shows it.
    pub(super) fn look_at_work(&mut self, cx: &mut Context<Self>) {
        let Some(Open::Agent(card)) = &self.open else {
            return;
        };
        // While an answer is written, only that changes.
        let context = self.context(cx).percent();
        if card.context == context && Arc::ptr_eq(&card.messages, &self.seen.messages) {
            return;
        }
        let work = self.work(card.now, cx);
        if let Some(Open::Agent(card)) = &mut self.open {
            card.work = work;
            card.messages = self.seen.messages.clone();
            card.context = context;
        }
    }

    /// The card's mark says what the one next to the field does.
    pub(super) fn show_in_card(&self, presence: Presence, cx: &mut Context<Self>) {
        if let Some(Open::Agent(card)) = &self.open {
            card.mark.update(cx, |mark, cx| mark.show(presence, cx));
        }
    }

    fn work(&self, now: i64, cx: &Context<Self>) -> Work {
        let state = self.state.read(cx);
        let server = |slug: &str| state.server_name(&self.session, slug);
        let agent = |id: &str| state.session(id).map(|session| session.title.clone());
        let session = state.session(&self.session);
        let about = About {
            context: self.context(cx).percent(),
            created_at: session.map(|session| &*session.created_at),
            now,
            names: Names {
                server: &server,
                agent: &agent,
            },
        };
        // What the app wrote there of itself is nothing the agent did.
        let messages = match self.choices.is_draft() {
            true => &[][..],
            false => &self.seen.messages[..],
        };
        Work::of(messages, about)
    }

    pub(super) fn card(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(Open::Agent(card)) = &self.open else {
            return None;
        };
        let folder = self.choices.session().filter(|_| self.hub.is_none());
        let folder = folder.map(|s| folder_name(&s.project_path));
        let session = match folder.filter(|folder| !folder.is_empty()) {
            Some(folder) => format!("This session · {folder}"),
            None => "This session".to_owned(),
        };
        let tiles = card.work.tiles.iter().enumerate();
        let tiles = tiles.map(|(nth, of)| tile(of, nth, palette));
        let ideas = card.work.ideas.iter().enumerate();
        let ideas: Vec<_> = ideas
            .map(|(nth, idea)| self.idea(nth, idea, palette, window, cx))
            .collect();
        let whole = div()
            .flex()
            .flex_col()
            .child(self.who(card, palette))
            .child(section(palette).child(lately(card, palette)))
            .child(
                section(palette)
                    .child(headed(session, palette))
                    .child(div().grid().grid_cols(3).gap(px(4.0)).children(tiles)),
            )
            .children(touched(&card.work, palette))
            .children(recent(&card.work, palette))
            .child(
                section(palette)
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(ideas),
            );
        let most = (f32::from(window.viewport_size().height) - LEAVES).min(MOST);
        let area = card
            .scroll
            .area("agent", window, cx)
            .max_h(px(most - 2.0))
            .child(whole);
        let shadow = cast(gpui::black().opacity(0.6), [0.0, 18.0], 44.0, -14.0);
        let shown = lettered(div(), palette)
            .id("agent-card")
            .absolute()
            .occlude()
            .left_0()
            .bottom(px(8.0))
            .w(px(WIDTH))
            .rounded(px(12.0))
            .border_1()
            .border_color(palette.fg(0.1))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // The mark closes it itself.
                if !this.opener.get().contains(&event.position) && this.is_card_open() {
                    this.close_menu(cx);
                }
            }))
            .child(card.scroll.with_thumb("agent-card", area, palette))
            .child(card.mark.clone());
        let comes = Animation::new(COMES).with_easing(curve(easing::GLIDE));
        let shown = shown.with_animation("in", comes, |card, time| {
            card.opacity(time).bottom(px(8.0 - 6.0 * (1.0 - time)))
        });
        // Over what a new session offers above its row, but under a dialog.
        Some(if self.state.read(cx).overlays.read(cx).is_busy() {
            shown.into_any_element()
        } else {
            deferred(shown).with_priority(1).into_any_element()
        })
    }

    fn who(&self, card: &Card, palette: Palette) -> Div {
        let (presence, says) = (&self.says.0, says(&self.seen, &self.says.1));
        let color = match presence {
            Presence::Asks => rgb(AMBER).into(),
            _ => palette.med(),
        };
        let mark = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.0))
            .rounded(px(10.0))
            .bg(palette.fg(0.06))
            .text_color(color)
            .child(card.place.keep(MARK));
        let name = div()
            .text_size(px(13.5))
            .font_weight(FontWeight::MEDIUM)
            .child(label(self.choices.model.clone()));
        let says = div()
            .mt(px(1.0))
            .text_size(px(sizes::S12))
            .text_color(palette.dim())
            .child(label(says.to_owned()).cut());
        div()
            .flex()
            .items_center()
            .gap(px(11.0))
            .pt(px(12.0))
            .px(px(12.0))
            .pb(px(10.0))
            .child(mark)
            .child(div().flex_1().min_w_0().child(name).child(says))
    }

    fn idea(
        &self,
        nth: usize,
        idea: &str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let asks = idea.to_owned();
        let button = window.with_id(("idea", nth), |window| {
            let quick = Duration::from_millis(150);
            let hover = Hover::of("hover", window, cx);
            let on = hover.is_on(cx);
            let wash = palette.fg(if on { 0.1 } else { 0.06 });
            let wash = faded("wash", wash, quick, window, cx);
            let color = if on { palette.high() } else { palette.med() };
            let color = faded("color", color, quick, window, cx);
            let button = pressable(("idea", nth), idea.to_owned());
            soft_ring(button, 7.0, palette, window, cx)
                .justify_center()
                .min_h(px(26.0))
                .max_w_full()
                .py(px(3.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(wash)
                .text_size(px(sizes::S12))
                .text_color(color)
                .on_hover(hover.listen())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_menu(cx);
                    this.set_text(&asks, window, cx);
                    this.focus(window, cx);
                }))
                .child(div().min_w_0().text_center().child(idea.to_owned()))
        });
        comes(button, ("idea-in", nth), 100 + 50 * nth as u64)
    }
}

/// Lets a part come in `after` so many milliseconds.
fn comes(part: Stateful<Div>, id: impl Into<ElementId>, after: u64) -> AnyElement {
    const TAKES: f32 = 300.0;
    let after = after as f32;
    let along = curve(easing::GLIDE);
    let whole = Animation::new(Duration::from_secs_f32((after + TAKES) / 1000.0));
    part.relative()
        .with_animation(id, whole, move |part, time| {
            let time = ((time * (after + TAKES) - after) / TAKES).clamp(0.0, 1.0);
            let time = along(time);
            part.opacity(time).top(px(4.0 * (1.0 - time)))
        })
        .into_any_element()
}

fn section(palette: Palette) -> Div {
    div()
        .py(px(10.0))
        .px(px(12.0))
        .border_t_1()
        .border_color(palette.fg(0.07))
}

fn headed(name: impl Into<gpui::SharedString>, palette: Palette) -> Div {
    div()
        .mb(px(6.0))
        .text_size(px(sizes::S11))
        .text_color(palette.dim())
        .child(label(name).cut())
}

fn lately(card: &Card, palette: Palette) -> Div {
    let amber = gpui::Hsla::from(rgb(AMBER));
    let dot = div()
        .flex_none()
        .size(px(6.0))
        .rounded_full()
        .bg(amber)
        .shadow(vec![cast(amber.opacity(0.16), [0.0, 0.0], 0.0, 3.0)]);
    let milestone = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(sizes::S13))
        .child(dot)
        .child(label(card.work.milestone(&card.lately)));
    let last = card.lately.days.len() - 1;
    let days = card.lately.days.iter().enumerate().map(|(nth, level)| {
        let after = 18.0 * nth as f32;
        let whole = Animation::new(Duration::from_secs_f32((after + 450.0) / 1000.0));
        let along = curve(easing::GLIDE);
        let day = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .rounded(px(3.0))
            .bg(palette.fg(DAYS[usize::from(*level).min(4)]))
            .when(nth == last, |day| {
                day.shadow(vec![cast(palette.fg(0.3), [0.0, 0.0], 0.0, 1.0)])
            });
        let day = day.with_animation(("day", nth), whole, move |day, time| {
            let time = ((time * (after + 450.0) - after) / 450.0).clamp(0.0, 1.0);
            let time = along(time);
            day.opacity(time).h(px(16.0 * (0.3 + 0.7 * time)))
        });
        div().relative().flex_1().h(px(16.0)).child(day)
    });
    let days = div().flex().gap(px(3.0)).children(days);
    let strong = |count: u32| {
        div()
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.med())
            .child(label(count.to_string()).tabular())
    };
    let counted = |count: u32, what: &str| {
        let s = if count == 1 { "" } else { "s" };
        label(format!("\u{a0}{what}{s}"))
    };
    let Lately {
        sessions,
        projects,
        prompts,
        ..
    } = card.lately;
    let week = div()
        .flex()
        .text_size(px(sizes::S12))
        .text_color(palette.dim())
        .child(label("This week:\u{a0}"))
        .child(strong(sessions))
        .child(counted(sessions, "session"))
        .when(projects > 0, |week| {
            week.child(label("\u{a0}in\u{a0}"))
                .child(strong(projects))
                .child(counted(projects, "project"))
        })
        .when(prompts > 0, |week| {
            week.child(label("\u{a0}·\u{a0}"))
                .child(strong(prompts))
                .child(label("\u{a0}prompts"))
        });
    div()
        .flex()
        .flex_col()
        .gap(px(9.0))
        .child(milestone)
        .child(days)
        .child(week)
}

fn tile(tile: &Tile, nth: usize, palette: Palette) -> AnyElement {
    let color = if tile.is_bad {
        rgb(RED).into()
    } else {
        palette.dim()
    };
    let more = tile.more.clone().map(|more| {
        div()
            .mt(px(1.0))
            .text_size(px(10.5))
            .text_color(color)
            .child(label(more).tabular().cut())
    });
    let shown = div()
        .id(("tile", nth))
        .min_w_0()
        .py(px(7.0))
        .px(px(8.0))
        .rounded(px(8.0))
        .bg(palette.fg(0.035))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(palette.dim())
                .child(label(tile.name.clone()).cut()),
        )
        .child(
            div()
                .mt(px(2.0))
                .text_size(px(sizes::S15))
                .font_weight(FontWeight::MEDIUM)
                .child(label(tile.value.clone()).spacing(-0.01).tabular()),
        )
        .children(more);
    comes(shown, ("tile-in", nth), 40 + 25 * nth as u64)
}

fn touched(work: &Work, palette: Palette) -> Option<Div> {
    let rows = work.touched.iter().map(|touched| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .min_h(px(22.0))
            .text_size(px(sizes::S12_5))
            .text_color(palette.low())
            .child(div().min_w_0().child(label(touched.file.clone()).cut()))
            .child(
                div()
                    .flex_none()
                    .text_size(px(sizes::S11_5))
                    .text_color(palette.dim())
                    .child(label(format!("{}×", touched.times)).tabular()),
            )
    });
    let section = section(palette).child(headed("Most touched", palette));
    (!work.touched.is_empty()).then(|| section.children(rows))
}

fn recent(work: &Work, palette: Palette) -> Option<Div> {
    let rows = work.recent.iter().enumerate().map(|(nth, did)| {
        let shown = icon(Icon::of_step(&did.icon), 13.0).stroke(1.8);
        let row = div()
            .id(("step", nth))
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_h(px(24.0))
            .text_size(px(sizes::S12_5))
            .text_color(palette.low())
            .child(div().flex_none().text_color(palette.dim()).child(shown))
            .child(div().min_w_0().child(label(did.line.clone()).cut()));
        comes(row, ("step-in", nth), 60 + 45 * nth as u64)
    });
    let section = section(palette).child(headed("Lately", palette));
    (!work.recent.is_empty()).then(|| section.children(rows))
}
