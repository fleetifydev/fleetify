//! When the map's camera moves on its own, and where to: a pure function of
//! what happened and what the user is doing.
//!
//! - The moment the user steers, the camera is theirs, until they hand it back
//!   or leave it alone for a while.
//! - Only a question or a permission request that arrives while the user is
//!   here moves it. One that was open already never does, and a failure, a new
//!   agent or a finished one is shown in place.
//! - It never moves while the user is reading.
//! - Right after the user answers is the moment to show the next question.
//! - It doesn't move to what is in view, nor twice in quick succession, nor to
//!   the same card again within a cooldown. A move put off is decided afresh
//!   when its moment comes.

use std::collections::{HashMap, HashSet};

/// The waits the rules go by, ms.
pub mod wait {
    /// No automatic move this soon after the user steered.
    pub const STEER_QUIET: f64 = 1500.0;
    /// A pointer moving over the canvas puts moves off this long.
    pub const POINTER_QUIET: f64 = 1500.0;
    /// Resting on a card this long counts as reading.
    pub const HOVER_READ: f64 = 400.0;
    /// Reading lasts this long after its last sign.
    pub const READ_GRACE: f64 = 1500.0;
    /// Idle time after which a camera the user took is handed back.
    pub const RESUME_IDLE: f64 = 30_000.0;
    pub const RESUME_MAX: f64 = 120_000.0;
    /// An automatic move the user undoes this soon counts as rejected.
    pub const REJECT_WINDOW: f64 = 3000.0;
    /// A focused but idle window behaves like a wall display after this long.
    pub const AMBIENT_IDLE: f64 = 20_000.0;
    /// The pause after an answer, so the user sees the result.
    pub const AFTER_ANSWER: f64 = 1200.0;
    /// Changes in the fleet are gathered this long into one decision.
    pub const EVENT_BATCH: f64 = 400.0;
    /// The layout must be still this long before the overview is framed again.
    pub const LAYOUT_SETTLE: f64 = 600.0;
    /// At least this long between two automatic moves.
    pub const MIN_GAP: f64 = 2500.0;
    /// No automatic return to the same card within this.
    pub const SAME_TARGET_COOLDOWN: f64 = 30_000.0;
}

/// Who has the camera, and what for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Base {
    /// It frames every agent still at work.
    #[default]
    Overview,
    /// It holds a question in view.
    Attend,
    /// The user has it: it never moves on its own.
    User,
}

/// What the rules remember between two decisions.
#[derive(Debug, Clone, PartialEq)]
pub struct Policy {
    pub base: Base,
    /// The question held in view.
    pub attending: Option<String>,
    pub last_auto_at: f64,
    pub last_target_at: HashMap<String, f64>,
    /// How long the user must be idle before a camera they took is handed
    /// back. It grows when they undo automatic moves.
    pub resume_idle: f64,
    /// When the question in view was answered.
    pub answered_at: Option<f64>,
    /// Questions that arrived while the user was busy.
    pub deferred: Vec<String>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            base: Base::Overview,
            attending: None,
            last_auto_at: f64::NEG_INFINITY,
            last_target_at: HashMap::new(),
            resume_idle: wait::RESUME_IDLE,
            answered_at: None,
            deferred: Vec::new(),
        }
    }
}

/// Where the camera should fly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// Every agent at work.
    Live,
    /// The card of this session.
    Card(String),
}

/// The moment a decision is made in.
#[derive(Debug, Clone, Default)]
pub struct Moment {
    pub now: f64,
    /// The one gate: not steering, not reading, the pointer at rest.
    pub may_move: bool,
    /// Resting on a card, scrolling or typing in one, selecting, or having
    /// opened one.
    pub reading: bool,
    /// How long since the user's last input of any kind.
    pub idle_for: f64,
    /// The questions and permission requests still open, oldest first.
    pub waiting: Vec<String>,
    /// The cards fully in view at a readable zoom.
    pub in_view: HashSet<String>,
    /// No agent at work is in view at all.
    pub live_out_of_view: bool,
    /// The overview no longer fits the agents at work.
    pub overview_stale: bool,
    /// How long the layout has been still.
    pub layout_still: f64,
}

impl Moment {
    /// `now`, with nothing else known of it: enough for what the user does
    /// themself.
    pub fn at(now: f64) -> Self {
        Self {
            now,
            ..Self::default()
        }
    }
}

/// What a decision is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraEvent {
    /// What changed in the fleet, by session, over [`wait::EVENT_BATCH`].
    Changes {
        needs: Vec<String>,
        failed: Vec<String>,
        fresh: Vec<String>,
        resolved: Vec<String>,
    },
    /// The user moved the camera.
    Steer,
    /// The user asked the camera to take over again.
    Recenter,
    /// The window shows again.
    Return,
    /// The map opened.
    Enter,
    /// A periodic look at what was put off.
    Tick,
}

/// A camera's place: its offset and its scale.
pub type Place = (f64, f64, f64);

/// Whether the camera, at `now`, has drifted from where the overview `wants`
/// it, in a view `w` wide with `h` of room. A small difference isn't worth a
/// move.
pub fn drifted(now: Place, wants: Place, w: f64, h: f64) -> bool {
    let ((x, y, s), (tx, ty, ts)) = (now, wants);
    (ts - s).abs() / ts > 0.12 || (tx - x).abs() > w * 0.08 || (ty - y).abs() > h * 0.1
}

impl Policy {
    /// Takes in `event`, and says where to fly, if anywhere.
    pub fn decide(&mut self, event: &CameraEvent, moment: &Moment) -> Option<Frame> {
        let now = moment.now;
        match event {
            CameraEvent::Steer => {
                // Undoing an automatic move teaches the camera to wait longer.
                if self.base != Base::User && now - self.last_auto_at < wait::REJECT_WINDOW {
                    self.resume_idle = (self.resume_idle * 2.0).min(wait::RESUME_MAX);
                }
                self.base = Base::User;
                self.answered_at = None;
                None
            }
            CameraEvent::Recenter => {
                self.base = Base::Overview;
                self.last_auto_at = f64::NEG_INFINITY;
                Some(match moment.waiting.first() {
                    Some(first) => self.fly_to(first, now),
                    None => self.fly_live(now),
                })
            }
            CameraEvent::Return => None,
            CameraEvent::Enter => {
                *self = Self::default();
                Some(self.fly_live(now))
            }
            CameraEvent::Changes {
                needs,
                failed,
                fresh,
                resolved,
            } => {
                // The question in view was answered, or went away.
                if self.base == Base::Attend
                    && self
                        .attending
                        .as_ref()
                        .is_some_and(|id| resolved.contains(id))
                {
                    self.answered_at = Some(now);
                }
                let asked = moment.waiting.iter().find(|id| needs.contains(id));
                if let Some(id) = asked {
                    if self.base == Base::Overview && moment.may_move && self.can_fly_to(id, moment)
                    {
                        return Some(self.fly_to(id, now));
                    }
                }
                for id in needs {
                    if !self.deferred.contains(id) {
                        self.deferred.push(id.clone());
                    }
                }
                if self.base != Base::Overview || !needs.is_empty() {
                    return None;
                }
                // A failure or a new agent off screen widens the overview.
                let outside = failed
                    .iter()
                    .chain(fresh)
                    .any(|id| !moment.in_view.contains(id));
                (outside && moment.may_move && now - self.last_auto_at >= wait::MIN_GAP)
                    .then(|| self.fly_live(now))
            }
            CameraEvent::Tick => self.tick(moment),
        }
    }

    fn tick(&mut self, moment: &Moment) -> Option<Frame> {
        let now = moment.now;
        let waits = |id: &String| moment.waiting.contains(id);
        self.deferred.retain(waits);
        let deferred = moment
            .waiting
            .iter()
            .find(|id| self.deferred.contains(id))
            .cloned();
        // The question in view went away without an answer here: the same.
        if self.base == Base::Attend
            && self.answered_at.is_none()
            && self.attending.as_ref().is_some_and(|id| !waits(id))
        {
            self.answered_at = Some(now);
        }
        // After an answer: the next question, or back to the work.
        if self
            .answered_at
            .is_some_and(|at| now - at >= wait::AFTER_ANSWER)
        {
            if !moment.may_move {
                return None;
            }
            let next = moment
                .waiting
                .iter()
                .find(|id| Some(*id) != self.attending.as_ref());
            self.last_auto_at = f64::NEG_INFINITY;
            return Some(match next {
                Some(next) if !moment.in_view.contains(next) => self.fly_to(next, now),
                _ => self.fly_live(now),
            });
        }
        match self.base {
            Base::User => {
                // Left alone long enough: the camera is its own again, and
                // moves only for a question that came in meanwhile.
                if moment.idle_for < self.resume_idle || moment.reading {
                    return None;
                }
                self.base = Base::Overview;
                match deferred {
                    Some(id) if !moment.in_view.contains(&id) => Some(self.fly_to(&id, now)),
                    _ => moment.live_out_of_view.then(|| self.fly_live(now)),
                }
            }
            Base::Overview if moment.may_move => {
                if let Some(id) = deferred.filter(|id| self.can_fly_to(id, moment)) {
                    return Some(self.fly_to(&id, now));
                }
                (moment.overview_stale
                    && moment.layout_still >= wait::LAYOUT_SETTLE
                    && now - self.last_auto_at >= wait::MIN_GAP)
                    .then(|| self.fly_live(now))
            }
            _ => None,
        }
    }

    /// Not in view already, not too soon, and not again so soon.
    fn can_fly_to(&self, id: &str, moment: &Moment) -> bool {
        !moment.in_view.contains(id)
            && moment.now - self.last_auto_at >= wait::MIN_GAP
            && self
                .last_target_at
                .get(id)
                .is_none_or(|at| moment.now - at >= wait::SAME_TARGET_COOLDOWN)
    }

    fn fly_to(&mut self, id: &str, now: f64) -> Frame {
        self.base = Base::Attend;
        self.attending = Some(id.to_owned());
        self.last_auto_at = now;
        self.last_target_at.insert(id.to_owned(), now);
        self.answered_at = None;
        self.deferred.retain(|other| other != id);
        Frame::Card(id.to_owned())
    }

    fn fly_live(&mut self, now: f64) -> Frame {
        self.base = Base::Overview;
        self.attending = None;
        self.last_auto_at = now;
        self.answered_at = None;
        Frame::Live
    }
}
