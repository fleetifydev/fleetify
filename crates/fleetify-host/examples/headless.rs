//! Boots the whole core without a window, lists the sessions and shows one's
//! chat as an app would: through the view models, by what changes.
//!
//! ```sh
//! FLEETIFY_HOME=~/.fleetify-native-1 FLEETIFY_BACKEND_PORT=8866 FLEETIFY_NOAUTH=1 \
//!     cargo run -p fleetify-host --example headless -- --create ollama --send "Hello"
//! ```
//!
//! It shows the session `--session` names, or a new one that `--create`
//! makes for an agent in the current folder (with `--model`, if given), or
//! else the first of the list. With `--send` it sends that message and ends
//! after the turn, otherwise it goes on until Ctrl-C.
//!
//! `FLEETIFY_HOME` has to be set, and everything it writes but the log stays
//! in there: it must not open the installed app's database. `FLEETIFY_NOAUTH`
//! (debug builds only) runs it without a sign-in; without it, it uses the
//! app's.

use std::error::Error;
use std::sync::Arc;

use fleetify_backend::intelligence::BasicIntelligence;
use fleetify_client::protocol::{NewSession, Session};
use fleetify_desktop::events::EventSink;
use fleetify_host::backend::AppParts;
use fleetify_host::backend_ready::{wait_until_bound, BackendStart};
use fleetify_host::{environment, Host, HostOptions, ViewModels};
use fleetify_viewmodel::chat::{Outgoing, Transcript};
use fleetify_viewmodel::observe::{Shown, Update};
use fleetify_viewmodel::sessions::list::ListOptions;
use fleetify_viewmodel::sessions::SessionListVm;
use serde_json::Value;

#[derive(Default)]
struct Args {
    session: Option<String>,
    create: Option<String>,
    model: Option<String>,
    send: Option<String>,
}

impl Args {
    fn read() -> Result<Self, String> {
        let mut args = Self::default();
        let mut given = std::env::args().skip(1);
        while let Some(name) = given.next() {
            let slot = match name.as_str() {
                "--session" => &mut args.session,
                "--create" => &mut args.create,
                "--model" => &mut args.model,
                "--send" => &mut args.send,
                _ => return Err(format!("unknown argument {name}")),
            };
            *slot = Some(given.next().ok_or(format!("{name} needs a value"))?);
        }
        Ok(args)
    }
}

/// Prints what the desktop services tell the UI.
struct Printed;

impl EventSink for Printed {
    fn emit(&self, event: &str, payload: Value) {
        println!("[app] {event} {payload}");
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    // ssh runs this program again to ask for a password (remote connections):
    // it answers through the running one and does nothing else.
    if let Some(code) = fleetify_backend::services::remote::askpass::run_if_requested() {
        std::process::exit(code);
    }
    environment::prepare();
    let args = Args::read()?;
    if std::env::var_os("FLEETIFY_HOME").is_none_or(|home| home.is_empty()) {
        return Err("set FLEETIFY_HOME to a folder of its own".into());
    }
    let parts = AppParts {
        intelligence: Arc::new(BasicIntelligence),
        session_backends: Vec::new(),
    };
    let mut options = HostOptions::new(parts, Arc::new(Printed));
    options.data_dir = Some(fleetify_core::fleetify_home().join("app-data"));

    let host = Host::boot(options)?;
    let outcome = host.handle().block_on(async {
        tokio::select! {
            outcome = run(&host, args) => outcome,
            _ = tokio::signal::ctrl_c() => Ok(()),
        }
    });
    host.shutdown();
    outcome
}

async fn run(host: &Host, args: Args) -> Result<(), Box<dyn Error>> {
    if !wait_until_bound(host.started()).await {
        return Err(match &*host.started().borrow() {
            BackendStart::Failed(why) => format!("the backend didn't start: {why:?}"),
            _ => "the backend didn't start".to_owned(),
        }
        .into());
    }
    let created = match args.create {
        Some(tool) => {
            let session = NewSession {
                title: "Headless".to_owned(),
                project_path: std::env::current_dir()?.display().to_string(),
                tool,
                model_name: args.model,
                ..NewSession::default()
            };
            Some(host.client().create_session(&session).await?.id)
        }
        None => None,
    };

    let ViewModels {
        sessions, chats, ..
    } = host.view_models("en-US", ListOptions::default());
    let list = loaded(&sessions).await;
    println!("{} sessions", list.len());
    for session in list.iter() {
        println!(
            "  {}  {:<8} {:<12} {}",
            session.id, session.status, session.tool, session.title
        );
    }
    let first = list.first().map(|session| session.id.clone());
    let Some(id) = created.or(args.session).or(first) else {
        println!("nothing to show: make a session with --create <agent>");
        return Ok(());
    };

    println!("showing {id}");
    let chat = chats.open(&id);
    let mut changes = chat.transcript().subscribe();
    let sends = args.send.is_some();
    if let Some(text) = args.send {
        chat.send(Outgoing {
            text,
            ..Outgoing::default()
        });
    }
    // Kept by the changes alone, as an app does.
    let mut shown = Shown::<Transcript>::default();
    let mut ran = false;
    while let Some(update) = changes.next().await {
        match &update {
            Update::Reset { rev, .. } => println!("{rev:>5} all of it"),
            Update::Changes { rev, changes } => {
                for change in changes {
                    println!("{rev:>5} {change:?}");
                }
            }
        }
        if shown.update(update).is_err() {
            return Err("an update was missed".into());
        }
        let running = shown.snapshot.turn.running;
        ran |= running;
        if sends && ran && !running {
            break;
        }
    }
    if shown.snapshot != chat.transcript().snapshot() {
        return Err("the changes don't add up to the chat".into());
    }
    for message in shown.snapshot.messages.iter() {
        println!(
            "{} {:?}: {}",
            message.timestamp,
            message.role,
            serde_json::to_string(&message.content)?
        );
    }
    let glance = shown.snapshot.glance();
    println!("in the list: {:?}, {:?}", glance.first_ask, glance.detail);
    Ok(())
}

/// Every session there is, once the backend said.
async fn loaded(list: &SessionListVm) -> Arc<Vec<Arc<Session>>> {
    let mut changes = list.list().subscribe();
    while let Some(update) = changes.next().await {
        drop(update);
        if list.list().snapshot().loaded {
            break;
        }
    }
    list.sessions().snapshot().0
}
