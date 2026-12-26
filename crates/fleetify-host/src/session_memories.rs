//! What the agent of a session remembers, read and put right
//! (`workspace/panes/memories-view.tsx`).

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::workspace::memories::{with_body, without_note, Memories, MemoryKind};
use tokio::runtime::Handle;
use tokio::sync::watch;

/// Those of one session, for as long as they show. Cheap to clone.
#[derive(Clone)]
pub struct SessionMemories {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    runtime: Handle,
    session: String,
    now: watch::Sender<Arc<Memories>>,
    /// How often they were read. An answer to an earlier one is too old.
    reads: Mutex<usize>,
    /// Notes are deleted one after another: each reads the list of them only
    /// once the one before has written it.
    deletes: tokio::sync::Mutex<()>,
}

impl SessionMemories {
    /// Reads them too.
    pub fn new(client: Client, runtime: Handle, session: &str) -> Self {
        let own = Self {
            kept: Arc::new(Kept {
                client,
                runtime,
                session: session.to_owned(),
                now: watch::Sender::default(),
                reads: Mutex::default(),
                deletes: tokio::sync::Mutex::default(),
            }),
        };
        own.read();
        own
    }

    pub fn watch(&self) -> watch::Receiver<Arc<Memories>> {
        self.kept.now.subscribe()
    }

    /// Reads all of them again, unless that is under way.
    pub fn read_anew(&self) {
        if !self.kept.now.borrow().is_loading {
            self.read();
        }
    }

    /// Reads all of them again. What was asked for before counts no more.
    pub fn read(&self) {
        let kept = self.kept.clone();
        let nth = {
            let reads = kept.reads.lock();
            let mut reads = reads.unwrap_or_else(PoisonError::into_inner);
            *reads += 1;
            *reads
        };
        kept.change(|now| {
            now.is_loading = true;
            now.trouble = None;
        });
        self.kept.runtime.spawn(async move {
            let (notes, agent) = tokio::join!(
                kept.client.project_notes(&kept.session),
                kept.client.agent_memory(&kept.session),
            );
            let reads = kept.reads.lock();
            if *reads.unwrap_or_else(PoisonError::into_inner) != nth {
                return;
            }
            kept.change(|now| {
                now.is_loading = false;
                now.trouble = notes
                    .as_ref()
                    .err()
                    .map(|error| said("Couldn’t load memories", error));
                now.notes = Some(notes.unwrap_or_default());
                now.agent = agent.unwrap_or_default();
            });
        });
    }

    /// Runs `work` on the core's threads to its end, also if nobody waits for it.
    /// Whether it worked out.
    fn carry_out<W>(&self, work: impl FnOnce(Arc<Kept>) -> W) -> impl Future<Output = bool> + Send
    where
        W: Future<Output = Result<(), String>> + Send + 'static,
    {
        let kept = self.kept.clone();
        let work = work(kept.clone());
        let done = self.kept.runtime.spawn(async move {
            let done = work.await;
            kept.change(|now| now.trouble = done.as_ref().err().cloned());
            done.is_ok()
        });
        let own = self.clone();
        let done = self.kept.runtime.spawn(async move {
            let done = done.await.unwrap_or(false);
            // What is being read may be of before that.
            if done && own.kept.now.borrow().is_loading {
                own.read();
            }
            done
        });
        async move { done.await.unwrap_or(false) }
    }

    /// Saves what the user wrote in a card, or without a `key` in a new note, to
    /// its end also if nobody waits for it. Whether that worked out. Only a note
    /// has a `title`.
    pub async fn save(&self, kind: MemoryKind, key: Option<&str>, title: &str, text: &str) -> bool {
        match (kind, key) {
            (MemoryKind::Note, None) => self.add_note(title, text).await,
            (MemoryKind::Note, Some(id)) => self.change_note(id, title, text).await,
            (MemoryKind::Own, Some(path)) => self.change_own(path, text).await,
            (MemoryKind::Instructions, Some(path)) => self.change_instructions(path, text).await,
            (MemoryKind::Own | MemoryKind::Instructions, None) => false,
        }
    }

    /// Deletes a note. The files with instructions stay.
    pub fn delete(&self, kind: MemoryKind, key: &str) {
        match kind {
            MemoryKind::Note => self.delete_note(key),
            // It goes on by itself.
            MemoryKind::Own => drop(self.delete_own(key)),
            MemoryKind::Instructions => {}
        }
    }

    fn add_note(&self, title: &str, content: &str) -> impl Future<Output = bool> + Send {
        let (title, content) = (title.trim().to_owned(), content.trim().to_owned());
        self.carry_out(|kept| async move {
            let note = kept
                .client
                .add_project_note(&kept.session, &title, &content);
            let note = note
                .await
                .map_err(|error| said("Save memory failed", &error))?;
            kept.change(|now| now.notes.get_or_insert_default().insert(0, note));
            Ok(())
        })
    }

    fn change_note(
        &self,
        id: &str,
        title: &str,
        content: &str,
    ) -> impl Future<Output = bool> + Send {
        let (title, content) = (title.trim().to_owned(), content.trim().to_owned());
        let id = id.to_owned();
        self.carry_out(|kept| async move {
            let client = &kept.client;
            let note = client.change_project_note(&kept.session, &id, &title, &content);
            let note = note
                .await
                .map_err(|error| said("Update memory failed", &error))?;
            kept.change(|now| {
                for old in now.notes.iter_mut().flatten().filter(|old| old.id == id) {
                    old.title.clone_from(&note.title);
                    old.content.clone_from(&note.content);
                }
            });
            Ok(())
        })
    }

    fn delete_note(&self, id: &str) {
        let id = id.to_owned();
        let own = self.clone();
        self.kept.change(|now| {
            if let Some(notes) = &mut now.notes {
                notes.retain(|note| note.id != id);
            }
        });
        self.kept.runtime.spawn(async move {
            let kept = &own.kept;
            let gone = kept.client.delete_project_note(&kept.session, &id).await;
            // It is still there, or what is being read may be of before that.
            if gone.is_err() || kept.now.borrow().is_loading {
                own.read();
            }
        });
    }

    /// Gives one of the agent's own notes another text.
    fn change_own(&self, path: &str, body: &str) -> impl Future<Output = bool> + Send {
        let (path, body) = (path.to_owned(), body.to_owned());
        self.carry_out(|kept| async move {
            let file = kept.client.read_agent_memory(&kept.session, &path).await;
            let file = file.map_err(|error| said("Couldn’t read the note", &error))?;
            let next = with_body(&file, &body);
            let saved = kept.client.save_agent_memory(&kept.session, &path, &next);
            let saved = saved.await;
            saved.map_err(|error| said("Couldn’t save the note", &error))?;
            kept.change(|now| {
                let own = now.agent.entries.iter_mut();
                for file in own.filter(|file| file.path == path) {
                    body.trim().clone_into(&mut file.body);
                    file.modified = Some(since_epoch());
                }
            });
            Ok(())
        })
    }

    /// Deletes one of the agent's own notes, and its line in the list of them.
    fn delete_own(&self, path: &str) -> impl Future<Output = bool> + Send {
        let path = path.to_owned();
        self.carry_out(|kept| async move {
            let _turn = kept.deletes.lock().await;
            let (client, session) = (&kept.client, &kept.session);
            let now = kept.now.borrow().clone();
            let Some(file) = now.agent.entries.iter().find(|file| file.path == path) else {
                return Ok(());
            };
            // All of the list is read first: without it nothing is deleted.
            let index = match file.index_path.as_deref() {
                Some(index) => {
                    let list = client.read_agent_memory(session, index).await;
                    let list = list.map_err(|error| {
                        said("Couldn’t read MEMORY.md, so nothing was deleted", &error)
                    })?;
                    Some((index, list))
                }
                None => None,
            };
            let gone = client.delete_agent_memory(session, &path).await;
            gone.map_err(|error| said("Couldn’t delete the note", &error))?;
            kept.change(|now| now.agent.entries.retain(|file| file.path != path));
            let next =
                index.and_then(|(index, list)| Some((index, without_note(&list, &file.file)?)));
            if let Some((index, next)) = next {
                let saved = client.save_agent_memory(session, index, &next).await;
                saved.map_err(|_| {
                    "The note was deleted, but its line in MEMORY.md couldn’t be removed".to_owned()
                })?;
            }
            Ok(())
        })
    }

    fn change_instructions(&self, path: &str, content: &str) -> impl Future<Output = bool> + Send {
        let (path, content) = (path.to_owned(), content.to_owned());
        self.carry_out(|kept| async move {
            let saved = kept
                .client
                .save_agent_memory(&kept.session, &path, &content);
            let saved = saved.await;
            saved.map_err(|error| said("Couldn’t save the file", &error))?;
            kept.change(|now| {
                let files = now.agent.instructions.iter_mut();
                for file in files.filter(|file| file.path == path) {
                    file.content.clone_from(&content);
                    file.modified = Some(since_epoch());
                }
            });
            Ok(())
        })
    }
}

impl Kept {
    fn change(&self, change: impl FnOnce(&mut Memories)) {
        self.now.send_modify(|now| change(Arc::make_mut(now)));
    }
}

/// What didn't work, with what the backend says of it.
fn said(what: &str, error: &ClientError) -> String {
    match error {
        ClientError::Refused { message, .. } if message.trim().is_empty() => what.to_owned(),
        ClientError::Refused { message, .. } => format!("{what}: {}", message.trim()),
        error => format!("{what}: {error}"),
    }
}

fn since_epoch() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX))
}
