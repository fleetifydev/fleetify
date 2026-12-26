//! The command palette (`command-palette.tsx`): goes to a session or a page, and
//! gives an agent a task from anywhere.

use std::future::poll_fn;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Poll;

use fleetify_host::ui_state::{FleetView, ThemeMode, UiStateStore};
use fleetify_viewmodel::chat::{ChatsVm, Outgoing};
use fleetify_viewmodel::fleet::on_map;
use fleetify_viewmodel::fleet::turn::FleetMode;
use fleetify_viewmodel::palette::{commands, matching, Command, Does, Picked, Standing};
use fleetify_viewmodel::sessions::{SessionList, SessionListVm, Sessions};

use crate::navigation::Page;
use crate::updates::Updates;
use crate::Core;

/// What a row does.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PaletteDoes {
    /// Opens the session with this ID.
    Open {
        id: String,
    },
    /// Asks for a task for it.
    Task {
        id: String,
    },
    /// Stops these sessions.
    Stop {
        ids: Vec<String>,
    },
    Go {
        page: Page,
    },
    Library,
    Settings,
    New,
    /// Shows Fleet as its map, or else as its chat.
    Fleet {
        as_map: bool,
    },
    Sidebar,
    Theme,
    /// Has Fleet go on without asking, or no longer.
    Auto {
        is_on: bool,
    },
}

impl From<Does> for PaletteDoes {
    fn from(does: Does) -> Self {
        match does {
            Does::Open(id) => Self::Open { id },
            Does::Task(id) => Self::Task { id },
            Does::Stop(id) => Self::Stop { ids: vec![id] },
            Does::StopAll(ids) => Self::Stop { ids },
            Does::Go(page) => Self::Go { page: page.into() },
            Does::Library => Self::Library,
            Does::Settings => Self::Settings,
            Does::New => Self::New,
            Does::Fleet { as_map } => Self::Fleet { as_map },
            Does::Sidebar => Self::Sidebar,
            Does::Theme => Self::Theme,
            Does::Auto(is_on) => Self::Auto { is_on },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaletteRow {
    /// It stays the same while the list changes.
    pub id: String,
    pub does: PaletteDoes,
    pub title: String,
    pub about: String,
    /// How the session stands that it opens.
    pub status: Option<String>,
    pub is_danger: bool,
}

impl From<Command> for PaletteRow {
    fn from(command: Command) -> Self {
        Self {
            id: command.does.key(),
            does: command.does.into(),
            title: command.title,
            about: command.about,
            status: command.status,
            is_danger: command.is_danger,
        }
    }
}

/// The rows under a heading.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaletteSection {
    pub name: String,
    pub rows: Vec<PaletteRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaletteLook {
    pub sections: Vec<PaletteSection>,
    /// How many rows there are.
    pub count: u32,
    /// The `id` of the one that Return runs. None once it is gone.
    pub lit: Option<String>,
}

/// The palette while it is open. Swift has it [`look`](Palette::look) after each
/// [`next`](Palette::next), and after each thing it does with it.
#[derive(uniffi::Object)]
pub struct Palette {
    vm: SessionListVm,
    chats: ChatsVm,
    remembered: UiStateStore,
    typed: Mutex<Typed>,
    list: Updates<SessionList>,
    sessions: Updates<Sessions>,
}

#[derive(Default)]
struct Typed {
    query: String,
    picked: Picked,
}

#[uniffi::export]
impl Core {
    pub fn palette(&self) -> Palette {
        let vm = self.view_models.sessions.clone();
        Palette {
            list: Updates::of(vm.list()),
            sessions: Updates::of(vm.sessions()),
            chats: self.view_models.chats.clone(),
            remembered: self.remembered.clone(),
            typed: Mutex::default(),
            vm,
        }
    }
}

#[uniffi::export]
impl Palette {
    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        poll_fn(|cx| {
            let polled = [self.list.drain(cx), self.sessions.drain(cx)];
            if polled.contains(&None) {
                Poll::Ready(false)
            } else if polled.contains(&Some(true)) {
                Poll::Ready(true)
            } else {
                Poll::Pending
            }
        })
        .await
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.list.close();
        self.sessions.close();
    }

    pub fn look(&self) -> PaletteLook {
        let mut typed = self.typed();
        let rows = self.rows(&typed.query);
        let lit = typed.picked.settle(&rows).map(|at| rows[at].does.key());
        let count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        let mut sections: Vec<PaletteSection> = Vec::new();
        for row in rows {
            let name = row.section;
            match sections.last_mut().filter(|section| section.name == name) {
                Some(section) => section.rows.push(row.into()),
                None => sections.push(PaletteSection {
                    name: name.to_owned(),
                    rows: vec![row.into()],
                }),
            }
        }
        PaletteLook {
            sections,
            count,
            lit,
        }
    }

    /// Looks for something else. The first row is the one for Return then.
    pub fn find(&self, query: String) {
        *self.typed() = Typed {
            query,
            picked: Picked::default(),
        };
    }

    /// Goes to the next row, or to the one before.
    pub fn step(&self, down: bool) {
        let mut typed = self.typed();
        let rows = self.rows(&typed.query);
        typed.picked.step(down, &rows);
    }

    /// The pointer is on the row `id`.
    pub fn point_at(&self, id: &str) {
        let mut typed = self.typed();
        let rows = self.rows(&typed.query);
        if let Some(at) = rows.iter().position(|row| row.does.key() == id) {
            typed.picked.pick(at, &rows);
        }
    }

    /// What a session is called, while it is there.
    pub fn name(&self, session: &str) -> Option<String> {
        let all = self.vm.sessions().snapshot();
        let session = all.0.iter().find(|one| one.id == session)?;
        Some(match &*session.title {
            "" => "Session".to_owned(),
            title => title.to_owned(),
        })
    }

    /// Gives a session a task.
    pub fn send(&self, session: &str, text: String) {
        self.chats.open(session).send(Outgoing {
            text,
            ..Outgoing::default()
        });
    }

    /// Has Fleet go on without asking, or ask again.
    pub fn set_auto(&self, is_on: bool) {
        let mode = if is_on {
            FleetMode::Auto
        } else {
            FleetMode::Manual
        };
        self.remembered.update(|kept| kept.fleet_mode = mode);
    }
}

impl Palette {
    fn typed(&self) -> MutexGuard<'_, Typed> {
        self.typed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn rows(&self, query: &str) -> Vec<Command> {
        let kept = self.remembered.get();
        let (list, all) = (self.vm.list().snapshot(), self.vm.sessions().snapshot());
        let standing = Standing {
            agents: on_map(&all.0, &list).collect(),
            is_map: kept.fleet_view == FleetView::Map,
            is_auto: kept.fleet_mode == FleetMode::Auto,
            theme: match kept.theme {
                ThemeMode::System => "System",
                ThemeMode::Light => "Light",
                ThemeMode::Dark => "Dark",
            },
        };
        matching(query, commands(&standing))
    }
}
