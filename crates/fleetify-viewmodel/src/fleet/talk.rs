//! Who the composer under Fleet's map writes to, and what the bar on it is
//! about. Both follow what is selected and picked on the map.

use std::time::{Duration, Instant};

use super::bar::{Bar, Seen, View};
use super::control::About;
use super::layout::NodeState;
use super::map::Node;
use super::stage::Stage;
use super::turn::Target;

/// How long "Stop all" waits for its second press.
pub const CONFIRMS: Duration = Duration::from_secs(3);

/// What the composer under the map keeps besides what the map does.
#[derive(Debug, Default)]
pub struct Talk {
    /// A message for Fleet goes to every agent that works.
    writes_to_all: bool,
    /// "Stop all" was pressed once, and does it when it is pressed again until
    /// then.
    confirms_until: Option<Instant>,
    /// Something was said in Fleet's own chat.
    pub has_spoken: bool,
}

/// What is known of the selected session.
#[derive(Debug, Clone, Copy)]
pub struct Selected<'a> {
    pub about: &'a About,
    /// The answer picked, not sent yet.
    pub answer: Option<&'a str>,
}

/// The cards picked, in the order of the sessions.
pub fn picks<R: Fn(&str, bool) -> f64>(stage: &Stage<R>) -> Vec<String> {
    let sessions = stage.sessions().iter();
    let picked = sessions.filter(|session| stage.picked.contains(&session.id));
    picked.map(|session| session.id.clone()).collect()
}

/// Lets go of who the bar is about: messages go to Fleet again.
pub fn let_go<R: Fn(&str, bool) -> f64>(stage: &mut Stage<R>) {
    if stage.picked.is_empty() {
        stage.choose(None);
    } else {
        stage.picked.clear();
        stage.redraw();
    }
}

pub fn is_hub_selected<R: Fn(&str, bool) -> f64>(stage: &Stage<R>) -> bool {
    stage.selection.current() == Some(&Node::Hub)
}

fn has_working<R: Fn(&str, bool) -> f64>(stage: &Stage<R>) -> bool {
    stage.all_in(NodeState::Working).next().is_some()
}

impl Talk {
    /// Who a message goes to. `None` when that is Fleet itself.
    pub fn target<R: Fn(&str, bool) -> f64>(&self, stage: &Stage<R>) -> Option<Target> {
        let picks = picks(stage);
        if !picks.is_empty() {
            return Some(Target::picked(picks));
        }
        let selected = stage.selection.session();
        if let Some(session) = selected.and_then(|id| stage.session(id)) {
            return Some(Target::session(session));
        }
        self.is_to_all(stage).then(|| {
            let working = stage.all_in(NodeState::Working);
            Target::working(working.map(|session| session.id.clone()).collect())
        })
    }

    /// Whether a message goes to every agent that works.
    fn is_to_all<R: Fn(&str, bool) -> f64>(&self, stage: &Stage<R>) -> bool {
        self.writes_to_all && is_hub_selected(stage) && has_working(stage)
    }

    /// Selects a session to write to it, and no longer to those picked.
    pub fn reply_to<R: Fn(&str, bool) -> f64>(&self, stage: &mut Stage<R>, id: &str) {
        stage.picked.clear();
        if stage.selection.session() != Some(id) {
            stage.choose(Some(Node::Card(id.to_owned())));
        }
        stage.redraw();
    }

    /// Writes to every agent that works, or to Fleet again.
    pub fn write_to_all<R: Fn(&str, bool) -> f64>(&mut self, stage: &mut Stage<R>) {
        // While cards are picked, it is them that a message goes to.
        let had_picks = !stage.picked.is_empty();
        stage.picked.clear();
        self.writes_to_all = had_picks || !self.is_to_all(stage);
        stage.choose(Some(Node::Hub));
        stage.redraw();
    }

    /// "Stop all" was pressed. True when that is the press that does it.
    pub fn press_stop(&mut self, now: Instant) -> bool {
        let confirms = self.confirms_stop(now);
        self.confirms_until = (!confirms).then(|| now + CONFIRMS);
        confirms
    }

    /// Whether the next press of "Stop all" does it.
    pub fn confirms_stop(&self, now: Instant) -> bool {
        self.confirms_until.is_some_and(|until| now < until)
    }

    /// What the bar on the composer shows. `selected` is what is known of the
    /// selected session, and `is_inside` says that Fleet's own chat is open in
    /// front of the map.
    pub fn bar<R: Fn(&str, bool) -> f64>(
        &self,
        stage: &Stage<R>,
        selected: Option<Selected>,
        is_inside: bool,
        now: Instant,
    ) -> Option<Bar> {
        let session = stage.selection.session().and_then(|id| stage.session(id));
        let project = session.and_then(|session| {
            let mut all = stage.map.sessions().iter();
            all.find(|of| of.id == session.id)
        });
        let session = session.zip(selected).map(|(session, selected)| Seen {
            title: &session.title,
            project: project.map_or("", |of| &of.project),
            state: stage.state_of(&session.id),
            is_open: stage.is_open(&session.id),
            about: selected.about,
            answer: selected.answer,
        });
        let picked = stage.picked.iter();
        Bar::of(&View {
            selected: stage.selection.current(),
            session,
            picked: stage.picked.len(),
            picked_working: picked.filter(|id| stage.works(id)).count(),
            working: stage.all_in(NodeState::Working).count(),
            waiting: stage.map.waiting().count(),
            writes_to_all: self.is_to_all(stage),
            confirms_stop: self.confirms_stop(now),
            has_spoken: self.has_spoken,
            is_inside,
            keyboard: stage.keyboard,
        })
    }
}
