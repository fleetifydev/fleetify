//! Fleet's panel beside its page: how the sessions stand, what they did and
//! used, and what Fleet is asked and keeps (`dashboard/fleet-panel`).

mod ask;
mod detail;
mod memory;
mod parts;
mod rows;
mod strip;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::{Activity, FleetSnapshot, RoutingSummary, Session, SessionDetail};
use fleetify_client::{Client, ClientError};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::fleet::panel::{is_running, Ledger, Panel, DEEDS};
use fleetify_viewmodel::fleet::turn::FleetMode;
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, App, Context, Entity,
    FontWeight, Pixels, Point, Task, Window,
};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use self::ask::{AskFleet, CATCH_UP};
use self::detail::{Underway, Unfolded};
use self::memory::Memory;
use self::parts::Kit;
use self::strip::All;
use super::scene::unix_now;
use crate::assets::Icon;
use crate::session_actions;
use crate::settings::parts::line;
use crate::sidebar::menus::{open_session_menu, Opener};
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{fading, Fades};
use crate::ui::icon::icon;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;

/// How often it reads what the sessions did.
const EVERY: Duration = Duration::from_secs(5);
/// How many sessions it asks after at once.
const AT_ONCE: usize = 6;
const COMES: Duration = Duration::from_millis(220);
const OPENS: Duration = Duration::from_millis(200);
/// What it keeps clear above, below and at its left.
const AROUND: f32 = 8.0;

/// The page of one session, over the list.
struct Opened {
    id: String,
    scroll: SmoothScroll,
    unfolded: Unfolded,
    stopping: Option<Task<()>>,
    /// How many were opened before, for each comes in anew.
    nth: usize,
}

pub struct FleetPanel {
    state: Entity<AppState>,
    ledger: Ledger,
    routing: Option<RoutingSummary>,
    page: Option<Opened>,
    pages: usize,
    ask: Entity<AskFleet>,
    memory: Entity<Memory>,
    scroll: SmoothScroll,
    /// How wide its place is.
    width: f32,
    /// It was open before the page beside it was, and comes in by itself.
    comes_in: bool,
    is_shown: bool,
    is_window_seen: bool,
    reading: Option<Task<()>>,
}

/// What was read of one session: what couldn't be read is not there.
type Read = (String, Option<SessionDetail>, Option<Vec<Activity>>);

impl FleetPanel {
    pub fn new(
        state: Entity<AppState>,
        comes_in: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let seen = cx.weak_entity();
        window
            .observe_window_visibility(move |visibility, _, cx| {
                let is_seen = visibility.is_visible();
                let _ = seen.update(cx, |this, cx| {
                    this.is_window_seen = is_seen;
                    this.read_or_rest(cx);
                });
            })
            .detach();
        let this = cx.weak_entity();
        Self {
            ask: cx.new(|cx| AskFleet::new(state.clone(), this, window, cx)),
            memory: cx.new(|cx| Memory::new(state.clone(), window, cx)),
            state,
            ledger: Ledger::default(),
            routing: None,
            page: None,
            pages: 0,
            scroll: SmoothScroll::default(),
            width: 0.0,
            comes_in,
            is_shown: false,
            is_window_seen: true,
            reading: None,
        }
    }

    /// Says whether it shows, and how wide its place is. It only reads what
    /// the sessions did while it does.
    pub fn set_shown(&mut self, is_shown: bool, width: f32, cx: &mut Context<Self>) {
        self.width = width;
        if self.is_shown != is_shown {
            self.is_shown = is_shown;
            // From now on its place brings it in.
            self.comes_in &= is_shown;
            self.read_or_rest(cx);
        }
    }

    // ── What it knows ──

    /// All sessions but those that are archived or weren't given a task yet:
    /// Fleet's own too.
    fn sessions(state: &AppState) -> impl Iterator<Item = &Arc<Session>> {
        let hidden = &state.list().options.hidden;
        state.sessions().filter(move |session| {
            session.archived_at.is_none()
                && session.title.trim() != "New chat"
                && !hidden.contains(&session.id)
        })
    }

    /// Has `tell` say something of the sessions and what is known of them.
    fn tell<T>(&self, cx: &App, tell: impl FnOnce(&Panel, &AppState) -> T) -> T {
        let state = self.state.read(cx);
        let sessions: Vec<&Session> = Self::sessions(state).map(AsRef::as_ref).collect();
        let panel = Panel {
            now: unix_now(),
            sessions: &sessions,
            ledger: &self.ledger,
            routing: self.routing.as_ref(),
            fleet: state.list().fleet.as_deref(),
        };
        tell(&panel, state)
    }

    /// What Fleet is told of the sessions with a question.
    fn snapshot(&self, sees_elsewhere: bool, cx: &App) -> FleetSnapshot {
        self.tell(cx, |panel, _| panel.snapshot(sees_elsewhere))
    }

    fn read_or_rest(&mut self, cx: &mut Context<Self>) {
        if !(self.is_shown && self.is_window_seen) {
            self.reading = None;
            return;
        }
        if self.reading.is_some() {
            return;
        }
        let (client, runtime) = {
            let state = self.state.read(cx);
            (state.client.clone(), state.runtime.clone())
        };
        self.reading = Some(cx.spawn(async move |this, cx| loop {
            let ids = this.read_with(cx, |this, cx| {
                let ids = Self::sessions(this.state.read(cx));
                ids.map(|session| session.id.clone()).collect::<Vec<_>>()
            });
            let Ok(ids) = ids else { return };
            let read = runtime.spawn(read(client.clone(), ids)).await;
            let told = this.update(cx, |this, cx| match read {
                Ok((sessions, routing)) => this.take(sessions, routing, cx),
                Err(error) => tracing::error!(%error, "a read ended"),
            });
            if told.is_err() {
                return;
            }
            cx.background_executor().timer(EVERY).await;
        }));
    }

    /// Keeps what was read, and what was known of what couldn't be.
    fn take(
        &mut self,
        sessions: Vec<Read>,
        routing: Result<RoutingSummary, ClientError>,
        cx: &mut Context<Self>,
    ) {
        let there: HashSet<_> = sessions.iter().map(|(id, ..)| id.clone()).collect();
        self.ledger.details.retain(|id, _| there.contains(id));
        self.ledger.deeds.retain(|id, _| there.contains(id));
        for (id, detail, deeds) in sessions {
            if let Some(detail) = detail {
                self.ledger.details.insert(id.clone(), detail);
            }
            if let Some(deeds) = deeds {
                self.ledger.deeds.insert(id, deeds);
            }
        }
        if let Ok(routing) = routing {
            self.routing = Some(routing);
        }
        cx.notify();
    }

    // ── What is pressed ──

    fn act(&mut self, act: All, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            All::CatchUp => {
                self.ask
                    .update(cx, |ask, cx| ask.write(CATCH_UP, window, cx));
            }
            All::Stop => {
                let ids = self.tell(cx, |panel, _| panel.running());
                session_actions::stop_all(&self.state, ids, window, cx);
            }
            All::ArchiveIdle => {
                let ids = self.tell(cx, |panel, _| panel.untouched());
                session_actions::archive_idle(&self.state, ids, window, cx);
            }
        }
    }

    fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.need_servers(id, cx));
        self.pages += 1;
        self.page = Some(Opened {
            id: id.to_owned(),
            scroll: SmoothScroll::default(),
            unfolded: Unfolded::new(),
            stopping: None,
            nth: self.pages,
        });
        cx.notify();
    }

    fn close_page(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        cx.notify();
    }

    fn open_menu(
        &mut self,
        id: &str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        open_session_menu(&self.state, id, at, Opener::Panel, window, cx);
    }

    fn open_chat(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.page.take() {
            self.state
                .update(cx, |state, cx| state.open_chat(&page.id, cx));
            cx.notify();
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.page.as_mut().filter(|page| page.stopping.is_none()) else {
            return;
        };
        let state = self.state.read(cx);
        let stopped = state.runtime.spawn(state.vm.stop(&page.id));
        page.stopping = Some(cx.spawn(async move |this, cx| {
            match stopped.await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(%error, "couldn't stop a session"),
                Err(error) => tracing::error!(%error, "a stop ended"),
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(page) = &mut this.page {
                    page.stopping = None;
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.page.as_ref().and_then(|page| {
            let state = self.state.read(cx);
            state.session(&page.id).cloned()
        });
        if let Some(session) = session {
            session_actions::delete(&self.state, &session, window, cx);
        }
    }

    fn unfold(&mut self, deed: &str, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.page {
            if page.unfolded.remove(deed).is_none() {
                page.unfolded
                    .insert(deed.to_owned(), SmoothScroll::default());
            }
            cx.notify();
        }
    }

    // ── What it looks like ──

    fn title(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fades = Fades {
            rest: palette.ghost(),
            hovered: palette.med(),
            background: palette.srf(),
            duration: Duration::from_millis(100),
        };
        let close = fading("hide", "Hide Fleet", &fades, window, cx)
            .size(px(22.0))
            .rounded(px(5.0))
            .child(icon(Icon::X, 12.0))
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.update(cx, |state, cx| state.toggle_panel(cx));
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(44.0))
            // Half a pixel is rounded down here, and up today.
            .pt(px(1.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(line(palette))
            .child(
                div()
                    .flex_1()
                    .text_size(px(14.0))
                    .line_height(relative(1.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(hsla(palette.theme.color.text.primary))
                    .child(label("Fleet").spacing(-0.025)),
            )
            .child(close)
    }

    /// The page of the session that is open, if it is still there.
    fn page(&self, kit: &Kit, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opened = self.page.as_ref()?;
        let id = opened.id.as_str();
        let (page, mut underway) = self.tell(cx, |panel, state| {
            let page = panel.page(id, |slug| state.server_name(id, slug));
            let underway = Underway {
                is_running: state.session(id).is_some_and(is_running),
                stops: false,
                is_deleted: state.deleting.contains(id),
            };
            (page, underway)
        });
        let page = page?;
        underway.stops = opened.stopping.is_some();
        let body = div()
            .relative()
            .child(kit.page_head(underway, window, cx))
            .child(kit.page(&page, &opened.unfolded, window, cx));
        let opens = Animation::new(OPENS).with_easing(curve(easing::ARRIVE));
        let body = body.with_animation(("page", opened.nth), opens, |body, time| {
            body.left(px(10.0 * (1.0 - time))).opacity(time)
        });
        Some(body.into_any_element())
    }

    fn all(&self, kit: &Kit, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (figures, can_stop, can_archive, remarks, router, rows, news, fleet) =
            self.tell(cx, |panel, state| {
                (
                    panel.figures(),
                    !panel.running().is_empty(),
                    !panel.untouched().is_empty(),
                    panel.remarks(),
                    panel.router(),
                    panel.rows(),
                    panel.news(|id, slug| state.server_name(id, slug)),
                    state.list().fleet.clone(),
                )
            });
        if rows.is_empty() {
            return nobody(kit).into_any_element();
        }
        let mode = self.state.read(cx).remembered.get().fleet_mode;
        let is_co_piloted = mode != FleetMode::Manual;
        let mut act = |is_offered: bool, name, sign, act| {
            is_offered.then(|| kit.act(name, sign, act, window, cx).into_any_element())
        };
        let acts: Vec<_> = [
            act(is_co_piloted, "Catch me up", Icon::Sparkles, All::CatchUp),
            act(can_stop, "Stop all", Icon::CircleStop, All::Stop),
            act(can_archive, "Archive idle", Icon::Archive, All::ArchiveIdle),
        ]
        .into_iter()
        .flatten()
        .collect();
        let strip = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .pt(px(14.0))
            .pb(px(13.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(line(kit.palette))
            .child(kit.figures(&figures))
            .child(div().flex().flex_wrap().gap(px(5.0)).children(acts));
        let remarks = is_co_piloted.then(|| kit.remarks(&remarks, window, cx));
        let count = rows.len();
        let rows: Vec<_> = rows
            .iter()
            .map(|row| {
                let is_fleets = fleet.as_deref() == Some(row.id.as_str());
                kit.session(row, is_fleets, window, cx).into_any_element()
            })
            .collect();
        let news = (!news.is_empty()).then(|| {
            div()
                .child(kit.heading("Recent activity", news.len()))
                .child(kit.news(&news))
        });
        div()
            .child(strip)
            .children(remarks.flatten())
            .children(kit.router(&router))
            .children(is_co_piloted.then(|| self.ask.clone()))
            .child(self.memory.clone())
            .child(kit.heading("Sessions", count))
            .children(rows)
            .children(news)
            .into_any_element()
    }
}

/// What it says before there is an agent.
fn nobody(kit: &Kit) -> impl IntoElement {
    let palette = kit.palette;
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(7.0))
        .py(px(40.0))
        .px(px(16.0))
        .text_size(px(12.0))
        .line_height(relative(1.5))
        .child(
            div()
                .text_color(palette.ghost())
                .child(icon(Icon::FileText, 20.0).stroke(1.5)),
        )
        .child(
            div()
                .text_color(palette.low())
                .child(label("No agents yet.")),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(palette.ghost())
                .child(label("Spawn one from the canvas to start.")),
        )
}

/// Reads what these sessions did and used, and what the routers do.
async fn read(
    client: Client,
    ids: Vec<String>,
) -> (Vec<Read>, Result<RoutingSummary, ClientError>) {
    let turns = Arc::new(Semaphore::new(AT_ONCE));
    let mut reads = JoinSet::new();
    for id in ids {
        let (client, turns) = (client.clone(), turns.clone());
        reads.spawn(async move {
            let _turn = turns.acquire().await;
            let both = tokio::join!(client.session_detail(&id), client.activity(&id, DEEDS));
            (id, both.0.ok(), both.1.ok())
        });
    }
    tokio::join!(reads.join_all(), client.routing_summary())
}

impl Render for FleetPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        // Its borders are on both sides.
        let room = self.width - AROUND - 2.0;
        let kit = Kit::new(palette, room, cx);
        self.ask.update(cx, |ask, _| ask.set_room(room));
        self.memory.update(cx, |memory, _| memory.set_room(room));
        let (page, name) = (self.page(&kit, window, cx), "panel page");
        let (scroll, name, body) = match (page, &self.page) {
            (Some(body), Some(opened)) => (opened.scroll.clone(), name, body),
            _ => (self.scroll.clone(), "panel", self.all(&kit, window, cx)),
        };
        let area = scroll.area(name, window, cx).child(body);
        let shadow =
            |y: f32, blur: f32, alpha: f32| cast(gpui::black().opacity(alpha), [0.0, y], blur, 0.0);
        let title = self.title(palette, window, cx);
        let panel = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .rounded(px(10.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.sidebar))
            .shadow(vec![shadow(1.0, 2.0, 0.30), shadow(4.0, 12.0, 0.18)])
            .overflow_hidden()
            .child(title)
            .child(scroll.with_thumb(name, area, palette).flex_1().min_h_0());
        let comes = Animation::new(COMES).with_easing(curve(easing::ARRIVE));
        let panel = if self.comes_in {
            panel
                .with_animation("comes in", comes, |panel, time| {
                    panel.left(px(40.0 * (1.0 - time))).opacity(time)
                })
                .into_any_element()
        } else {
            panel.into_any_element()
        };
        div()
            .size_full()
            .pt(px(AROUND))
            .pb(px(AROUND))
            .pl(px(AROUND))
            .child(panel)
    }
}
