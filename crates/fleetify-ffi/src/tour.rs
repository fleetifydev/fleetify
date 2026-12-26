//! The tour of the first launch (`onboarding/first-launch-tour.tsx`).

use fleetify_desktop::config;
use fleetify_viewmodel::tour::{steps, Spot};

use crate::Core;

/// A part of the window that the tour shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum TourSpot {
    Sidebar,
    NewSession,
    Composer,
    /// Where the settings open from.
    Settings,
}

impl From<Spot> for TourSpot {
    fn from(spot: Spot) -> Self {
        match spot {
            Spot::Sidebar => Self::Sidebar,
            Spot::NewSession => Self::NewSession,
            Spot::Composer => Self::Composer,
            Spot::Settings => Self::Settings,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TourStep {
    pub spot: TourSpot,
    pub title: String,
    pub body: String,
}

/// The steps, in their order. `new_session` and `enhance` are the shortcuts that
/// open a session and improve what is written.
#[uniffi::export]
pub fn tour_steps(new_session: &str, enhance: &str) -> Vec<TourStep> {
    let all = steps(new_session, enhance).into_iter();
    let all = all.map(|step| TourStep {
        spot: step.spot.into(),
        title: step.title.to_owned(),
        body: step.body,
    });
    all.collect()
}

#[uniffi::export]
impl Core {
    /// Nobody saw the tour on this computer.
    pub fn is_tour_due(&self) -> bool {
        !config::is_tour_seen(&config::load_config_from(&self.data_dir))
    }

    /// Keeps it from coming again.
    pub fn save_tour_seen(&self) {
        let dir = self.data_dir.clone();
        self.link.handle().spawn_blocking(move || {
            // What went wrong is in the log. The tour comes once more then.
            let _ = config::save_tour_seen(&dir);
        });
    }
}
