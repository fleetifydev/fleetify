//! What is picked from while typing: the slash commands, and the files to
//! mention.

use std::ops::Range;
use std::time::Duration;

use fleetify_client::protocol::FoundFile;
use fleetify_viewmodel::agents::commands::{of_draft, of_session, Command};
use fleetify_viewmodel::chat::composer::{command_at, mention_at, put};
use fleetify_viewmodel::fleet::turn::Mention;
use tokio::time::sleep;

use super::state::{CommandRow, ComposerPicking, FileRow, MentionRow, PickingRows};
use super::{Came, Now};
use crate::running::Running;

/// How long after a letter the files are looked for.
const WAITS: Duration = Duration::from_millis(120);
/// How many are asked for.
const MOST_FOUND: u32 = 50;

/// What the user picks from, and where in the text it goes.
pub(super) struct Picking {
    /// Where the word is that it takes the place of.
    at: Range<usize>,
    /// What was typed of it.
    typed: String,
    /// Which one Enter picks.
    pub on: usize,
    from: From,
}

enum From {
    Commands(Vec<Command>),
    Files {
        found: Vec<FoundFile>,
        search: Option<Running>,
    },
    /// Agents, and then the folders they work in.
    Agents(Vec<Mention>),
}

impl Picking {
    fn count(&self) -> usize {
        match &self.from {
            From::Commands(commands) => commands.len(),
            From::Files { found, .. } => found.len(),
            From::Agents(mentions) => mentions.len(),
        }
    }

    /// Whether there is something to see of it.
    fn shows(&self) -> bool {
        self.count() > 0 || matches!(self.from, From::Files { .. })
    }

    pub fn shown(&self) -> Option<ComposerPicking> {
        let rows = match &self.from {
            From::Commands(commands) => PickingRows::Commands {
                commands: commands
                    .iter()
                    .map(|command| CommandRow {
                        name: command.name.clone(),
                        about: command.about.clone(),
                    })
                    .collect(),
            },
            From::Files { found, search } => PickingRows::Files {
                files: found
                    .iter()
                    .map(|file| FileRow {
                        name: file.name.clone(),
                        folder: file
                            .relative
                            .rsplit_once('/')
                            .map_or("", |(folder, _)| folder)
                            .to_owned(),
                        is_folder: file.kind == "folder",
                    })
                    .collect(),
                is_searching: search.is_some(),
            },
            From::Agents(mentions) => PickingRows::Agents {
                agents: mentions.iter().map(MentionRow::of).collect(),
            },
        };
        self.shows().then(|| ComposerPicking {
            on: self.on,
            typed: self.typed.clone(),
            rows,
        })
    }
}

impl Now {
    /// Opens or closes the popup for what the caret stands in.
    pub(super) fn look_for_picking(&mut self) {
        let mention = mention_at(&self.text, self.caret);
        if mention.is_none() {
            self.dismissed = None;
        }
        self.picking = match mention {
            Some(at) if self.links.map.is_some() => self.look_for_agents(at),
            Some(at) => self.look_for_files(at),
            None => command_at(&self.text, self.caret).map(|at| self.look_for_commands(at)),
        };
    }

    fn look_for_agents(&mut self, at: Range<usize>) -> Option<Picking> {
        let before = self.picking.take();
        if self.dismissed == Some(at.start) {
            return None;
        }
        let typed = self.text[at.clone()].to_owned();
        let mentions = self.mentions(&typed);
        let last = mentions.len().checked_sub(1)?;
        let before = before.filter(|p| matches!(p.from, From::Agents(_)) && p.typed == typed);
        Some(Picking {
            on: before.map_or(0, |before| before.on.min(last)),
            from: From::Agents(mentions),
            at,
            typed,
        })
    }

    fn look_for_commands(&mut self, at: Range<usize>) -> Picking {
        let typed = self.text[at.clone()].to_owned();
        let before = self.picking.take();
        let before = before.filter(|p| matches!(p.from, From::Commands(_)) && p.typed == typed);
        let agent = self.session().map_or("", |session| &*session.tool);
        let mut commands = if self.is_draft() {
            of_draft()
        } else {
            of_session(agent, &self.plugins, &self.seen.commands)
        };
        if self.links.map.is_some() {
            // These set a mode that Fleet itself has no use for.
            commands.retain(|command| !matches!(&*command.name, "/plan" | "/permissions"));
        }
        commands.retain(|command| command.name.starts_with(&typed));
        Picking {
            on: before.map_or(0, |before| before.on),
            from: From::Commands(commands),
            at,
            typed,
        }
    }

    fn look_for_files(&mut self, at: Range<usize>) -> Option<Picking> {
        let before = self.picking.take();
        let session = self.session()?;
        if self.dismissed == Some(at.start) || session.project_path.is_empty() {
            return None;
        }
        let typed = self.text[at.clone()].to_owned();
        let before = before.and_then(|picking| match picking.from {
            From::Files { found, search } => {
                Some((picking.at, picking.typed, picking.on, found, search))
            }
            From::Commands(_) | From::Agents(_) => None,
        });
        let is_remote = session.exec_mode == "ssh";
        let root = if is_remote {
            session.remote_workdir.clone().unwrap_or_default()
        } else {
            session.project_path.clone()
        };
        let id = is_remote.then(|| session.id.clone());
        // What was found so far shows until the new ones are there.
        let (on, found, search) = match before {
            Some((place, had, on, found, search)) => {
                let on = if place.start == at.start { on } else { 0 };
                let search = if had == typed {
                    search
                } else {
                    // The one before ends first.
                    drop(search);
                    Some(self.search(root, typed.clone(), id))
                };
                (on, found, search)
            }
            None => (0, Vec::new(), Some(self.search(root, typed.clone(), id))),
        };
        Some(Picking {
            at,
            typed,
            on,
            from: From::Files { found, search },
        })
    }

    fn search(&self, root: String, typed: String, session: Option<String>) -> Running {
        let (client, door) = (self.links.client.clone(), self.door.clone());
        let search = self.links.runtime.spawn(async move {
            sleep(WAITS).await;
            let found = client.find_files(&root, &typed, MOST_FOUND, session.as_deref());
            let files = found.await.unwrap_or_default();
            door.leave(Came::Found { typed, files });
        });
        search.into()
    }

    pub(super) fn take_found(&mut self, of: &str, files: Vec<FoundFile>) {
        let Some(picking) = self.picking.as_mut().filter(|picking| picking.typed == of) else {
            return;
        };
        if let From::Files { found, search } = &mut picking.from {
            picking.on = picking.on.min(files.len().saturating_sub(1));
            *found = files;
            *search = None;
        }
    }

    /// Picks the one that is on. False when there is nothing to pick.
    pub(super) fn pick_here(&mut self) -> bool {
        let on = self.picking.as_ref().map(|picking| picking.on);
        on.is_some_and(|on| self.pick(on))
    }

    pub(super) fn pick(&mut self, nth: usize) -> bool {
        let Some(picking) = self.picking.take_if(|picking| nth < picking.count()) else {
            return false;
        };
        let at = picking.at.start..self.caret.max(picking.at.start);
        let (text, caret) = match &picking.from {
            From::Files { found, .. } => {
                let name = &found[nth].relative;
                self.mentioned.push(name.clone());
                put(&self.text, at, &format!("{name} "))
            }
            From::Agents(mentions) => {
                let name = mentions[nth].name();
                self.mentioned.push(name.to_owned());
                put(&self.text, at, &format!("{name} "))
            }
            From::Commands(commands) => match &commands[nth].text {
                Some(template) => {
                    let text = template.fill("");
                    let caret = text.len();
                    (text, caret)
                }
                None => put(&self.text, at, &format!("{} ", commands[nth].name)),
            },
        };
        self.set_text_at(&text, caret);
        true
    }

    /// Goes to the one before or after. False when nothing is open for it.
    pub(super) fn pick_other(&mut self, by: isize) -> bool {
        let Some(picking) = self.picking.as_mut().filter(|picking| picking.shows()) else {
            return false;
        };
        let last = picking.count().saturating_sub(1);
        picking.on = picking.on.saturating_add_signed(by).min(last);
        true
    }

    /// Closes the popup. False when none shows.
    pub(super) fn dismiss(&mut self) -> bool {
        let Some(picking) = self.picking.take_if(|picking| picking.shows()) else {
            return false;
        };
        if matches!(picking.from, From::Files { .. } | From::Agents(_)) {
            self.dismissed = Some(picking.at.start);
        }
        true
    }
}
