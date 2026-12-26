//! What the user changes about the agents and providers in the settings, where
//! that takes more than one step (`settings/agents/*.tsx`,
//! `settings/models/*.tsx`). What an error says is for the user.

use std::future::Future;
use std::time::Duration;

use fleetify_client::protocol::{AccountKind, Deleted};
use fleetify_client::{Client, ClientError};
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::{installers, ollama, providers};
use fleetify_viewmodel::agents::AgentsVm;
use fleetify_viewmodel::settings::ollama::Found;
use fleetify_viewmodel::settings::providers::why;
use fleetify_viewmodel::settings::sign_in::SignInKey;
use serde_json::Value;

use crate::agent_setup::AgentSetup;
use crate::models::load_agents;

/// The provider that also needs the ID of an account.
pub const CLOUDFLARE: &str = "cloudflare-workers-ai";
/// The agent that is a Python package, and is signed in with a key.
pub const SDK: &str = "antigravity-sdk";
/// What is said of a key that couldn't be saved, where nothing says why.
pub const NOT_SAVED: &str = "Key save failed.";

/// How long a saved key settles before its agent is looked at again.
const SETTLES: Duration = Duration::from_millis(250);
/// The most of an installer's error that shows, in characters.
const ERROR: usize = 80;

/// Changes something of the catalogue, and reads it again before it answers.
pub async fn change<T>(
    services: &dyn DesktopHost,
    agents: &AgentsVm,
    work: impl Future<Output = T>,
) -> T {
    let done = work.await;
    load_agents(services, agents).await;
    done
}

fn done(answer: &Value, otherwise: &str) -> Result<(), String> {
    if answer["ok"] == true {
        Ok(())
    } else {
        Err(why(answer, otherwise))
    }
}

/// Saves the key of a provider, or of [`SDK`]. It turns them on too.
///
/// # Errors
///
/// When it couldn't be saved.
pub async fn save_key(services: &dyn DesktopHost, id: String, key: String) -> Result<(), String> {
    let answer = providers::set_key(services, id, key).await;
    done(&answer, NOT_SAVED)
}

/// Saves the key of [`SDK`], and has `setup` look at it again.
///
/// # Errors
///
/// When it couldn't be saved.
pub async fn save_sdk_key(
    services: &dyn DesktopHost,
    setup: &AgentSetup,
    key: String,
) -> Result<(), String> {
    save_key(services, SDK.to_owned(), key).await?;
    tokio::time::sleep(SETTLES).await;
    setup.signed_in(SignInKey::new(SDK, None));
    Ok(())
}

/// Saves the token of Cloudflare and its account once Cloudflare says that they
/// go together.
///
/// # Errors
///
/// When they don't, when Cloudflare couldn't be asked, or when they couldn't be
/// saved.
pub async fn connect_cloudflare(
    client: &Client,
    services: &dyn DesktopHost,
    token: String,
    account: String,
) -> Result<(), String> {
    const REFUSED: &str = "Couldn't verify the token for this account.";
    match client.check_cloudflare(&token, &account).await {
        Ok(check) if check.valid => {}
        Ok(check) => {
            let why = check.error.filter(|why| !why.is_empty());
            return Err(why.unwrap_or_else(|| REFUSED.to_owned()));
        }
        Err(error) => {
            tracing::warn!(%error, "the token couldn't be checked");
            return Err(REFUSED.to_owned());
        }
    }
    let saved = providers::set_key(services, CLOUDFLARE.to_owned(), token).await;
    done(&saved, REFUSED)?;
    let saved = providers::set_cloudflare_account_id(services, account).await;
    done(&saved, REFUSED)
}

pub async fn disconnect_cloudflare(services: &dyn DesktopHost) {
    providers::delete_key(services, CLOUDFLARE.to_owned()).await;
    providers::set_cloudflare_account_id(services, String::new()).await;
}

/// Installs an agent, and has `setup` look for it.
///
/// # Errors
///
/// When that didn't work: the first line of what its installer says.
pub async fn install_agent(setup: &AgentSetup, id: String) -> Result<(), String> {
    let answer = installers::install_provider(id).await;
    setup.look(true);
    if answer["success"] == true {
        return Ok(());
    }
    let error = why(&answer, "Install failed");
    let line = error.lines().next().unwrap_or_default();
    Err(line.chars().take(ERROR).collect())
}

/// Gives the agent `name` the key of a provider whose models it is to run, and
/// notes with `setup` that it is signed in.
///
/// # Errors
///
/// When it didn't take the key, or still has no provider.
pub async fn add_agent_key(
    client: &Client,
    setup: &AgentSetup,
    of: SignInKey,
    name: &str,
    provider: String,
    key: String,
) -> Result<(), String> {
    let (agent, account) = (of.agent.clone(), of.account.clone());
    let saved = providers::agent_add_provider_key(agent, provider, key, account).await;
    done(&saved, &format!("{name} didn't accept the key."))?;
    // Where nobody can say, the key counts as good.
    let now = client.agent_sign_in(&of.agent, of.account.as_deref()).await;
    if now.is_ok_and(|now| !now.authenticated) {
        return Err(format!(
            "The key was saved, but {name} still has no provider. Try another key."
        ));
    }
    setup.signed_in(of);
    Ok(())
}

/// Deletes the account `id` of the agent or provider `of`, and its key. Unless
/// it is to go `anyway`, one that sessions use stays.
///
/// # Errors
///
/// When the backend can't be asked, or can't delete it.
pub async fn delete_account(
    client: &Client,
    services: &dyn DesktopHost,
    (of, kind): (String, AccountKind),
    id: String,
    anyway: bool,
) -> Result<Deleted, ClientError> {
    let deleted = client.delete_account(&of, &id, anyway).await?;
    if matches!(deleted, Deleted::Gone) && kind == AccountKind::Http {
        providers::delete_account_key(services, of, id).await;
    }
    Ok(deleted)
}

/// Asks the Ollama at `base`, or at the address it is known to have, which
/// models it has and which are loaded.
pub async fn find_ollama(services: &dyn DesktopHost, base: Option<String>) -> Found {
    let found = ollama::probe(services, base).await;
    let loaded = if found["ok"] == true {
        let base = found["base_url"].as_str().map(str::to_owned);
        ollama::ps(services, base).await
    } else {
        Value::Null
    };
    Found::read(&found, &loaded)
}
