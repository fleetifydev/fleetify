//! What a window holds: the screens before the app over their light, or the app.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    deferred, div, prelude::*, Animation, AnimationExt as _, AnyElement, Context, Entity,
    StyleRefinement, Task, Window,
};

use super::backdrop::Backdrop;
use super::setup::SetUp;
use super::way_in::{WayIn, CENTRES};
use super::welcome::Welcome;
use super::{Launch, Screen, LEAVES};
use crate::overlays::{use_in_window, Overlays};
use crate::shell::{edges, Shell};
use crate::state::AppState;
use crate::theme::{curve, hsla, palette, Palette};
use crate::ui::glow::Glow;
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
    setup: Option<Entity<SetUp>>,
    shell: Option<Entity<Shell>>,
    /// From the set-up, until the app is there.
    way_in: Option<WayIn>,
    glow: Glow,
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
            setup: None,
            shell: None,
            way_in: None,
            glow: Glow::default(),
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
                self.setup = None;
                if self.welcome.is_none() {
                    let launch = self.launch.clone();
                    self.welcome = Some(cx.new(|cx| Welcome::new(launch, is_launch, window, cx)));
                }
            }
            Screen::SetUp => {
                if !self.launch.read(cx).is_leaving {
                    self.welcome = None;
                }
                if self.setup.is_none() {
                    let launch = self.launch.clone();
                    let core = launch.read(cx).ready.clone();
                    self.setup =
                        core.map(|core| cx.new(|cx| SetUp::new(launch, &core, window, cx)));
                }
            }
            Screen::Main => {
                let (core, is_on_way_in) = self.launch.update(cx, |launch, _| {
                    let is_on_way_in = std::mem::take(&mut launch.is_on_way_in);
                    (launch.ready.take(), is_on_way_in)
                });
                if let Some(core) = core {
                    let launch = self.launch.clone();
                    let overlays = cx.new(|_| Overlays::default());
                    use_in_window(&overlays, window, cx);
                    self.way_in = is_on_way_in.then(WayIn::new);
                    let way_in = self.way_in.clone();
                    let state = cx.new(|cx| {
                        let mut state = AppState::new(core, launch, overlays, cx);
                        state.way_in = way_in;
                        state
                    });
                    self.shell = Some(cx.new(|cx| Shell::new(state, window, cx)));
                    self.welcome = None;
                    self.setup = None;
                    self.clear(cx);
                }
            }
        }
        cx.notify();
    }

    /// How long the light stays at first. The set-up was out of view a while
    /// before the lockup was in the middle.
    fn rests(&self) -> Duration {
        if self.way_in.is_some() {
            RESTS.saturating_sub(CENTRES - LEAVES)
        } else {
            RESTS
        }
    }

    /// What lies over the app on the way in, and the lockup over all.
    fn way_in(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Option<AnyElement>; 2] {
        let Some(way) = self.way_in.clone() else {
            return [None, None];
        };
        // Also at its end: a window that was out of view draws nothing between
        // the landing and that.
        way.step(window, cx);
        if way.is_over() {
            self.way_in = None;
            return [None, None];
        }
        window.request_animation_frame();
        let covers = way.covers();
        let veil = (covers > 0.0).then(|| {
            let light = palette.dark.then(|| {
                let size = window.viewport_size();
                self.glow.layer(size, window.scale_factor(), palette)
            });
            let veil = div().absolute().inset_0().opacity(covers);
            veil.bg(hsla(palette.theme.color.surface.page))
                .children(light)
                .into_any_element()
        });
        let lockup = way.lockup(palette, window).map(|lockup| {
            let over = lettered(div(), palette).absolute().inset_0().child(lockup);
            deferred(over).with_priority(ON_TOP + 1).into_any_element()
        });
        [veil, lockup]
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            self.backdrop = None;
            return;
        }
        let takes = self.rests() + FADES;
        self.clearing = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(takes).await;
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
            let update = super::update(&self.launch, true, palette, window, cx);
            return lettered(all, palette)
                .overflow_hidden()
                .bg(ground)
                .children(self.backdrop.clone())
                .children(self.setup.clone())
                .children(self.welcome.clone().map(|welcome| welcome.cached(whole())))
                .children(update)
                .children(edges(window));
        };
        let rests = self.rests();
        let [veil, lockup] = self.way_in(palette, window, cx);
        let Some(backdrop) = self.backdrop.clone() else {
            if veil.is_none() && lockup.is_none() {
                return all.child(shell);
            }
            return all
                .child(shell.cached(whole()))
                .children(veil)
                .children(lockup);
        };
        let light = div()
            .absolute()
            .inset_0()
            .bg(ground)
            .child(backdrop)
            .with_animation(
                "clears",
                Animation::new(rests + FADES),
                move |light, time| {
                    let time = (rests + FADES).as_secs_f32() * time - rests.as_secs_f32();
                    let gone =
                        curve(easing::STANDARD)((time / FADES.as_secs_f32()).clamp(0.0, 1.0));
                    light.opacity(1.0 - gone)
                },
            );
        // The app isn't drawn anew for each frame of the light.
        all.child(shell.cached(whole()))
            .children(veil)
            .children(lockup)
            .child(deferred(div().absolute().inset_0().child(light)).with_priority(ON_TOP))
    }
}
