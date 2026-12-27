//! The pictures of the accounts and organizations.

use std::collections::HashMap;
use std::sync::Arc;

use fleetify_desktop::pictures;
use gpui::{Context, Image};
use tokio::runtime::Handle;

use super::GitHubDialog;
use crate::ui::picture::read_picture;

pub struct Pictures {
    runtime: Handle,
    /// By address. `None` for one that is on its way, or that can't be shown.
    all: HashMap<String, Option<Arc<Image>>>,
}

impl Pictures {
    pub fn new(runtime: Handle) -> Self {
        Self {
            runtime,
            all: HashMap::new(),
        }
    }

    /// The one at `address`, once it is here.
    pub fn get(&mut self, address: &str, cx: &mut Context<GitHubDialog>) -> Option<Arc<Image>> {
        if let Some(known) = self.all.get(address) {
            return known.clone();
        }
        self.all.insert(address.to_owned(), None);
        let address = address.to_owned();
        let asked = address.clone();
        let fetched = self.runtime.spawn(async move {
            // The address says whose picture it is.
            let picture = pictures::fetch(&asked).await.inspect_err(|why| {
                tracing::debug!(why = why.reason(), "an account's picture didn't load");
            });
            let picture = picture.ok()?;
            let read = move || read_picture(&picture.kind, picture.bytes);
            tokio::task::spawn_blocking(read).await.ok().flatten()
        });
        cx.spawn(async move |this, cx| {
            let picture = fetched.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                this.pictures.all.insert(address, picture);
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// Lets go of what GPUI made of them.
    pub fn forget(&mut self, cx: &mut gpui::App) {
        for picture in self.all.drain().filter_map(|(_, picture)| picture) {
            picture.remove_asset(cx);
        }
    }
}
