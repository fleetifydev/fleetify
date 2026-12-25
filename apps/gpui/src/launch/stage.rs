//! What a window holds: the screens before the app over their light, or the app.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    deferred, div, prelude::*, Animation, AnimationExt as _, Context, Entity, StyleRefinement,
    Task, Window,
};

use super::backdrop::Backdrop;
use super::welcome::Welcome;
use super::{Launch, Screen};
use crate::overlays::Overlays;
use crate::shell::{edges, Shell};
use crate::state::AppState;
use crate::theme::{curve, hsla, palette};
use crate::ui::text::lettered;

/// On the way into the app, the light rests over it, and then fades out.
const RESTS: Duration = Duration::from_millis(350);
const FADES: Duration = Duration::from_millis(800);
/// Over everything that the app draws over itself.
const ON_TOP: usize = 100;

pub struct Stage {
    launch: Entity<Launch>,
    /// Which of the app's windows it is in.
    nth: usize,
    backdrop: Option<Entity<Backdrop>>,
    welcome: Option<Entity<Welcome>>,
    shell: Option<Entity<Shell>>,
    /// Takes the light away.
    clearing: Task<()>,
}

impl Stage {
    pub fn new(
        launch: Entity<Launch>,
        nth: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&launch, window, |this, _, window, cx| {
            this.follow(window, cx);
        })
        .detach();
        cx.observe_window_appearance(window, |_, window, _| window.refresh())
            .detach();
        let since = launch.read(cx).since;
        let mut stage = Self {
            launch,
            nth,
            backdrop: Some(cx.new(|_| Backdrop::new(since))),
            welcome: None,
            shell: None,
            clearing: Task::ready(()),
        };
        stage.follow(window, cx);
        stage
    }

    /// Shows the screen that the app is at.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (screen, nth) = {
            let launch = self.launch.read(cx);
            (launch.screen, launch.window)
        };
        // A newer window does, and this one is about to close.
        if nth != self.nth {
            return;
        }
        match screen {
            Screen::Splash => {}
            Screen::Welcome { is_launch } => {
                if self.welcome.is_none() {
                    let launch = self.launch.clone();
                    self.welcome = Some(cx.new(|cx| Welcome::new(launch, is_launch, window, cx)));
                }
            }
            Screen::Main => {
                if let Some(core) = self.launch.update(cx, |launch, _| launch.ready.take()) {
                    let launch = self.launch.clone();
                    let overlays = cx.new(|_| Overlays::default());
                    let state = cx.new(|cx| AppState::new(core, launch, overlays, cx));
                    self.shell = Some(cx.new(|cx| Shell::new(state, window, cx)));
                    self.welcome = None;
                    self.clear(cx);
                }
            }
        }
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            self.backdrop = None;
            return;
        }
        self.clearing = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESTS + FADES).await;
            let _ = this.update(cx, |this, cx| {
                this.backdrop = None;
                cx.notify();
            });
        });
    }
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let whole = || StyleRefinement::default().size_full();
        let ground = hsla(palette.theme.color.surface.page);
        let all = div().relative().size_full();
        let Some(shell) = self.shell.clone() else {
            return lettered(all, palette)
                .overflow_hidden()
                .bg(ground)
                .children(self.backdrop.clone())
                .children(self.welcome.clone().map(|welcome| welcome.cached(whole())))
                .children(edges(window));
        };
        let Some(backdrop) = self.backdrop.clone() else {
            return all.child(shell);
        };
        let light = div()
            .absolute()
            .inset_0()
            .bg(ground)
            .child(backdrop)
            .with_animation("clears", Animation::new(RESTS + FADES), |light, time| {
                let time = (RESTS + FADES).as_secs_f32() * time - RESTS.as_secs_f32();
                let gone = curve(easing::STANDARD)((time / FADES.as_secs_f32()).clamp(0.0, 1.0));
                light.opacity(1.0 - gone)
            });
        // The app isn't drawn anew for each frame of the light.
        all.child(shell.cached(whole()))
            .child(deferred(div().absolute().inset_0().child(light)).with_priority(ON_TOP))
    }
}
