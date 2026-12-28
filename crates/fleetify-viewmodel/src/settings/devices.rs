//! Where the account is signed in (`settings/account/devices-card.tsx`,
//! `lib/account-devices.ts`).

use serde::Deserialize;
use serde_json::Value;

use crate::clock;
use crate::fleet::face::agent_name;
use crate::sessions::list::{folder_name, RowState};

/// The installs and browsers the account is signed in on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    /// This install first.
    pub desktops: Vec<Desktop>,
    pub browsers: Vec<Browser>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Desktop {
    pub id: String,
    /// The name the user gave it.
    pub name: Option<String>,
    /// What to call it: its name, or its system's.
    pub label: String,
    pub is_this: bool,
    pub is_signed_out: bool,
    /// It runs a version that can't be renamed or signed out on its own.
    pub is_old: bool,
    pub is_online: bool,
    /// Its version, where it is and when it was last active.
    pub about: String,
    pub sessions: Vec<OpenSession>,
}

/// A session that is open on an install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSession {
    pub title: String,
    /// Its agent and what it is at.
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub id: String,
    pub label: String,
    pub about: String,
}

/// Another install of the account's with sessions open on it, which the sidebar
/// lists (`layout/other-devices-section.tsx`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OtherDevice {
    pub id: String,
    pub name: String,
    pub sessions: Vec<OtherSession>,
}

/// A session that runs on another install. It can only be opened there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OtherSession {
    pub id: String,
    pub title: String,
    pub tool: String,
    pub state: RowState,
    /// All that is known of it, in lines.
    pub hint: String,
    /// What a search looks in.
    pub found_by: String,
}

/// What can be done with an install, in its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Rename,
    SignOut,
    /// Takes one that is signed out off the list.
    Remove,
}

impl Desktop {
    pub fn actions(&self) -> Vec<Action> {
        let mut actions = Vec::new();
        let is_reached = !self.is_old && !self.is_signed_out;
        if is_reached {
            actions.push(Action::Rename);
        }
        if self.is_this || is_reached {
            actions.push(Action::SignOut);
        }
        if self.is_signed_out && !self.is_this {
            actions.push(Action::Remove);
        }
        actions
    }
}

/// Reads what `fleetify_desktop::account_devices::list` answers, at `now` in
/// Unix milliseconds. `Err` is the code of what went wrong.
pub fn read(answer: &Value, now: i64) -> Result<Devices, String> {
    accepted(answer)?;
    let Listed { desktops, browsers } =
        Listed::deserialize(&answer["data"]).map_err(|_| "unreadable".to_owned())?;
    let this = answer["currentDeviceId"].as_str();
    let mut desktops: Vec<_> = desktops
        .into_iter()
        .map(|desktop| desktop.shown(this, now))
        .collect();
    desktops.sort_by_key(|desktop| !desktop.is_this);
    let browsers = browsers.into_iter().map(|browser| Browser {
        about: about([
            browser.location.text(),
            Some(ago(&browser.updated_at, now)),
            None,
        ]),
        id: browser.id,
        label: browser.label,
    });
    Ok(Devices {
        desktops,
        browsers: browsers.collect(),
    })
}

/// The other installs that are online with sessions open, out of the same
/// answer. `None` when it says nothing of them, as without a connection: what
/// was known before still counts.
pub fn others(answer: &Value) -> Option<Vec<OtherDevice>> {
    match accepted(answer) {
        Ok(()) => {}
        // Nobody is signed in.
        Err(code) if matches!(&*code, "not_signed_in" | "unavailable" | "http_401") => {
            return Some(Vec::new());
        }
        Err(_) => return None,
    }
    let Listed { desktops, .. } = Listed::deserialize(&answer["data"]).ok()?;
    let this = answer["currentDeviceId"].as_str();
    let others = desktops.into_iter().filter(|desktop| {
        this != Some(&*desktop.device_id)
            && desktop.online
            && !desktop.signed_out
            && !desktop.sessions.is_empty()
    });
    Some(others.map(ListedDesktop::other).collect())
}

/// Those of `devices` that have a session which `search` finds, with only these.
pub fn found(devices: &[OtherDevice], search: &str) -> Vec<OtherDevice> {
    let search = search.trim().to_lowercase();
    let found = devices.iter().map(|device| OtherDevice {
        sessions: device
            .sessions
            .iter()
            .filter(|session| session.found_by.contains(&search))
            .cloned()
            .collect(),
        ..device.clone()
    });
    found.filter(|device| !device.sessions.is_empty()).collect()
}

/// Whether the account's server did what it was asked. `Err` as for [`read`].
pub fn accepted(answer: &Value) -> Result<(), String> {
    if answer["ok"] == true {
        return Ok(());
    }
    Err(answer["error"].as_str().unwrap_or_default().to_owned())
}

/// What to tell the user when a call failed with this code.
pub fn failure(code: &str) -> &'static str {
    match code {
        "network" => "Couldn't reach Fleetify. Check your connection and try again.",
        "not_signed_in" => "You're signed out.",
        "unavailable" => "Not available here.",
        _ => "That didn't work. Try again.",
    }
}

#[derive(Deserialize)]
struct Listed {
    desktops: Vec<ListedDesktop>,
    browsers: Vec<ListedBrowser>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedDesktop {
    id: String,
    device_id: String,
    name: Option<String>,
    platform: String,
    app_version: String,
    location: Location,
    last_active_at: String,
    signed_out: bool,
    online: bool,
    legacy: bool,
    sessions: Vec<ListedSession>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedSession {
    local_session_id: String,
    tool: String,
    session_title: Option<String>,
    project_path: Option<String>,
    status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedBrowser {
    id: String,
    label: String,
    location: Location,
    updated_at: String,
}

#[derive(Deserialize)]
struct Location {
    city: Option<String>,
    region: Option<String>,
    country: Option<String>,
}

impl Location {
    fn text(&self) -> Option<String> {
        let parts = [&self.city, &self.region, &self.country];
        let known: Vec<&str> = parts
            .into_iter()
            .filter_map(|part| part.as_deref().filter(|part| !part.is_empty()))
            .collect();
        (!known.is_empty()).then(|| known.join(", "))
    }
}

impl ListedSession {
    /// As the sidebar shows it, of the install called `device`.
    fn other(self, device: &str) -> OtherSession {
        let given = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
        let (title, folder) = (given(&self.session_title), given(&self.project_path));
        let (state, says) = match &*self.status {
            "running" => (RowState::Running, "running"),
            "starting" => (RowState::Starting, "running"),
            "waiting" => (RowState::Waiting, "waiting for you"),
            "error" => (RowState::Error, "stopped with an error"),
            _ => (RowState::Idle, "idle"),
        };
        let found_by = [title.as_deref(), folder.as_deref(), Some(&*self.tool)];
        let found_by: Vec<_> = found_by.into_iter().flatten().collect();
        let found_by = found_by.join("\n").to_lowercase();
        let title = title
            .or_else(|| {
                folder
                    .as_deref()
                    .map(|folder| folder_name(folder).to_owned())
            })
            .unwrap_or_else(|| "Untitled session".to_owned());
        let mut hint = vec![title.clone()];
        hint.extend(folder);
        let agent = match agent_name(&self.tool) {
            "" => "Custom",
            name => name,
        };
        hint.push(format!("{agent} · {says}"));
        hint.push(format!("Runs on {device}. Open it there to continue."));
        OtherSession {
            id: self.local_session_id,
            title,
            tool: self.tool,
            state,
            hint: hint.join("\n"),
            found_by,
        }
    }
}

impl ListedDesktop {
    /// What to call it: its name, or its system's.
    fn label(&self) -> String {
        let system = match &*self.platform {
            "darwin" => "macOS",
            "win32" => "Windows",
            "linux" => "Linux",
            _ => "Desktop",
        };
        let name = self.name.clone();
        name.unwrap_or_else(|| format!("Fleetify · {system}"))
    }

    fn other(self) -> OtherDevice {
        let name = self.label();
        let sessions = self.sessions.into_iter();
        OtherDevice {
            sessions: sessions.map(|session| session.other(&name)).collect(),
            id: self.id,
            name,
        }
    }

    fn shown(self, this: Option<&str>, now: i64) -> Desktop {
        let label = self.label();
        let active = if self.online {
            "now".to_owned()
        } else {
            ago(&self.last_active_at, now)
        };
        let version = (self.app_version != "unknown").then_some(self.app_version);
        let sessions = self.sessions.into_iter().map(|session| OpenSession {
            about: format!(
                "{} · {}",
                session.tool,
                if session.status == "running" {
                    "running"
                } else {
                    "waiting"
                }
            ),
            title: session
                .session_title
                .or(session.project_path)
                .unwrap_or_else(|| "Untitled session".to_owned()),
        });
        Desktop {
            label,
            name: self.name,
            is_this: this == Some(&*self.device_id),
            is_signed_out: self.signed_out,
            is_old: self.legacy,
            is_online: self.online,
            about: about([version, self.location.text(), Some(active)]),
            sessions: sessions.collect(),
            id: self.id,
        }
    }
}

fn about(parts: [Option<String>; 3]) -> String {
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    parts.join(" · ")
}

fn ago(at: &str, now: i64) -> String {
    let elapsed = clock::parse(at).map_or(0, |at| now - at);
    match clock::ago(elapsed) {
        now if now == "now" => "just now".to_owned(),
        ago => format!("{ago} ago"),
    }
}
