//! What a plugin really has in it, where that is more than it says, and where
//! the user's own changes to one went (`install/InventoryReview.tsx`).

use fleetify_client::protocol::PluginReview;
use fleetify_viewmodel::plugins::{excess_name, inventory, moved_at, ServerRow};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, Pixels, SharedString, Window,
};

use super::kit::{
    button, buttons, dialog, over_part, points, title, wrong_line, Agree, Dialog, Frame, Parts,
    Skin, CAUTION,
};
use super::store::PluginStore;
use crate::assets::{mono, Icon};
use crate::state::AppState;
use crate::theme::{palette, Palette};
use crate::ui::follow::Follower;
use crate::ui::icon::icon;
use crate::ui::rich::{rich, Look, Wrap};
use crate::ui::text::label;

/// What a box has around what is in it, its edge included.
const AROUND: f32 = 13.0;
/// How far the points of a list are from its side.
const POINTS: f32 = 18.0;

/// A box that has the user look.
fn caution(y: f32) -> Div {
    let yellow: Hsla = gpui::rgb(CAUTION).into();
    div()
        .py(px(y))
        .px(px(12.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(yellow.opacity(0.35))
        .bg(yellow.opacity(0.08))
        .text_size(px(12.0))
}

/// The warning, what there is more of, and all that is really in there. The box
/// is `width` wide.
pub fn found_in(review: &PluginReview, width: Pixels, palette: Palette, cx: &App) -> Div {
    const LEADING: f32 = 1.6;
    let room = width - px(2.0 * AROUND + POINTS);
    let code = Look {
        family: Some(mono(cx)),
        ..Look::default()
    };
    let dim = Look {
        color: Some(palette.dim()),
        ..Look::default()
    };
    let list = |all: Vec<AnyElement>| points(all, [12.0, LEADING]);
    let more = review.excess.iter().map(|more| {
        let (found, kind) = (more.found, excess_name(&more.kind));
        let text = format!("{found} {kind} ({} listed)", more.declared);
        label(text).into_any_element()
    });
    let (servers, rest) = inventory(&review.inventory);
    let server = |server: ServerRow| {
        let what = Look {
            family: code.family.clone(),
            ..dim.clone()
        };
        let line = vec![
            (server.name.into(), code.clone()),
            (" ".into(), Look::default()),
            (server.what.into(), what),
        ];
        let notes = server.notes.into_iter().map(|note| {
            let note = rich(vec![(note.into(), dim.clone())]);
            div().text_size(px(11.0)).child(note.within(room))
        });
        div()
            .child(rich(line).wrap(Wrap::Letters).within(room))
            .children(notes)
            .into_any_element()
    };
    let section = |name: &str, all: Vec<AnyElement>| {
        let head = over_part(name, 10.0, palette.ghost()).mb(px(4.0));
        div().child(head).child(list(all))
    };
    let servers: Vec<_> = servers.into_iter().map(server).collect();
    let servers = (!servers.is_empty()).then(|| section("MCP servers", servers));
    let rest = rest.into_iter().map(|(name, all)| {
        let all = all.iter().map(|name| {
            let name = rich(vec![(name.clone().into(), code.clone())]);
            name.within(room).into_any_element()
        });
        section(name, all.collect())
    });
    let warning = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui::rgb(CAUTION))
        .child(icon(Icon::TriangleAlert, 13.0))
        .child(label("It ships more than its listing shows"));
    let says = div()
        .text_color(palette.dim())
        .child(label("It installs exactly this:"));
    caution(10.0)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .text_color(palette.high())
        .child(warning)
        .child(list(more.collect()).text_color(palette.med()))
        .child(says)
        .children(servers)
        .children(rest)
}

/// An update that brings more than it says, for the user to agree to. Several
/// that wait show one after another.
pub struct ReviewDialog {
    state: Entity<AppState>,
    store: Entity<PluginStore>,
    focus: FocusHandle,
    follower: Follower,
    /// The install whose update shows.
    shown: String,
}

impl ReviewDialog {
    /// None if nothing waits.
    pub fn new(state: Entity<AppState>, cx: &mut App) -> Option<Entity<Self>> {
        let store = state.read(cx).plugins.clone();
        let shown = store.read(cx).known().review()?.id.clone();
        Some(cx.new(|cx| {
            cx.observe(&store, |this: &mut Self, store, cx| {
                let known = store.read(cx).known();
                match known.review() {
                    Some(next) => this.shown.clone_from(&next.id),
                    None => cx.emit(DismissEvent),
                }
                cx.notify();
            })
            .detach();
            Self {
                state,
                store,
                focus: cx.focus_handle(),
                follower: Follower::default(),
                shown,
            }
        }))
    }
}

impl EventEmitter<DismissEvent> for ReviewDialog {}

impl Focusable for ReviewDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for ReviewDialog {
    fn is_busy(&self, cx: &App) -> bool {
        self.store.read(cx).is_updating(&self.shown)
    }

    fn follower(&mut self) -> &mut Follower {
        &mut self.follower
    }

    fn agree(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let id = self.shown.clone();
        self.store.update(cx, |store, cx| {
            let review = store.known().review().filter(|review| review.id == id);
            let agreed = review.map(|review| review.found.fingerprint.clone());
            if agreed.is_some() && !store.is_updating(&id) {
                store.update(&id, agreed, cx);
            }
        });
    }

    /// Leaves this update, and shows the next one.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        let id = self.shown.clone();
        self.store
            .update(cx, |store, cx| store.dismiss_review(&id, cx));
    }
}

impl Render for ReviewDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const FRAME: Frame = Frame {
            width: 480.0,
            gap: 14.0,
            comes_in: false,
        };
        let palette = palette(window, cx);
        let store = self.store.read(cx);
        let known = store.known();
        let is_busy = store.is_updating(&self.shown);
        let review = known.review().filter(|review| review.id == self.shown);
        let found = review.map(|review| {
            let width = FRAME.room(&self.state, window, cx);
            found_in(&review.found, width, palette, cx)
        });
        let failure = known.failure(&self.shown).filter(|_| !is_busy);
        let failure = failure.map(|why| wrong_line(why.to_owned(), 12.0));
        let agree = Agree {
            says: if is_busy {
                "Updating…"
            } else {
                "Update anyway"
            },
            can: !is_busy,
            is_dangerous: false,
        };
        let name = format!("Review update to {}", self.shown);
        let mut parts = Parts::default();
        parts.extend([title(name, palette).into_any_element()]);
        parts.extend(found.map(IntoElement::into_any_element));
        parts.extend(failure.map(IntoElement::into_any_element));
        parts.extend([buttons(&agree, palette, window, cx).into_any_element()]);
        let focus = self.focus.clone();
        dialog(self, &FRAME, &focus, parts, window, cx)
    }
}

/// Where an update, an uninstall or turning a plugin off has just moved the
/// user's changes to its files.
pub fn notices(
    store: &Entity<PluginStore>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Option<Div> {
    let all = store.read(cx).known().notices().to_vec();
    if all.is_empty() {
        return None;
    }
    let mut shown = Vec::with_capacity(all.len());
    for notice in all {
        let plugin = notice.plugin;
        let says = format!("Your changes to {plugin} were moved to {}", notice.path);
        let store = store.clone();
        let id = SharedString::from(plugin.clone());
        let dismiss = window.with_id(id.clone(), |window| {
            let skin = Skin::still(palette.dim(), None, None, 2.0);
            button("Dismiss", skin, true, window, cx)
                .child(label("×"))
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.dismiss_notice(&plugin, cx));
                })
        });
        let says = rich(vec![(says.into(), Look::default())]).wrap(Wrap::Letters);
        shown.push(
            caution(8.0)
                .id(id)
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_color(palette.high())
                .child(div().flex_1().min_w_0().child(says))
                .child(dismiss),
        );
    }
    let shown = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .mb(px(10.0))
        .children(shown);
    Some(shown)
}

/// The folders with the user's changes that are still kept.
pub fn backups(store: &Entity<PluginStore>, palette: Palette, cx: &App) -> Option<Div> {
    let all = store.read(cx).known().backups();
    if all.is_empty() {
        return None;
    }
    let all = all.iter().map(|backup| {
        let when = moved_at(backup).and_then(chrono::DateTime::from_timestamp_millis);
        let when = when.map_or_else(
            || backup.time.clone(),
            |when| {
                let when = when.with_timezone(&chrono::Local);
                when.format("%-m/%-d/%Y, %-I:%M:%S %p").to_string()
            },
        );
        let says = format!("{} · {when} · {}", backup.plugin, backup.path);
        rich(vec![(says.into(), Look::default())])
            .wrap(Wrap::Letters)
            .into_any_element()
    });
    const NAME: &str = "Backups of your changes (kept 30 days)";
    let shown = div()
        .mb(px(10.0))
        .text_color(palette.med())
        .child(over_part(NAME, 10.0, palette.ghost()).mb(px(4.0)))
        .child(points(all, [12.0, 1.6]));
    Some(shown)
}
