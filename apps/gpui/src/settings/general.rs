//! Settings → General (`settings/general/`).

use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fleetify_client::protocol::ElsewhereSwitch;
use fleetify_desktop::config::{self, Switch};
use fleetify_desktop::sound;
use fleetify_host::updates::{CHECK, RESTART};
use fleetify_host::{load_agents, telemetry};
use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Bounds, Context, Div, Entity, FontWeight,
    PathPromptOptions, Pixels, SharedString, Task, Window,
};
use tokio::sync::mpsc::{self, UnboundedSender};

use super::bypass::Warning;
use super::parts::{
    button, card, heading, line, loading, medium, row, small_text, switch, Row, Tone, Tones,
};
use crate::assets::Icon;
use crate::state::AppState;
use crate::theme::{hsla, palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// Said when a save fails without a reason of its own.
const NOT_SAVED: &str = "Couldn't save this setting.";

/// What the app's settings file holds of this page.
const SWITCHES: [Switch; 10] = [
    Switch::LaunchOnStartup,
    Switch::RestoreLastSession,
    Switch::KeepRunning,
    Switch::Notifications,
    Switch::NotifyOnErrors,
    Switch::NotifyOnBudget,
    Switch::DoNotDisturb,
    Switch::AutomaticUpdates,
    Switch::BypassPermissions,
    Switch::Attribution,
];

#[derive(Clone, Default)]
struct Settings {
    switches: HashMap<Switch, bool>,
    folder: Option<SharedString>,
}

impl Settings {
    fn read(dir: &Path) -> Self {
        let config = config::load_config_from(dir);
        Self {
            switches: SWITCHES
                .map(|switch| (switch, config::switch_from(&config, switch)))
                .into(),
            folder: config::default_folder_from(&config).map(|folder| folder.to_owned().into()),
        }
    }

    fn is_on(&self, switch: Switch) -> bool {
        self.switches.get(&switch).copied().unwrap_or_default()
    }

    fn set(&mut self, change: &Change) {
        match change {
            Change::Switch(switch, on) => {
                self.switches.insert(*switch, *on);
            }
            Change::Folder(folder) => self.folder.clone_from(folder),
        }
    }

    /// What the setting that `change` changes is here.
    fn before(&self, change: &Change) -> Change {
        match change {
            Change::Switch(switch, _) => Change::Switch(*switch, self.is_on(*switch)),
            Change::Folder(_) => Change::Folder(self.folder.clone()),
        }
    }
}

#[derive(Clone)]
enum Change {
    Switch(Switch, bool),
    Folder(Option<SharedString>),
}

/// The setting that a [`Change`] is of: a switch, or the folder.
type Setting = Option<Switch>;

impl Change {
    fn of(&self) -> Setting {
        match self {
            Self::Switch(switch, _) => Some(*switch),
            Self::Folder(_) => None,
        }
    }

    fn save(&self, dir: &Path) -> Result<(), String> {
        match self {
            Self::Switch(switch, on) => config::save_switch(dir, *switch, *on),
            Self::Folder(folder) => config::save_default_folder(dir, folder.as_deref()),
        }
    }
}

/// What can be sent to Fleetify, and to the analytics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Sending {
    Dashboard,
    Analytics,
}

/// The switches for the sessions in other apps, which the backend keeps.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Elsewhere {
    All,
    Of(String),
    /// Fleet reads what they are at.
    Seen,
}

/// The switches under the one for all of them.
#[derive(Default)]
enum Under {
    #[default]
    Unread,
    Reading,
    Failed,
    Read {
        agents: Vec<ElsewhereSwitch>,
        is_seen: bool,
    },
}

pub struct General {
    state: Entity<AppState>,
    scroll: SmoothScroll,
    /// What shows, and what the file holds. Nothing until it is read.
    settings: Option<Settings>,
    kept: Settings,
    errors: HashMap<Setting, SharedString>,
    /// The changes to save, one after the other.
    saves: Option<UnboundedSender<Change>>,
    _reading: Task<()>,

    sends: HashMap<Sending, bool>,
    sending: Vec<Sending>,
    send_errors: HashMap<Sending, SharedString>,

    /// Whether they show, which counts as on until it is known.
    shows_elsewhere: bool,
    knows_elsewhere: bool,
    under: Under,
    saving: Vec<Elsewhere>,
    elsewhere_errors: Vec<Elsewhere>,

    /// Where the switch for the modes that never ask is drawn.
    bypass_at: Rc<Cell<Bounds<Pixels>>>,
    pointing: Option<Pointing>,
    is_lit: bool,
    unlit: Task<()>,
}

/// The way to the switch for the modes that never ask, once the page stands
/// still.
struct Pointing {
    since: Instant,
    top: Pixels,
    still: u8,
}

impl General {
    pub fn new(state: Entity<AppState>, scroll: SmoothScroll, cx: &mut Context<Self>) -> Self {
        let (dir, runtime, agents, services) = {
            let state = state.read(cx);
            let dir = state.services.data_dir().unwrap_or_default();
            (
                dir,
                state.runtime.clone(),
                state.agents.clone(),
                state.services.clone(),
            )
        };
        let read = runtime.spawn_blocking({
            let dir = dir.clone();
            move || Settings::read(&dir)
        });
        let reading = cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.kept = read.clone();
                this.settings = Some(read);
                cx.notify();
            });
        });
        let (saves, mut asked) = mpsc::unbounded_channel::<Change>();
        // It goes on after the page is closed, until all is saved.
        cx.spawn(async move |this, cx| {
            while let Some(change) = asked.recv().await {
                let saved = runtime.spawn_blocking({
                    let (dir, change) = (dir.clone(), change.clone());
                    move || change.save(&dir)
                });
                let saved = saved.await.unwrap_or_else(|_| Err(NOT_SAVED.to_owned()));
                if saved.is_ok() && change.of() == Some(Switch::BypassPermissions) {
                    let (services, agents) = (services.clone(), agents.clone());
                    runtime.spawn(async move { load_agents(&*services, &agents).await });
                }
                let _ = this.update(cx, |this, cx| {
                    this.saved(&change, saved);
                    cx.notify();
                });
            }
        })
        .detach();
        let launch = state.read(cx).launch.clone();
        cx.observe(&launch, |_, _, cx| cx.notify()).detach();
        let (dashboard, analytics) = telemetry::is_sending();
        let mut page = Self {
            state,
            scroll,
            settings: None,
            kept: Settings::default(),
            errors: HashMap::new(),
            saves: Some(saves),
            _reading: reading,
            sends: [
                (Sending::Dashboard, dashboard),
                (Sending::Analytics, analytics),
            ]
            .into(),
            sending: Vec::new(),
            send_errors: HashMap::new(),
            shows_elsewhere: true,
            knows_elsewhere: false,
            under: Under::Unread,
            saving: Vec::new(),
            elsewhere_errors: Vec::new(),
            bypass_at: Rc::default(),
            pointing: None,
            is_lit: false,
            unlit: Task::ready(()),
        };
        page.read_elsewhere(cx);
        page
    }

    fn is_on(&self, switch: Switch) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|settings| settings.is_on(switch))
    }

    /// Shows a change, and saves it.
    fn change(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        settings.set(&change);
        if let Some(saves) = &self.saves {
            // The other end is there as long as this one.
            let _ = saves.send(change);
        }
        cx.notify();
    }

    /// Takes a change back that couldn't be saved.
    fn saved(&mut self, change: &Change, saved: Result<(), String>) {
        let shown = self.settings.get_or_insert_default();
        match saved {
            Ok(()) => {
                self.kept.set(change);
                shown.set(change);
                self.errors.remove(&change.of());
            }
            Err(why) => {
                shown.set(&self.kept.before(change));
                self.errors.insert(change.of(), why.into());
            }
        }
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(folder) = paths.first().map(|path| path.display().to_string()) else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.change(Change::Folder(Some(folder.into())), cx);
            });
        })
        .detach();
    }

    /// Asks before the modes that never ask can be picked.
    fn turn_bypass(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const BYPASS: Switch = Switch::BypassPermissions;
        self.errors.remove(&Some(BYPASS));
        if self.is_on(BYPASS) {
            return self.change(Change::Switch(BYPASS, false), cx);
        }
        let this = cx.weak_entity();
        let accept = move |cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.change(Change::Switch(BYPASS, true), cx));
        };
        let warning = cx.new(|cx| Warning::new(accept, cx));
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| {
            overlays.open_dialog(&warning, window, cx);
        });
    }

    /// Turns what is sent on or off.
    fn turn_sending(&mut self, what: Sending, cx: &mut Context<Self>) {
        if self.sending.contains(&what) {
            return;
        }
        self.sending.push(what);
        let on = !self.sends[&what];
        self.sends.insert(what, on);
        let (services, runtime) = {
            let state = self.state.read(cx);
            (state.services.clone(), state.runtime.clone())
        };
        let done = runtime.spawn(async move {
            let dir = services.data_dir().unwrap_or_default();
            match what {
                Sending::Dashboard => telemetry::choose_cloud_sync(&dir, on).await,
                Sending::Analytics => telemetry::choose_analytics(&dir, on),
            }
        });
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|_| Err(NOT_SAVED.to_owned()));
            let _ = this.update(cx, |this, cx| {
                this.sending.retain(|other| *other != what);
                match done {
                    Ok(()) => this.send_errors.remove(&what),
                    Err(why) => this.send_errors.insert(what, why.into()),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn read_elsewhere(&mut self, cx: &mut Context<Self>) {
        let (client, runtime) = {
            let state = self.state.read(cx);
            (state.client.clone(), state.runtime.clone())
        };
        let asked = runtime.spawn(async move { client.shows_elsewhere().await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(shows)) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                // The user may have turned it meanwhile.
                if !this.knows_elsewhere && !this.saving.contains(&Elsewhere::All) {
                    this.shows_elsewhere = shows;
                    this.knows_elsewhere = true;
                    this.read_under(cx);
                }
            });
        })
        .detach();
    }

    /// Reads the switches under the one for all, once they have a meaning.
    fn read_under(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let is_unread = matches!(self.under, Under::Unread | Under::Failed);
        if !(self.shows_elsewhere && self.knows_elsewhere && is_unread) {
            return;
        }
        self.under = Under::Reading;
        let (client, runtime) = {
            let state = self.state.read(cx);
            (state.client.clone(), state.runtime.clone())
        };
        let asked = runtime.spawn(async move {
            tokio::try_join!(client.elsewhere_switches(), client.fleet_sees_elsewhere())
        });
        cx.spawn(async move |this, cx| {
            let read = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.under = match read {
                    Ok(Ok((agents, is_seen))) => Under::Read { agents, is_seen },
                    _ => Under::Failed,
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn is_elsewhere(&self, which: &Elsewhere) -> Option<bool> {
        match (which, &self.under) {
            (Elsewhere::All, _) => Some(self.shows_elsewhere),
            (Elsewhere::Seen, Under::Read { is_seen, .. }) => Some(*is_seen),
            (Elsewhere::Of(id), Under::Read { agents, .. }) => {
                let agent = agents.iter().find(|agent| agent.id == *id);
                agent.map(|agent| agent.enabled)
            }
            _ => None,
        }
    }

    fn set_elsewhere(&mut self, which: &Elsewhere, on: bool) {
        match (which, &mut self.under) {
            (Elsewhere::All, _) => self.shows_elsewhere = on,
            (Elsewhere::Seen, Under::Read { is_seen, .. }) => *is_seen = on,
            (Elsewhere::Of(id), Under::Read { agents, .. }) => {
                for agent in agents.iter_mut().filter(|agent| agent.id == *id) {
                    agent.enabled = on;
                }
            }
            _ => {}
        }
    }

    fn turn_elsewhere(&mut self, which: Elsewhere, cx: &mut Context<Self>) {
        let Some(was) = self.is_elsewhere(&which) else {
            return;
        };
        if self.saving.contains(&which) {
            return;
        }
        self.saving.push(which.clone());
        self.set_elsewhere(&which, !was);
        let (client, runtime) = {
            let state = self.state.read(cx);
            (state.client.clone(), state.runtime.clone())
        };
        let asked = runtime.spawn({
            let which = which.clone();
            async move {
                match which {
                    Elsewhere::All => client.show_elsewhere(!was).await,
                    Elsewhere::Seen => client.let_fleet_see_elsewhere(!was).await,
                    Elsewhere::Of(id) => {
                        let agent = client.show_elsewhere_of(&id, !was).await;
                        agent.map(|agent| agent.enabled)
                    }
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let saved = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.saving.retain(|other| *other != which);
                this.elsewhere_errors.retain(|other| *other != which);
                if let Ok(Ok(on)) = saved {
                    this.set_elsewhere(&which, on);
                    this.knows_elsewhere |= which == Elsewhere::All;
                    this.read_under(cx);
                } else {
                    this.set_elsewhere(&which, was);
                    this.elsewhere_errors.push(which);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Scrolls to the switch for the modes that never ask, if the user is to be
    /// shown it, and lights it up for a while.
    fn point(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const STILL: u8 = 6;
        const LONGEST: Duration = Duration::from_millis(1500);
        const LIT: Duration = Duration::from_secs(3);
        if self.settings.is_none() {
            return;
        }
        if self.state.read(cx).points_at_bypass {
            // Not in a render: it tells the others.
            let state = self.state.clone();
            window.defer(cx, move |_, cx| {
                state.update(cx, |state, _| state.points_at_bypass = false);
            });
            self.pointing.get_or_insert(Pointing {
                since: Instant::now(),
                top: px(-1.0),
                still: 0,
            });
        }
        let Some(pointing) = &mut self.pointing else {
            return;
        };
        let at = self.bypass_at.get();
        pointing.still = if at.top() == pointing.top {
            pointing.still + 1
        } else {
            0
        };
        pointing.top = at.top();
        window.request_animation_frame();
        if pointing.still < STILL && pointing.since.elapsed() < LONGEST {
            return;
        }
        self.pointing = None;
        self.scroll.centre(at);
        self.is_lit = true;
        self.unlit = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LIT).await;
            let _ = this.update(cx, |this, cx| {
                this.is_lit = false;
                cx.notify();
            });
        });
    }

    /// The row of one of the file's switches.
    fn switch_row(
        &self,
        of: Switch,
        name: &'static str,
        about: &'static str,
        is_enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let on = self.is_on(of);
        let turn = cx.listener(move |this, _: &(), _, cx| {
            let on = !this.is_on(of);
            this.change(Change::Switch(of, on), cx);
        });
        row(name)
            .about(about)
            .error(self.errors.get(&Some(of)).cloned())
            .disabled(!is_enabled)
            .turned_by(switch(
                name,
                on,
                is_enabled,
                window,
                cx,
                move |window, cx| {
                    turn(&(), window, cx);
                },
            ))
    }

    fn startup(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let folder = self
            .settings
            .as_ref()
            .and_then(|settings| settings.folder.clone());
        card(palette)
            .child(self.switch_row(
                Switch::LaunchOnStartup,
                "Launch on system startup",
                "Open Fleetify when you sign in.",
                true,
                window,
                cx,
            ))
            .child(self.switch_row(
                Switch::RestoreLastSession,
                "Restore last session",
                "Reopen the agent and workspace you were on.",
                true,
                window,
                cx,
            ))
            .child(
                row("Default workspace folder")
                    .about("New agents start here unless overridden.")
                    .error(self.errors.get(&None).cloned())
                    .last()
                    .control(folder_field(folder, palette, window, cx)),
            )
    }

    fn elsewhere(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shows = self.shows_elsewhere;
        let row_of = |which: Elsewhere,
                      name: SharedString,
                      about: SharedString,
                      is_enabled: bool,
                      window: &mut Window,
                      cx: &mut Context<Self>| {
            let on = self.is_elsewhere(&which).unwrap_or(true);
            let failed = self.elsewhere_errors.contains(&which);
            let turn = cx.listener(move |this, _: &(), _, cx| {
                this.turn_elsewhere(which.clone(), cx);
            });
            row(name.clone())
                .about(about)
                .error(failed.then(|| NOT_SAVED.into()))
                .disabled(!is_enabled)
                .turned_by(switch(
                    name,
                    on,
                    is_enabled,
                    window,
                    cx,
                    move |window, cx| {
                        turn(&(), window, cx);
                    },
                ))
        };
        let all = row_of(
            Elsewhere::All,
            "Show sessions from other apps".into(),
            "Agent sessions you start in other apps, such as a terminal, appear in Fleet and \
             stay in sync."
                .into(),
            true,
            window,
            cx,
        );
        let agents = match &self.under {
            Under::Read { agents, .. } => &agents[..],
            _ => &[],
        };
        let agents = agents.iter().map(|agent| {
            row_of(
                Elsewhere::Of(agent.id.clone()),
                agent.label.clone().into(),
                format!("{} sessions open outside Fleetify.", agent.label).into(),
                shows,
                window,
                cx,
            )
        });
        let agents: Vec<_> = agents.collect();
        let is_read = matches!(self.under, Under::Read { .. });
        let seen = row_of(
            Elsewhere::Seen,
            "Fleet can see them (read-only)".into(),
            "Fleet knows which of them are open and what they are doing. It never sends them work \
             or writes to them."
                .into(),
            shows && is_read,
            window,
            cx,
        );
        let failed = shows && matches!(self.under, Under::Failed);
        card(palette)
            .child(all)
            .children(failed.then(|| {
                let error = hsla(palette.theme.color.error.text);
                let again = button("Retry", Tones::outline(palette), 8.0, true, window, cx);
                let again = medium(again).text_size(px(12.0)).child(label("Retry"));
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(13.0))
                    .px(px(14.0))
                    .border_b_1()
                    .border_color(line(palette))
                    .child(
                        small_text("Couldn't load the rest of these settings.", error)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(again.on_click(cx.listener(|this, _, _, cx| this.read_under(cx))))
            }))
            .children(agents)
            .child(seen.last())
    }

    /// Where closing the window can keep Fleetify running, and whether it can now.
    fn can_keep_running(&self, cx: &App) -> Option<bool> {
        self.state.read(cx).launch.read(cx).can_keep_running()
    }

    fn window(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let about = if self.can_keep_running(cx) == Some(true) {
            "Fleetify stays in the notification area, and your agents keep working. To quit, \
             right-click the Fleetify icon at the right end of the taskbar (it may be under the \
             ^ arrow) and choose Quit Fleetify."
        } else {
            "Fleetify couldn't add its notification-area icon this time, so closing the window \
             quits it."
        };
        let keeps = self.switch_row(
            Switch::KeepRunning,
            "Keep Fleetify running when you close the window",
            about,
            true,
            window,
            cx,
        );
        card(palette).child(keeps.last())
    }

    fn notifications(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let notifies = self.is_on(Switch::Notifications) && !self.is_on(Switch::DoNotDisturb);
        let desktop = self.switch_row(
            Switch::Notifications,
            "Desktop notifications",
            "Show OS notifications for agent events.",
            true,
            window,
            cx,
        );
        const SOUND: &str = "Completion sound";
        let remembered = self.state.read(cx).remembered.clone();
        let dings = remembered.get().completion_sound;
        let this = cx.entity_id();
        let sound = switch(SOUND, dings, true, window, cx, move |_, cx| {
            remembered.update(|state| state.completion_sound = !dings);
            cx.notify(this);
        });
        let test = button("Test sound", Tones::still(palette), 6.0, true, window, cx)
            .size(px(26.0))
            .child(icon(Icon::Volume2, 12.0))
            .on_click(|_, _, _| sound::ding());
        let errors = self.switch_row(
            Switch::NotifyOnErrors,
            "Notify on errors",
            "Alert when an agent crashes or hits a fatal error.",
            notifies,
            window,
            cx,
        );
        let budget = self.switch_row(
            Switch::NotifyOnBudget,
            "Notify on budget warnings",
            "Alert when an agent approaches its budget cap.",
            notifies,
            window,
            cx,
        );
        let quiet = self.switch_row(
            Switch::DoNotDisturb,
            "Do Not Disturb",
            "Mute all notifications until you toggle off.",
            true,
            window,
            cx,
        );
        card(palette)
            .child(desktop)
            .child(
                row(SOUND)
                    .about("Play a short ding when an agent finishes a task.")
                    .control(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(titled(test, "Test sound"))
                            .child(sound),
                    ),
            )
            .child(errors)
            .child(budget)
            .child(quiet.last())
    }

    fn updates(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let automatic = self.switch_row(
            Switch::AutomaticUpdates,
            "Automatic updates",
            "Check for updates when Fleetify starts and every six hours, and download them in the \
             background.",
            true,
            window,
            cx,
        );
        let launch = self.state.read(cx).launch.clone();
        let (standing, updates) = {
            let launch = launch.read(cx);
            (launch.updates.clone(), launch.updater())
        };
        let mut act = |name: &'static str, tones, is_enabled| {
            medium(button(name, tones, 7.0, is_enabled, window, cx))
                .px(px(14.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label(name))
        };
        let is_ready = standing.ready().is_some();
        let restart = is_ready.then(|| {
            let updates = updates.clone();
            act(RESTART, Tones::primary(palette), true).on_click(move |_, _, _| updates.restart())
        });
        let tones = if is_ready {
            Tones::steady(Tone {
                text: palette.high(),
                fill: gpui::transparent_black(),
                edge: line(palette),
            })
        } else {
            Tones::primary(palette)
        };
        let check = act(CHECK, tones, standing.can_check()).map(|check| {
            if standing.can_check() {
                check.on_click(move |_, _, _| updates.check())
            } else {
                check.opacity(0.55)
            }
        });
        let error = standing.error.clone().filter(|_| is_ready);
        card(palette).child(automatic).child(
            row("Check for updates")
                .about(standing.line())
                .error(error.map(Into::into))
                .last()
                .control(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .children(restart)
                        .child(check),
                ),
        )
    }

    fn permissions(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const NAME: &str = "Allow Bypass permissions mode";
        const OUTLINE: f32 = 1.5;
        const OFFSET: f32 = 3.0;
        let on = self.is_on(Switch::BypassPermissions);
        let turn = cx.listener(|this, _: &(), window, cx| this.turn_bypass(window, cx));
        let card = card(palette).mb_0().child(
            row(NAME)
                .about(
                    "Lets you pick Bypass permissions (and each agent's mode that never asks) in \
                     the mode menu. In that mode the agent runs commands and edits files without \
                     asking you first.",
                )
                .error(self.errors.get(&Some(Switch::BypassPermissions)).cloned())
                .last()
                .turned_by(switch(NAME, on, true, window, cx, move |window, cx| {
                    turn(&(), window, cx);
                })),
        );
        let light = gpui::white().opacity(if self.is_lit { 0.85 } else { 0.0 });
        let light = faded("lit", light, Duration::from_millis(400), window, cx);
        let at = self.bypass_at.clone();
        div()
            .relative()
            .mb(px(22.0))
            .child(card)
            .child(
                canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
                    .absolute()
                    .inset_0(),
            )
            .child(
                div()
                    .absolute()
                    .inset(px(-OFFSET - OUTLINE))
                    .rounded(px(10.0 + OFFSET + OUTLINE))
                    .border(px(OUTLINE))
                    .border_color(light),
            )
            .into_any_element()
    }

    fn privacy(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut row_of = |what: Sending, name: &'static str, about: &'static str| {
            let turn = cx.listener(move |this, _: &(), _, cx| this.turn_sending(what, cx));
            row(name)
                .about(about)
                .error(self.send_errors.get(&what).cloned())
                .turned_by(switch(
                    name,
                    self.sends[&what],
                    true,
                    window,
                    cx,
                    move |window, cx| turn(&(), window, cx),
                ))
        };
        let dashboard = row_of(
            Sending::Dashboard,
            "Dashboard sync",
            "Shows your sessions on your fleetify.dev dashboard. Sends session titles (the folder \
             name, or a name you typed), project folder names, which agent and model each session \
             uses, the kind of each agent action, token usage and cost, and a heartbeat every \
             minute while Fleetify is open, linked to your account. Never your code, file \
             contents, commands or API keys. On by default.",
        );
        let analytics = row_of(
            Sending::Analytics,
            "Product analytics",
            "Usage data that helps us see which features matter (for example, whether onboarding \
             is too long), linked to your account after you sign in. Never message content, API \
             keys or file paths. Off by default.",
        );
        card(palette).child(dashboard).child(analytics.last())
    }
}

/// The folder new agents start in, and what forgets it while the pointer is on
/// it.
fn folder_field(
    folder: Option<SharedString>,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<General>,
) -> impl IntoElement {
    let hover = Hover::of("folder", window, cx);
    let forgets = folder.is_some() && hover.is_on(cx);
    let shown = folder.unwrap_or_else(|| "Choose folder…".into());
    let choose = pressable("choose-folder", shown.clone());
    let choose = ringed(choose, "choose-folder", 6.0, window, cx)
        .flex_1()
        .min_w_0()
        .gap(px(6.0))
        .py(px(6.0))
        .px(px(10.0))
        .text_size(px(12.0))
        .text_color(palette.high())
        .child(icon(Icon::Folder, 11.0))
        .child(div().flex().min_w_0().child(label(shown).cut()))
        .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx)));
    const FORGET: &str = "Clear default folder";
    let forget = forgets.then(|| {
        let forget = pressable("forget-folder", FORGET);
        titled(ringed(forget, FORGET, 0.0, window, cx), FORGET)
            .flex_none()
            .justify_center()
            .px(px(7.0))
            .border_l_1()
            .border_color(line(palette))
            .text_color(palette.dim())
            .hover(|style| style.text_color(palette.high()))
            .child(icon(Icon::X, 10.0))
            .on_click(cx.listener(|this, _, _, cx| this.change(Change::Folder(None), cx)))
    });
    div()
        .id("folder")
        .flex()
        .items_stretch()
        .max_w(px(260.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
        .overflow_hidden()
        .on_hover(hover.listen())
        .child(choose)
        .children(forget)
}

impl Render for General {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        self.point(window, cx);
        type Part = fn(&General, Palette, &mut Window, &mut Context<General>) -> Div;
        let is_read = self.settings.is_some();
        let read = |part: Part, window: &mut Window, cx: &mut Context<Self>| {
            if is_read {
                part(self, palette, window, cx)
            } else {
                loading(palette)
            }
        };
        let startup = read(Self::startup, window, cx);
        let has_window = self.can_keep_running(cx).is_some();
        let keeps_running = has_window.then(|| read(Self::window, window, cx));
        let notifications = read(Self::notifications, window, cx);
        let updates = read(Self::updates, window, cx);
        let attribution = read(
            |this, palette, window, cx| {
                let credit = this.switch_row(
                    Switch::Attribution,
                    "Credit Fleetify in commits and pull requests",
                    "Adds a \"Co-Authored-By: Fleetify\" line to commits Fleetify makes and a \
                     short footer to pull requests it opens.",
                    true,
                    window,
                    cx,
                );
                card(palette).child(credit.last())
            },
            window,
            cx,
        );
        let permissions = if is_read {
            self.permissions(palette, window, cx)
        } else {
            loading(palette).into_any_element()
        };
        div()
            .child(heading("Startup", palette))
            .child(startup)
            .child(heading("Sessions in other apps", palette))
            .child(self.elsewhere(palette, window, cx))
            .children(keeps_running.map(|card| div().child(heading("Window", palette)).child(card)))
            .child(heading("Notifications", palette))
            .child(notifications)
            .child(heading("Updates", palette))
            .child(updates)
            .child(heading("Permissions", palette))
            .child(permissions)
            .child(heading("Privacy", palette))
            .child(self.privacy(palette, window, cx))
            .child(heading("Attribution", palette))
            .child(attribution)
    }
}
