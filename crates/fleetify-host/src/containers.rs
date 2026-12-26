//! Docker's containers on this computer, to pick one for a new session
//! (`chat/docker-container-panel.tsx`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::ComposeFile;
use fleetify_client::Client;
use fleetify_viewmodel::container::{Containers, Docker, Opened};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::sleep;

use crate::new_session::said;

/// How often it looks whether a session's container still runs.
const LOOKS: Duration = Duration::from_secs(15);

/// What is known of Docker, for one window that asks.
#[derive(Clone)]
pub struct DockerContainers {
    client: Client,
    runtime: Handle,
    now: watch::Sender<Containers>,
    /// Counts what was asked for of Docker and of a container's folders: only
    /// the last answer counts.
    asked: Arc<AtomicU64>,
    opened: Arc<AtomicU64>,
}

impl DockerContainers {
    pub fn new(client: Client, runtime: Handle) -> Self {
        Self {
            client,
            runtime,
            now: watch::Sender::default(),
            asked: Arc::default(),
            opened: Arc::default(),
        }
    }

    pub fn watch(&self) -> watch::Receiver<Containers> {
        self.now.subscribe()
    }

    /// Looks whether Docker is there, and then for its containers and images.
    pub fn check(&self) {
        self.close();
        let number = self.asked.fetch_add(1, Ordering::Relaxed) + 1;
        self.now.send_modify(|now| now.docker = Docker::Checking);
        let this = self.clone();
        self.runtime.spawn(async move {
            let status = this.client.docker_status().await;
            let docker = match status {
                Ok(status) => status.into(),
                Err(why) => Docker::Down(said(why)),
            };
            let is_ready = docker == Docker::Ready;
            this.put(number, |now| now.docker = docker);
            if is_ready {
                // Without these a name can still be typed.
                let images = this.client.docker_images().await.unwrap_or_default();
                this.put(number, |now| now.images = images);
            }
        });
        self.read();
    }

    /// Reads which containers run.
    pub fn read(&self) {
        self.now.send_modify(|now| {
            now.is_reading = true;
            now.failed = None;
        });
        let this = self.clone();
        self.runtime.spawn(async move { this.look().await });
    }

    async fn look(&self) {
        let read = self.client.docker_containers().await;
        self.now.send_if_modified(|now| {
            let before = now.clone();
            (now.is_reading, now.is_known) = (false, true);
            match read {
                Ok(all) => (now.all, now.failed) = (all, None),
                Err(why) => (now.all, now.failed) = (Vec::new(), Some(said(why))),
            }
            *now != before
        });
    }

    /// Reads them again and again, until the future is dropped.
    pub async fn keep_looking(self) {
        loop {
            self.look().await;
            sleep(LOOKS).await;
        }
    }

    /// Shows the folders of `container`, and looks whether `program` is in it.
    pub fn open(&self, container: &str, program: &str) {
        self.now
            .send_modify(|now| now.opened = Some(Opened::new(container)));
        self.go_to("/");
        let (this, id, program) = (self.clone(), container.to_owned(), program.to_owned());
        self.runtime.spawn(async move {
            // It isn't known then, which isn't the same as that it isn't there.
            let Ok(has) = this.client.container_has(&id, &program).await else {
                return;
            };
            this.now.send_if_modified(|now| {
                let opened = now.opened.as_mut().filter(|own| own.container == id);
                let is_open = opened.is_some();
                if let Some(opened) = opened {
                    opened.has_agent = Some(has);
                }
                is_open
            });
        });
    }

    /// Reads the folder `path` of the container that is open.
    pub fn go_to(&self, path: &str) {
        let number = self.opened.fetch_add(1, Ordering::Relaxed) + 1;
        let mut container = None;
        self.now.send_modify(|now| {
            if let Some(opened) = &mut now.opened {
                (opened.is_reading, opened.failed) = (true, None);
                container = Some(opened.container.clone());
            }
        });
        let Some(container) = container else { return };
        let (this, path) = (self.clone(), path.to_owned());
        self.runtime.spawn(async move {
            let read = this.client.container_folder(&container, &path).await;
            this.now.send_if_modified(|now| {
                let is_last = this.opened.load(Ordering::Relaxed) == number;
                let Some(opened) = now.opened.as_mut().filter(|_| is_last) else {
                    return false;
                };
                opened.is_reading = false;
                match read {
                    Ok(folder) => opened.folder = folder,
                    Err(why) => {
                        opened.failed = Some(said(why));
                        opened.folder.entries.clear();
                    }
                }
                true
            });
        });
    }

    /// Shows the folders of none.
    pub fn close(&self) {
        self.opened.fetch_add(1, Ordering::Relaxed);
        self.now.send_if_modified(|now| now.opened.take().is_some());
    }

    /// Writes a compose file to `folder` that has `image` and a container for
    /// the agent beside it.
    ///
    /// # Errors
    ///
    /// When there is one already, or it can't be written.
    pub async fn compose_for(&self, folder: &str, image: &str) -> Result<ComposeFile, String> {
        let written = self.client.write_compose_file(folder, image).await;
        written.map_err(said)
    }

    fn put(&self, number: u64, change: impl FnOnce(&mut Containers)) {
        self.now.send_if_modified(|now| {
            let is_last = self.asked.load(Ordering::Relaxed) == number;
            if is_last {
                change(now);
            }
            is_last
        });
    }
}
