//! Boots the whole core without a window, lists the sessions and prints one's
//! live events.
//!
//! ```sh
//! FLEETIFY_HOME=~/.fleetify-native-1 FLEETIFY_BACKEND_PORT=8866 FLEETIFY_NOAUTH=1 \
//!     cargo run -p fleetify-host --example headless -- --create ollama --send "Hello"
//! ```
//!
//! It follows the session `--session` names, or a new one that `--create`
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
use fleetify_client::live::{self, LiveEvent};
use fleetify_client::protocol::{Event, NewSession, Session};
use fleetify_desktop::events::EventSink;
use fleetify_host::backend::AppParts;
use fleetify_host::backend_ready::{wait_until_bound, BackendStart};
use fleetify_host::{environment, Host, HostOptions};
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
    let client = host.client();
    let created = match args.create {
        Some(tool) => {
            let session = NewSession {
                title: "Headless".to_owned(),
                project_path: std::env::current_dir()?.display().to_string(),
                tool,
                model_name: args.model,
                use_worktree: false,
            };
            Some(client.create_session(&session).await?.id)
        }
        None => None,
    };

    let sessions = client.sessions(false).await?;
    println!("{} sessions", sessions.len());
    for Session {
        id,
        status,
        tool,
        title,
        ..
    } in &sessions
    {
        println!("  {id}  {status:<8} {tool:<12} {title}");
    }
    let first = sessions.first().map(|session| session.id.clone());
    let Some(id) = created.or(args.session).or(first) else {
        println!("nothing to follow: make a session with --create <agent>");
        return Ok(());
    };
    for message in client.messages(&id, 50, None).await? {
        println!(
            "{} {}: {}",
            message.timestamp, message.role, message.content
        );
    }

    println!("following {id}");
    let (live, mut events, connection) = live::connect(client.transport());
    tokio::spawn(connection);
    live.follow(&id);
    let sent = args.send.map(|message| live.send(&id, message));
    while let Some(event) = events.recv().await {
        let frame = match event {
            LiveEvent::Frame(frame) => *frame,
            other => {
                println!("[socket] {other:?}");
                continue;
            }
        };
        let seq = frame.seq.map_or("-".to_owned(), |seq| seq.to_string());
        println!("{seq:>5} {:?}", frame.event);
        let over = match &frame.event {
            Event::Status { status, continues } => status == "done" && !continues,
            Event::CommandRejected { command_id, .. } => sent.as_ref() == Some(command_id),
            _ => false,
        };
        if over && sent.is_some() {
            break;
        }
    }
    Ok(())
}
