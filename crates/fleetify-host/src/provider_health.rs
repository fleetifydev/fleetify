//! How the providers of models answer with their keys, and whether Ollama is
//! there (`hooks/use-provider-health.ts`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fleetify_client::protocol::KeyCheck;
use fleetify_client::Client;
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::{installers, providers};
use fleetify_viewmodel::agents::{Agent, Kind};
use fleetify_viewmodel::settings::providers::{Installing, KeyHealth, OllamaHealth};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::sleep;

const LOOK_EVERY: Duration = Duration::from_secs(2);
/// Ten minutes.
const LOOKS: u32 = 300;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Health {
    /// By the provider's ID.
    pub keys: HashMap<String, KeyHealth>,
    pub ollama: OllamaHealth,
}

/// Dropping it ends what it asks.
pub struct ProviderHealth {
    client: Client,
    services: Arc<dyn DesktopHost>,
    runtime: Handle,
    health: watch::Sender<Health>,
    asking: Mutex<Work>,
    installing: Mutex<Work>,
}

/// Work that ends when other work takes its place.
#[derive(Default)]
struct Work(Option<AbortHandle>);

impl Work {
    fn replace(&mut self, by: Option<AbortHandle>) {
        if let Some(before) = std::mem::replace(&mut self.0, by) {
            before.abort();
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.replace(None);
    }
}

fn set(work: &Mutex<Work>, by: Option<AbortHandle>) {
    let mut work = work.lock().unwrap_or_else(PoisonError::into_inner);
    work.replace(by);
}

impl ProviderHealth {
    pub fn new(client: Client, services: Arc<dyn DesktopHost>, runtime: Handle) -> Self {
        Self {
            client,
            services,
            runtime,
            health: watch::Sender::default(),
            asking: Mutex::default(),
            installing: Mutex::default(),
        }
    }

    pub fn health(&self) -> watch::Receiver<Health> {
        self.health.subscribe()
    }

    /// Asks how those of `tiles` stand that are reached over HTTP.
    pub fn check(&self, tiles: &[Agent]) {
        let tiles = tiles.iter().filter(|tile| tile.spec.kind == Kind::Api);
        let providers: Vec<_> = tiles
            .map(|tile| (tile.spec.id.clone(), tile.has_key))
            .collect();
        self.health.send_modify(|health| {
            for (id, has_key) in &providers {
                let known = health.keys.entry(id.clone()).or_default();
                if *has_key && *known == KeyHealth::NoKey {
                    *known = KeyHealth::Testing;
                }
            }
            if !matches!(health.ollama, OllamaHealth::Installing(_)) {
                health.ollama = OllamaHealth::Looking;
            }
        });
        let (client, services) = (self.client.clone(), self.services.clone());
        let health = self.health.clone();
        let work = self.runtime.spawn(async move {
            tokio::join!(
                check_keys(&client, services, providers, &health),
                look_for_ollama(&client, &health),
            );
        });
        set(&self.asking, Some(work.abort_handle()));
    }

    /// Installs Ollama, and waits for it to run.
    pub fn install_ollama(&self) {
        let (client, health) = (self.client.clone(), self.health.clone());
        show(&health, OllamaHealth::Installing(Installing::Installer));
        // In a task of its own: an installer that is stopped halfway leaves
        // half an Ollama behind.
        let installer = self.runtime.spawn(installers::install_ollama());
        let work = self.runtime.spawn(async move {
            // Else it opened the page to download it from.
            let in_browser = installer.await.unwrap_or_default()["ok"] != true;
            show(
                &health,
                OllamaHealth::Installing(Installing::Daemon { in_browser }),
            );
            for _ in 0..LOOKS {
                sleep(LOOK_EVERY).await;
                match client.find_ollama(false).await {
                    Ok(found) if found.running => {
                        return show(&health, OllamaHealth::Running(found.models.len()));
                    }
                    _ => {}
                }
            }
            show(
                &health,
                OllamaHealth::Installing(Installing::TimedOut { in_browser }),
            );
        });
        set(&self.installing, Some(work.abort_handle()));
    }

    /// No longer waits for it. An installer that runs may go on.
    pub fn stop_waiting(&self) {
        set(&self.installing, None);
        show(&self.health, OllamaHealth::Missing);
    }
}

fn show(health: &watch::Sender<Health>, ollama: OllamaHealth) {
    health.send_modify(|health| health.ollama = ollama);
}

/// The backend tried the keys as it started. Those it hasn't are tried here.
async fn check_keys(
    client: &Client,
    services: Arc<dyn DesktopHost>,
    providers: Vec<(String, bool)>,
    health: &watch::Sender<Health>,
) {
    // It found no key where one was saved since then.
    let mut checks = client.check_keys().await.unwrap_or_default();
    checks.retain(|_, check| *check != KeyCheck::NoKey);
    // One without a key of its own may have been tried with its main
    // account's. Else its key is gone since, and the answer with it.
    for (id, has_key) in &providers {
        if !has_key && checks.contains_key(id) && !has_main_account(client, id).await {
            checks.remove(id);
        }
    }
    health.send_modify(|health| {
        for (id, has_key) in &providers {
            let answer = KeyHealth::from_check(checks.get(id), *has_key);
            health.keys.insert(id.clone(), answer);
        }
    });
    let untried = |(id, has_key): &(String, bool)| *has_key && !checks.contains_key(id);
    let mut tries = JoinSet::new();
    for (id, _) in providers.into_iter().filter(untried) {
        let services = services.clone();
        tries.spawn(async move {
            // No key stands for the saved one.
            let answer = providers::test_connection(&*services, id.clone(), String::new()).await;
            let answer = if answer["ok"] == true {
                KeyHealth::Ok {
                    latency_ms: answer["latency_ms"].as_u64().unwrap_or_default(),
                }
            } else {
                KeyHealth::Failed {
                    code: answer["code"].as_str().map(str::to_owned),
                }
            };
            (id, answer)
        });
    }
    while let Some(tried) = tries.join_next().await {
        if let Ok((id, answer)) = tried {
            health.send_modify(|health| {
                health.keys.insert(id, answer);
            });
        }
    }
}

/// Whether the provider `id` runs on the key of an account that was added.
async fn has_main_account(client: &Client, id: &str) -> bool {
    let accounts = client.accounts(id).await.unwrap_or_default();
    let mut accounts = accounts.into_iter();
    let Some(main) = accounts.find(|account| account.is_default && !account.system) else {
        return false;
    };
    // The backend doesn't say whether an account has a key.
    let key = providers::get_account_key_preview(id.to_owned(), main.id).await;
    key["preview"].is_string()
}

async fn look_for_ollama(client: &Client, health: &watch::Sender<Health>) {
    let found = match client.find_ollama(false).await {
        // One that is installed may just be slow to answer.
        Ok(found) if found.running || found.installed => OllamaHealth::Running(found.models.len()),
        Ok(_) => OllamaHealth::Missing,
        Err(error) => OllamaHealth::Failed(error.to_string()),
    };
    health.send_modify(|health| {
        if !matches!(health.ollama, OllamaHealth::Installing(_)) {
            health.ollama = found;
        }
    });
}
