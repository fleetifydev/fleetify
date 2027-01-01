//! The REST calls.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::{json, Map, Value};

use crate::events::{Event, Lines};
use crate::protocol::{
    readable, Account, AccountInUse, AccountKind, Accounts, Activity, AgentAccount, AgentAccounts,
    AgentInside, AgentItem, AgentMemory, AgentMessage, AgentMode, AgentSignIn, AgentTemplate,
    Attachment, Attempted, CatalogCheck, CatalogPlugin, ClaudeFile, Cloned, ComposeFile,
    ConfigHost, ContainerFolder, Deleted, Dispatch, DockerContainer, DockerContainers, DockerImage,
    DockerImages, DockerStatus, ElsewhereQuestion, ElsewhereSwitch, ElsewhereSwitches, Features,
    FleetAnswer, FleetBatch, FleetPlan, FleetSnapshot, FolderEntry, FoundFile, FoundOllama,
    FoundProviders, GitDiff, GitState, KeptAgentMode, KeptConversation, KeyCheck, KeyChecks,
    LibraryDraft, LibraryItem, ListedModels, McpBundle, McpProbe, McpServer, Message, Metrics,
    NewAccount, NewPlace, NewSession, NextRound, OldServer, OldServersTaken, OllamaModel,
    OllamaModels, Persona, PluginBackup, PluginChange, PluginCommand, PluginConflict, PluginDetail,
    PluginDone, PluginInstall, PluginOrder, PluginSecret, PluginSecrets, PluginShown, PluginSource,
    Probe, ProjectNote, RemoteBranches, RoutingModels, RoutingSummary, Rules, SavedPrompt,
    ScannedAgent, Server, ServerFolder, ServerInUse, ServerPlace, ServerRemoved, ServerSetup,
    ServerStands, ServerState, ServerTest, Session, SessionChange, SessionDetail, SideAnswered,
    SideEvent, SpawnDraft, Stopped, Switched, TaskOutput, TestAnswer, TextHit, ToAttach,
    TokenCheck, UserMemory,
};
use crate::transport::{Body, ByteStream, Method, Request, Transport, TransportError};

/// What a path's part keeps as it is: RFC 3986's unreserved characters.
const PATH_PART: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// The switches for the sessions that are open in other apps.
const ELSEWHERE: &str = "/api/cli-sessions/settings";
const FLEET_SEES: &str = "/api/cli-sessions/fleet-aware";
const SERVERS: &str = "/api/remote/connections";
const MCP_SERVERS: &str = "/api/mcp/servers";
const USER_MEMORY: &str = "/api/user/memory";
const LIBRARY: &str = "/api/library/items";
const PLUGINS: &str = "/api/plugins";
const PLUGIN_SOURCES: &str = "/api/marketplace/sources";
const CATALOG: &str = "/api/marketplace/plugins";

/// Why a call didn't give its answer.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    /// The backend refused the access token, and a new one too.
    #[error("the backend refused the sign-in")]
    Unauthorized,
    /// The backend refused the call, and said why.
    #[error("the backend answered {status}: {message}")]
    Refused { status: u16, message: String },
    /// The backend tried, and says why it didn't work out.
    #[error("{0}")]
    Failed(String),
    /// The answer isn't what the route promises.
    #[error("the backend's answer can't be read: {0}")]
    Unreadable(#[from] serde_json::Error),
}

/// The backend's routes, over a [`Transport`]. Cheap to clone.
#[derive(Clone)]
pub struct Client {
    transport: Arc<dyn Transport>,
}

impl Client {
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Self { transport }
    }

    /// The transport the calls go over, for `live::connect`.
    pub fn transport(&self) -> Arc<dyn Transport> {
        self.transport.clone()
    }

    /// The user's sessions, pinned ones first, then by group and place.
    pub async fn sessions(&self, include_archived: bool) -> Result<Vec<Session>, ClientError> {
        let query = vec![("include_archived", include_archived.to_string())];
        self.call(Method::Get, "/api/sessions".into(), query, None)
            .await
    }

    /// Creates a session. No agent starts until something is sent to it. The
    /// answer waits for its worktree, which a big repository takes minutes for.
    pub async fn create_session(&self, session: &NewSession) -> Result<Session, ClientError> {
        let body = serde_json::to_value(session)?;
        self.call_slowly("/api/sessions".into(), Some(body)).await
    }

    /// Makes the agent that a card of Fleet's asked about. It starts with its
    /// first task.
    pub async fn spawn_session(&self, draft: &SpawnDraft) -> Result<Session, ClientError> {
        let body = serde_json::to_value(draft)?;
        self.call_slowly("/api/sessions/spawn".into(), Some(body))
            .await
    }

    /// Clones the repository at `url` to this computer, or brings the clone up
    /// to date. `branch` is checked out in it.
    pub async fn clone_repository(
        &self,
        url: &str,
        branch: Option<&str>,
    ) -> Result<Cloned, ClientError> {
        let mut body = json!({ "url": url });
        if let Some(branch) = branch {
            body["branch"] = branch.into();
        }
        self.call_slowly("/api/git/clone".into(), Some(body)).await
    }

    /// The branches of the repository at `url`. Nothing is cloned.
    pub async fn remote_branches(&self, url: &str) -> Result<RemoteBranches, ClientError> {
        let body = json!({ "url": url });
        self.call(Method::Post, "/api/git/branches".into(), vec![], Some(body))
            .await
    }

    /// Whether the repository at `url` can be read. The error says why not.
    pub async fn check_repository(&self, url: &str) -> Result<(), ClientError> {
        let body = json!({ "url": url });
        self.call(Method::Post, "/api/git/check".into(), vec![], Some(body))
            .await
            .map(done)
    }

    /// The conversations that Claude Code's own command line kept, newest
    /// first: those of `folder`, or of every folder.
    pub async fn kept_conversations(
        &self,
        folder: Option<&str>,
    ) -> Result<Vec<KeptConversation>, ClientError> {
        let query = folder.map(|folder| ("path", folder.to_owned()));
        let query = query.into_iter().collect();
        let rows: Value = self
            .call(Method::Get, "/api/claude-sessions".into(), query, None)
            .await?;
        Ok(readable(rows)?)
    }

    /// Changes `session_id`, and gives it as it is now.
    pub async fn update_session(
        &self,
        session_id: &str,
        change: &SessionChange,
    ) -> Result<Session, ClientError> {
        let body = serde_json::to_value(change)?;
        let path = session_path(session_id);
        self.call(Method::Patch, path, vec![], Some(body)).await
    }

    /// Has `session_id` work in `place` from its next message on, and gives it
    /// as it is now.
    pub async fn move_session(
        &self,
        session_id: &str,
        place: &NewPlace,
    ) -> Result<Session, ClientError> {
        let body = serde_json::to_value(place)?;
        let path = session_path(session_id);
        self.call(Method::Patch, path, vec![], Some(body)).await
    }

    /// How much `session_id` may spend, in dollars. `None` for as much as it
    /// takes.
    pub async fn set_budget(
        &self,
        session_id: &str,
        limit: Option<f64>,
    ) -> Result<(), ClientError> {
        let path = format!("{}/budget", session_path(session_id));
        let body = json!({ "budget_limit": limit });
        self.call(Method::Patch, path, vec![], Some(body))
            .await
            .map(done)
    }

    /// Makes a session with a copy of `session_id`'s messages.
    pub async fn fork_session(&self, session_id: &str) -> Result<Session, ClientError> {
        self.act_on(session_id, "fork").await
    }

    /// Ends `session_id`'s turn and its agent's process, for a new one with
    /// the next message.
    pub async fn restart_session(&self, session_id: &str) -> Result<(), ClientError> {
        self.act_on(session_id, "restart").await.map(done)
    }

    /// As [`restart_session`](Self::restart_session), and its agent starts a
    /// new conversation. The messages stay.
    pub async fn reset_session(&self, session_id: &str) -> Result<(), ClientError> {
        self.act_on(session_id, "reset").await.map(done)
    }

    /// Gives `session_id` a new worktree and branch, off `base`, for what comes
    /// after a pull request that was merged. The worktree it had goes, **with
    /// what is uncommitted there**, and so does that one's branch here.
    pub async fn start_next_round(
        &self,
        session_id: &str,
        base: &str,
    ) -> Result<NextRound, ClientError> {
        let path = format!("{}/worktree/next-round", session_path(session_id));
        let body = json!({ "base": base });
        self.call(Method::Post, path, vec![], Some(body)).await
    }

    /// Stops `session_id` and takes it off the list. It is kept.
    pub async fn archive_session(&self, session_id: &str) -> Result<(), ClientError> {
        self.act_on(session_id, "archive").await.map(done)
    }

    /// Removes `session_id` for good: its messages, and the worktree the app
    /// made for it, with what is uncommitted there.
    pub async fn delete_session(&self, session_id: &str) -> Result<(), ClientError> {
        let path = session_path(session_id);
        self.call(Method::Delete, path, vec![], None)
            .await
            .map(done)
    }

    async fn act_on<T: DeserializeOwned>(
        &self,
        session_id: &str,
        what: &str,
    ) -> Result<T, ClientError> {
        let path = format!("{}/{what}", session_path(session_id));
        self.call(Method::Post, path, vec![], None).await
    }

    /// The newest messages of `session_id`, oldest first: at most `limit`
    /// (the backend gives 1 to 200), written before `before` when given, a
    /// message's [`timestamp`](Message::timestamp).
    pub async fn messages(
        &self,
        session_id: &str,
        limit: u32,
        before: Option<&str>,
    ) -> Result<Vec<Message>, ClientError> {
        let mut query = vec![("limit", limit.to_string())];
        query.extend(before.map(|at| ("before", at.to_owned())));
        let path = format!("{}/messages", session_path(session_id));
        self.call(Method::Get, path, query, None).await
    }

    /// What `session_id`'s agent itself kept of its conversation, oldest
    /// first, for a session the backend stored no messages of.
    /// Rows that can't be read are left out.
    pub async fn agent_history(&self, session_id: &str) -> Result<Vec<AgentMessage>, ClientError> {
        let path = format!("{}/claude-history", session_path(session_id));
        let rows: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(readable(rows)?)
    }

    /// Empties `session_id`'s conversation. Its agent starts a new one with
    /// the next message.
    pub async fn clear_messages(&self, session_id: &str) -> Result<(), ClientError> {
        let path = format!("{}/messages", session_path(session_id));
        self.call(Method::Delete, path, vec![], None)
            .await
            .map(done)
    }

    /// Which optional features the backend carries.
    pub async fn features(&self) -> Result<Features, ClientError> {
        let path = "/api/features".to_owned();
        self.call(Method::Get, path, vec![], None).await
    }

    /// The agents to start from. Those that can't be read are left out.
    pub async fn agent_templates(&self) -> Result<Vec<AgentTemplate>, ClientError> {
        let path = "/api/runtime/templates".to_owned();
        let rows: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(readable(rows)?)
    }

    /// The ready-made agents of the backend's own, likewise. None for one that
    /// has no such.
    pub async fn personas(&self) -> Result<Vec<Persona>, ClientError> {
        let path = "/api/personas".to_owned();
        let rows: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(readable(rows)?)
    }

    /// What the account has used.
    pub async fn usage(&self) -> Result<Value, ClientError> {
        let path = "/api/sessions/stats/overview".to_owned();
        self.call(Method::Get, path, vec![], None).await
    }

    /// What `session_id` has used, under its ID.
    pub async fn usage_of(&self, session_id: &str) -> Result<Value, ClientError> {
        let query = vec![("ids", session_id.to_owned())];
        let path = "/api/sessions/stats/bulk".to_owned();
        self.call(Method::Get, path, query, None).await
    }

    /// How the sessions performed over `since` (`24h`, `7d`), and how the turns
    /// that run get on.
    pub async fn metrics(&self, since: &str) -> Result<Metrics, ClientError> {
        let query = vec![("since", since.to_owned())];
        let path = "/api/metrics".to_owned();
        self.call(Method::Get, path, query, None).await
    }

    /// What `session_id` has used and done so far.
    pub async fn session_detail(&self, session_id: &str) -> Result<SessionDetail, ClientError> {
        let path = format!("{}/detail", session_path(session_id));
        self.call(Method::Get, path, vec![], None).await
    }

    /// What `session_id` did last, newest first: at most `limit`. What can't
    /// be read is left out.
    pub async fn activity(
        &self,
        session_id: &str,
        limit: u32,
    ) -> Result<Vec<Activity>, ClientError> {
        let path = format!("{}/activity", session_path(session_id));
        let query = vec![("limit", limit.to_string())];
        let rows: Value = self.call(Method::Get, path, query, None).await?;
        Ok(readable(rows)?)
    }

    /// Which router is on, and what it picked in the last 24 hours.
    pub async fn routing_summary(&self) -> Result<RoutingSummary, ClientError> {
        let path = "/api/routing/summary".to_owned();
        self.call(Method::Get, path, vec![], None).await
    }

    /// What Fleet keeps about the user: at most `limit`.
    pub async fn user_memory(&self, limit: u32) -> Result<Vec<UserMemory>, ClientError> {
        let query = vec![("limit", limit.to_string())];
        let rows: Value = self
            .call(Method::Get, USER_MEMORY.into(), query, None)
            .await?;
        Ok(readable(rows)?)
    }

    /// Has Fleet keep a fact about the user.
    pub async fn add_user_memory(
        &self,
        title: &str,
        content: &str,
    ) -> Result<UserMemory, ClientError> {
        let body = json!({
            "title": title, "content": content, "kind": "fact", "importance": 4,
        });
        self.call(Method::Post, USER_MEMORY.into(), vec![], Some(body))
            .await
    }

    /// Corrects what Fleet keeps as `id`.
    pub async fn correct_user_memory(
        &self,
        id: &str,
        content: &str,
    ) -> Result<UserMemory, ClientError> {
        let body = json!({ "content": content });
        self.call(Method::Patch, user_memory_path(id), vec![], Some(body))
            .await
    }

    /// Has Fleet forget what it keeps as `id`.
    pub async fn forget_user_memory(&self, id: &str) -> Result<(), ClientError> {
        self.call(Method::Delete, user_memory_path(id), vec![], None)
            .await
            .map(done)
    }

    /// The notes that are kept for the project of a session.
    pub async fn project_notes(&self, session_id: &str) -> Result<Vec<ProjectNote>, ClientError> {
        let path = format!("{}/memory", session_path(session_id));
        self.call(Method::Get, path, vec![], None).await
    }

    pub async fn add_project_note(
        &self,
        session_id: &str,
        title: &str,
        content: &str,
    ) -> Result<ProjectNote, ClientError> {
        let path = format!("{}/memory", session_path(session_id));
        let body = json!({ "title": title, "content": content });
        self.call(Method::Post, path, vec![], Some(body)).await
    }

    pub async fn change_project_note(
        &self,
        session_id: &str,
        note_id: &str,
        title: &str,
        content: &str,
    ) -> Result<ProjectNote, ClientError> {
        let path = project_note_path(session_id, note_id);
        let body = json!({ "title": title, "content": content });
        self.call(Method::Patch, path, vec![], Some(body)).await
    }

    pub async fn delete_project_note(
        &self,
        session_id: &str,
        note_id: &str,
    ) -> Result<(), ClientError> {
        let path = project_note_path(session_id, note_id);
        self.call(Method::Delete, path, vec![], None)
            .await
            .map(done)
    }

    /// What the agent of a session finds in its folders: its `skills`, `hooks` or
    /// `commands`.
    pub async fn agent_items(
        &self,
        session_id: &str,
        what: &str,
    ) -> Result<Vec<AgentItem>, ClientError> {
        #[derive(serde::Deserialize)]
        struct Found {
            #[serde(deserialize_with = "readable")]
            items: Vec<AgentItem>,
        }
        let path = format!("{}/{what}", session_path(session_id));
        let found: Found = self.call(Method::Get, path, vec![], None).await?;
        Ok(found.items)
    }

    /// The CLAUDE.md files on this computer that the agent of a session reads.
    pub async fn memory_files(&self, session_id: &str) -> Result<Vec<ClaudeFile>, ClientError> {
        #[derive(serde::Deserialize)]
        struct Found {
            files: Vec<ClaudeFile>,
        }
        let path = format!("{}/memory-files", session_path(session_id));
        let found: Found = self.call(Method::Get, path, vec![], None).await?;
        Ok(found.files)
    }

    /// The rules that the user gave this one session. Empty without any.
    pub async fn session_rules(&self, session_id: &str) -> Result<String, ClientError> {
        let path = format!("{}/rules", session_path(session_id));
        let answer: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(answer["rules"].as_str().unwrap_or_default().to_owned())
    }

    /// Gives the session these rules in place of those it had, and gives back
    /// what it has now.
    pub async fn set_session_rules(
        &self,
        session_id: &str,
        rules: &str,
    ) -> Result<String, ClientError> {
        let path = format!("{}/rules", session_path(session_id));
        let body = json!({ "rules": rules });
        let answer: Value = self.call(Method::Put, path, vec![], Some(body)).await?;
        Ok(answer["rules"].as_str().unwrap_or_default().to_owned())
    }

    /// The prompts that can be sent, the user's own first.
    pub async fn saved_prompts(&self) -> Result<Vec<SavedPrompt>, ClientError> {
        self.call(Method::Get, "/api/prompts".to_owned(), vec![], None)
            .await
    }

    /// What the agent of a session remembers by itself, and what it is told.
    pub async fn agent_memory(&self, session_id: &str) -> Result<AgentMemory, ClientError> {
        let path = format!("{}/agent-memory", session_path(session_id));
        self.call(Method::Get, path, vec![], None).await
    }

    /// All of one of those files.
    pub async fn read_agent_memory(
        &self,
        session_id: &str,
        file: &str,
    ) -> Result<String, ClientError> {
        #[derive(serde::Deserialize)]
        struct Read {
            content: String,
        }
        let query = vec![("path", file.to_owned())];
        let path = agent_memory_file(session_id);
        let read: Read = self.call(Method::Get, path, query, None).await?;
        Ok(read.content)
    }

    pub async fn save_agent_memory(
        &self,
        session_id: &str,
        file: &str,
        content: &str,
    ) -> Result<(), ClientError> {
        let body = json!({ "path": file, "content": content });
        let path = agent_memory_file(session_id);
        self.call(Method::Put, path, vec![], Some(body))
            .await
            .map(done)
    }

    /// Deletes one of the agent's own notes.
    pub async fn delete_agent_memory(
        &self,
        session_id: &str,
        file: &str,
    ) -> Result<(), ClientError> {
        let query = vec![("path", file.to_owned())];
        let path = agent_memory_file(session_id);
        self.call(Method::Delete, path, query, None).await.map(done)
    }

    /// The branch that `folder` is on, or nothing outside of git. With a
    /// `session` the folder is on its server.
    pub async fn git_branch(
        &self,
        folder: &str,
        session: Option<&str>,
    ) -> Result<Option<String>, ClientError> {
        Ok(self.git_state(folder, session).await?.branch)
    }

    /// What git says of `folder`. With a `session` the folder is on its server.
    pub async fn git_state(
        &self,
        folder: &str,
        session: Option<&str>,
    ) -> Result<GitState, ClientError> {
        let state = self.look("/api/fs/git", in_folder(folder, session));
        Ok(serde_json::from_value(Value::Object(state.await?))?)
    }

    /// What is in `folder`, in no order. One that can't be read has nothing in
    /// it.
    pub async fn list_folder(
        &self,
        folder: &str,
        session: Option<&str>,
    ) -> Result<Vec<FolderEntry>, ClientError> {
        let query = in_folder(folder, session);
        self.call(Method::Get, "/api/fs/dir".into(), query, None)
            .await
    }

    /// The lines of the files under `root` that have `text`, at most `limit`.
    /// Only a git repository is searched.
    pub async fn find_text(
        &self,
        root: &str,
        text: &str,
        limit: u32,
        session: Option<&str>,
    ) -> Result<Vec<TextHit>, ClientError> {
        let mut query = vec![
            ("root", root.to_owned()),
            ("q", text.to_owned()),
            ("limit", limit.to_string()),
        ];
        query.extend(session.map(|session| ("session", session.to_owned())));
        self.call(Method::Get, "/api/fs/grep".into(), query, None)
            .await
    }

    /// Writes a text file, which is on the server of the `session` if there is
    /// one.
    pub async fn save_file(
        &self,
        file: &str,
        text: &str,
        session: Option<&str>,
    ) -> Result<(), ClientError> {
        let mut body = json!({ "path": file, "content": text });
        if let Some(session) = session {
            body["session"] = session.into();
        }
        self.act_on_files(Method::Put, "/api/fs/file", body).await
    }

    /// Makes an empty file, or a folder, in a folder of the `session`. What is
    /// there already stays.
    pub async fn create_entry(
        &self,
        path: &str,
        is_folder: bool,
        session: &str,
    ) -> Result<(), ClientError> {
        let body = json!({ "path": path, "is_dir": is_folder, "session": session });
        self.act_on_files(Method::Post, "/api/fs/create", body)
            .await
    }

    pub async fn rename_entry(
        &self,
        from: &str,
        to: &str,
        session: &str,
    ) -> Result<(), ClientError> {
        let body = json!({ "from": from, "to": to, "session": session });
        self.act_on_files(Method::Post, "/api/fs/rename", body)
            .await
    }

    /// Deletes a file, or a folder with all that is in it, for good.
    pub async fn delete_entry(&self, path: &str, session: &str) -> Result<(), ClientError> {
        let body = json!({ "path": path, "session": session });
        self.act_on_files(Method::Delete, "/api/fs/delete", body)
            .await
    }

    /// The answer says itself whether it worked.
    async fn act_on_files(
        &self,
        method: Method,
        path: &str,
        body: Value,
    ) -> Result<(), ClientError> {
        let answer: Value = self
            .call(method, path.to_owned(), vec![], Some(body))
            .await?;
        if answer["ok"] == true {
            return Ok(());
        }
        let why = answer["error"].as_str().filter(|why| !why.is_empty());
        let why = why.unwrap_or("That didn't work.");
        Err(ClientError::Failed(why.to_owned()))
    }

    /// What `folder` has changed: against what is committed for the scope
    /// `working`, against the branch it came from for `branch`, and what there is
    /// of the two without one.
    pub async fn git_diff(
        &self,
        folder: &str,
        scope: Option<&str>,
        session: Option<&str>,
    ) -> Result<GitDiff, ClientError> {
        let mut query = in_folder(folder, session);
        query.extend(scope.map(|scope| ("scope", scope.to_owned())));
        let diff = self.look("/api/fs/git/diff", query).await?;
        Ok(serde_json::from_value(Value::Object(diff))?)
    }

    /// All of a text file, which is on the server of the `session` if there is
    /// one.
    pub async fn read_file(
        &self,
        file: &str,
        session: Option<&str>,
    ) -> Result<String, ClientError> {
        let read = self.look("/api/fs/file", in_folder(file, session)).await?;
        let content = read.get("content").and_then(Value::as_str);
        content
            .map(str::to_owned)
            .ok_or_else(|| ClientError::Failed("Failed".to_owned()))
    }

    /// Asks a route of the files, which says in its answer what didn't work.
    async fn look(
        &self,
        path: &str,
        query: Vec<(&'static str, String)>,
    ) -> Result<Map<String, Value>, ClientError> {
        let answer = self.call(Method::Get, path.to_owned(), query, None).await?;
        match answer {
            Value::Object(answer) => match answer.get("error").and_then(Value::as_str) {
                Some(error) => Err(ClientError::Failed(error.to_owned())),
                None => Ok(answer),
            },
            _ => Ok(Map::new()),
        }
    }

    /// The end of what a command wrote into `file` that an agent left running, or
    /// `None` once that is gone.
    pub async fn task_output(&self, file: &str) -> Result<Option<TaskOutput>, ClientError> {
        let query = vec![("path", file.to_owned())];
        self.call(Method::Get, "/api/fs/task-output".into(), query, None)
            .await
    }

    /// Those of these `ports` that something of this computer answers at.
    pub async fn open_ports(&self, ports: &[u16]) -> Result<Vec<u16>, ClientError> {
        let ports: Vec<_> = ports.iter().map(u16::to_string).collect();
        let query = vec![("ports", ports.join(","))];
        self.call(Method::Get, "/api/net/ports".into(), query, None)
            .await
    }

    /// Asks the agent of a session about it, beside its chat: nothing is added
    /// to that, and a turn goes on. `earlier` was asked before, oldest first.
    pub async fn ask_aside(
        &self,
        session_id: &str,
        question: &str,
        earlier: &[SideAnswered],
    ) -> Result<SideAnswer, ClientError> {
        let request = Request {
            method: Method::Post,
            path: format!("{}/side-question", session_path(session_id)),
            query: vec![],
            body: Some(Body::Json(
                json!({ "question": question, "earlier": earlier }),
            )),
            is_slow: false,
        };
        let mut answer = self.transport.open_answer(request.clone()).await?;
        if answer.status == 401 && self.transport.renew_access().await {
            answer = self.transport.open_answer(request).await?;
        }
        match answer.status {
            200..=299 => Ok(SideAnswer {
                body: answer.body,
                lines: Lines::default(),
                heard: VecDeque::new(),
            }),
            401 => Err(ClientError::Unauthorized),
            status => {
                let mut said = Vec::new();
                while let Some(more) = answer.body.next().await {
                    said.extend(more?);
                }
                let message = String::from_utf8_lossy(&said).into_owned();
                Err(ClientError::Refused { status, message })
            }
        }
    }

    /// Asks Fleet about the sessions in `snapshot`. It does nothing but
    /// answer, once its model has: the call takes as long as that does.
    pub async fn ask_fleet(
        &self,
        question: &str,
        snapshot: &FleetSnapshot,
    ) -> Result<String, ClientError> {
        let body = json!({
            "session_id": "", "question": question, "fleet_context": snapshot,
        });
        let answer: FleetAnswer = self
            .call_slowly("/api/fleet/chat".into(), Some(body))
            .await?;
        Ok(answer.text)
    }

    /// Asks Fleet which agents could do what for `goal`. Nothing is given out
    /// yet. The call takes as long as its model does.
    pub async fn plan_fleet(&self, goal: &str) -> Result<FleetPlan, ClientError> {
        let body = json!({ "goal": goal });
        self.call_slowly("/api/fleet/plan".into(), Some(body)).await
    }

    /// Gives out `dispatches`, which are to reach `goal`. Unless the user has
    /// `approved` them, the backend holds them to what Fleet's own agent may do.
    pub async fn delegate_fleet(
        &self,
        dispatches: &[Dispatch],
        goal: &str,
        approved: bool,
    ) -> Result<FleetBatch, ClientError> {
        let body = json!({ "dispatches": dispatches, "approved": approved, "goal": goal });
        self.call_slowly("/api/fleet/delegate".into(), Some(body))
            .await
    }

    /// How far the agents of `batch_id` are.
    pub async fn fleet_batch(&self, batch_id: &str) -> Result<FleetBatch, ClientError> {
        let id = utf8_percent_encode(batch_id, PATH_PART);
        let path = format!("/api/fleet/delegate/{id}");
        self.call(Method::Get, path, vec![], None).await
    }

    /// The servers attached to `session_id`.
    pub async fn attached_servers(&self, session_id: &str) -> Result<Vec<Attachment>, ClientError> {
        let path = format!("{}/remote-attachments", session_path(session_id));
        self.call(Method::Get, path, vec![], None).await
    }

    /// Has `session_id`'s agent use the tools of `servers`, and of no others,
    /// from its next message on.
    pub async fn attach_servers(
        &self,
        session_id: &str,
        servers: &[ToAttach],
    ) -> Result<Vec<Attachment>, ClientError> {
        let path = format!("{}/remote-attachments", session_path(session_id));
        let body = serde_json::to_value(servers)?;
        self.call(Method::Put, path, vec![], Some(body)).await
    }

    /// Keeps a note in the memory of `session_id`'s project.
    pub async fn remember(
        &self,
        session_id: &str,
        title: &str,
        content: &str,
    ) -> Result<(), ClientError> {
        let path = format!("{}/memory", session_path(session_id));
        let body = json!({ "title": title, "content": content, "kind": "note" });
        self.call(Method::Post, path, vec![], Some(body))
            .await
            .map(done)
    }

    /// Stops `session_id`: ends its turn and its agent's process.
    /// `command_id` makes the call safe to repeat for a session another
    /// backend runs.
    pub async fn stop(
        &self,
        session_id: &str,
        command_id: Option<&str>,
    ) -> Result<Stopped, ClientError> {
        let query = command_id.map(|id| ("command_id", id.to_owned()));
        let path = format!("{}/stop", session_path(session_id));
        self.call(Method::Post, path, query.into_iter().collect(), None)
            .await
    }

    /// The models `agent` lists, in the folder `cwd` when given. `cached`
    /// takes what it said before and doesn't start it.
    pub async fn agent_models(
        &self,
        agent: &str,
        cwd: &str,
        cached: bool,
    ) -> Result<ListedModels, ClientError> {
        let agent = utf8_percent_encode(agent, PATH_PART);
        let path = format!("/api/agents/{agent}/models");
        let mut query = Vec::new();
        if !cwd.is_empty() {
            query.push(("cwd", cwd.to_owned()));
        }
        if cached {
            query.push(("cached", "1".to_owned()));
        }
        self.call(Method::Get, path, query, None).await
    }

    /// The models the provider `id` lists. `cached` as for
    /// [`agent_models`](Self::agent_models).
    pub async fn provider_models(
        &self,
        id: &str,
        cached: bool,
    ) -> Result<ListedModels, ClientError> {
        let id = utf8_percent_encode(id, PATH_PART);
        let path = format!("/api/providers/{id}/models");
        let query = cached.then(|| ("cached", "1".to_owned()));
        self.call(Method::Get, path, query.into_iter().collect(), None)
            .await
    }

    /// Has the backend look whether the shared model catalogue has changed.
    pub async fn check_catalog(&self) -> Result<CatalogCheck, ClientError> {
        let path = "/api/providers/catalog/revalidate".to_owned();
        self.call(Method::Post, path, vec![], None).await
    }

    /// The files and folders under `root` that fit `query`, at most `limit`.
    /// `session` names the session whose server `root` is on, for one that
    /// runs on a server.
    pub async fn find_files(
        &self,
        root: &str,
        query: &str,
        limit: u32,
        session: Option<&str>,
    ) -> Result<Vec<FoundFile>, ClientError> {
        let mut asked = vec![
            ("root", root.to_owned()),
            ("q", query.to_owned()),
            ("limit", limit.to_string()),
        ];
        asked.extend(session.map(|id| ("session", id.to_owned())));
        self.call(Method::Get, "/api/fs/search".into(), asked, None)
            .await
    }

    /// The slash commands that plugins add to `session_id`, which `tool`
    /// runs in `folder`.
    pub async fn plugin_commands(
        &self,
        session_id: &str,
        folder: &str,
        tool: &str,
    ) -> Result<Vec<PluginCommand>, ClientError> {
        let mut query = vec![("session_id", session_id.to_owned())];
        for (name, value) in [("project_path", folder), ("tool", tool)] {
            if !value.is_empty() {
                query.push((name, value.to_owned()));
            }
        }
        let path = "/api/runtime/commands".to_owned();
        let rows: Value = self.call(Method::Get, path, query, None).await?;
        Ok(readable(rows)?)
    }

    /// Whether the sessions that are open in other apps show in Fleet.
    pub async fn shows_elsewhere(&self) -> Result<bool, ClientError> {
        self.switch(ELSEWHERE, None).await
    }

    /// Shows them, or no longer. Answers what holds now, as the switches below.
    pub async fn show_elsewhere(&self, on: bool) -> Result<bool, ClientError> {
        self.switch(ELSEWHERE, Some(on)).await
    }

    /// Whether the user is still to be asked if the sessions in other apps
    /// should show, and how many are open there.
    pub async fn asks_about_elsewhere(&self) -> Result<ElsewhereQuestion, ClientError> {
        let path = "/api/cli-sessions/first-run".to_owned();
        self.call(Method::Get, path, vec![], None).await
    }

    /// Whether Fleet may read what the sessions in other apps are at.
    pub async fn fleet_sees_elsewhere(&self) -> Result<bool, ClientError> {
        self.switch(FLEET_SEES, None).await
    }

    pub async fn let_fleet_see_elsewhere(&self, on: bool) -> Result<bool, ClientError> {
        self.switch(FLEET_SEES, Some(on)).await
    }

    /// The agents whose sessions in other apps the backend finds, in the order
    /// the settings list them.
    pub async fn elsewhere_switches(&self) -> Result<Vec<ElsewhereSwitch>, ClientError> {
        let path = "/api/cli-sessions/providers".to_owned();
        let switches: ElsewhereSwitches = self.call(Method::Get, path, vec![], None).await?;
        Ok(switches.providers)
    }

    /// Shows the sessions of the agent `id` that are open in other apps, or no
    /// longer.
    pub async fn show_elsewhere_of(
        &self,
        id: &str,
        on: bool,
    ) -> Result<ElsewhereSwitch, ClientError> {
        let id = utf8_percent_encode(id, PATH_PART);
        let path = format!("/api/cli-sessions/providers/{id}");
        let body = json!({ "enabled": on });
        self.call(Method::Put, path, vec![], Some(body)).await
    }

    /// Fleet's rules, the text of `FLEET.md`. Empty when there are none, and
    /// `None` when the file is there but the backend can't read it.
    pub async fn fleet_rules(&self) -> Result<Option<String>, ClientError> {
        let path = "/api/fleet/rules".to_owned();
        let rules: Rules = self.call(Method::Get, path, vec![], None).await?;
        Ok((!rules.unreadable).then_some(rules.content))
    }

    /// Saves them, and answers what was saved.
    pub async fn set_fleet_rules(&self, content: &str) -> Result<String, ClientError> {
        let path = "/api/fleet/rules".to_owned();
        let body = json!({ "content": content });
        let rules: Rules = self.call(Method::Put, path, vec![], Some(body)).await?;
        Ok(rules.content)
    }

    /// How the agents run that Fleet starts.
    pub async fn agent_mode(&self) -> Result<AgentMode, ClientError> {
        let path = "/api/fleet/agent-mode".to_owned();
        let kept: KeptAgentMode = self.call(Method::Get, path, vec![], None).await?;
        Ok(kept.mode)
    }

    pub async fn set_agent_mode(&self, mode: AgentMode) -> Result<(), ClientError> {
        let path = "/api/fleet/agent-mode".to_owned();
        let body = json!({ "mode": mode });
        let _: KeptAgentMode = self.call(Method::Put, path, vec![], Some(body)).await?;
        Ok(())
    }

    /// How each provider answers with its saved key.
    pub async fn check_keys(&self) -> Result<HashMap<String, KeyCheck>, ClientError> {
        let path = "/api/providers/health".to_owned();
        let checks: KeyChecks = self.call(Method::Get, path, vec![], None).await?;
        Ok(checks.providers)
    }

    /// What there is of the agents on this computer, by their IDs. The backend
    /// answers what it found a moment ago, unless `anew`.
    pub async fn scan_agents(
        &self,
        anew: bool,
    ) -> Result<HashMap<String, ScannedAgent>, ClientError> {
        let path = "/api/agents/scan".to_owned();
        let found: HashMap<String, Value> =
            self.call(Method::Get, path, refreshed(anew), None).await?;
        let read = found.into_iter().filter_map(|(id, agent)| {
            let agent = serde_json::from_value(agent).ok()?;
            Some((id, agent))
        });
        Ok(read.collect())
    }

    /// The Ollama of this computer. `anew` as for
    /// [`scan_agents`](Self::scan_agents).
    pub async fn find_ollama(&self, anew: bool) -> Result<FoundOllama, ClientError> {
        let found = self.find_providers(anew).await?;
        Ok(found.ollama)
    }

    /// The Ollama of this computer, and the keys in the environment. `anew` as
    /// for [`scan_agents`](Self::scan_agents).
    pub async fn find_providers(&self, anew: bool) -> Result<FoundProviders, ClientError> {
        let path = "/api/providers/scan".to_owned();
        self.call(Method::Get, path, refreshed(anew), None).await
    }

    /// Has `agent` list its models anew, for which it has to be signed in. The
    /// scans know better afterwards whether it is.
    pub async fn try_agent(&self, agent: &str) -> Result<(), ClientError> {
        let agent = utf8_percent_encode(agent, PATH_PART);
        let path = format!("/api/agents/{agent}/models");
        self.call(Method::Get, path, refreshed(true), None)
            .await
            .map(done)
    }

    /// Whether `agent` is signed in to `account`, or to its own login.
    pub async fn agent_sign_in(
        &self,
        agent: &str,
        account: Option<&str>,
    ) -> Result<AgentSignIn, ClientError> {
        let agent = utf8_percent_encode(agent, PATH_PART);
        let path = format!("/api/agents/{agent}/auth");
        let query = account.map(|id| ("account_id", id.to_owned()));
        self.call(Method::Get, path, query.into_iter().collect(), None)
            .await
    }

    /// The accounts of the agent or provider `id`, its own login first.
    pub async fn accounts(&self, id: &str) -> Result<Vec<Account>, ClientError> {
        let path = accounts_path(id);
        let accounts: Accounts = self.call(Method::Get, path, vec![], None).await?;
        Ok(accounts.accounts)
    }

    /// Every account of the agents that can say how they are paid for. Each is
    /// asked, which can take some seconds.
    pub async fn agent_accounts(&self) -> Result<Vec<AgentAccount>, ClientError> {
        let path = "/api/usage/accounts".to_owned();
        let accounts: AgentAccounts = self.call(Method::Get, path, vec![], None).await?;
        Ok(accounts.accounts)
    }

    /// Adds an account named `label`. Its login or key is still to come.
    pub async fn add_account(
        &self,
        id: &str,
        label: &str,
        kind: AccountKind,
    ) -> Result<Account, ClientError> {
        let body = json!({ "label": label, "kind": kind });
        let path = accounts_path(id);
        let added: NewAccount = self.call(Method::Post, path, vec![], Some(body)).await?;
        Ok(added.account)
    }

    /// Has the new sessions of `id` run on `account`.
    pub async fn set_main_account(&self, id: &str, account: &str) -> Result<(), ClientError> {
        let path = format!("{}/default", account_path(id, account));
        self.call(Method::Post, path, vec![], None).await.map(done)
    }

    /// Deletes `account`. One that sessions still use stays, unless `anyway`:
    /// they go on with the agent's own login then.
    pub async fn delete_account(
        &self,
        id: &str,
        account: &str,
        anyway: bool,
    ) -> Result<Deleted, ClientError> {
        let query = anyway.then(|| ("force", "1".to_owned()));
        let path = account_path(id, account);
        let query = query.into_iter().collect();
        let deleted = self.call(Method::Delete, path, query, None).await;
        match deleted.map(done) {
            Err(ClientError::Refused {
                status: 409,
                message,
            }) => match serde_json::from_str::<AccountInUse>(&message) {
                Ok(refusal) if refusal.error == "account_in_use" => {
                    Ok(Deleted::InUse(refusal.sessions))
                }
                _ => Err(ClientError::Refused {
                    status: 409,
                    message,
                }),
            },
            deleted => deleted.map(|()| Deleted::Gone),
        }
    }

    /// The models worth pulling into Ollama.
    pub async fn ollama_models(&self) -> Result<Vec<OllamaModel>, ClientError> {
        let path = "/api/providers/ollama/suggestions".to_owned();
        let listed: OllamaModels = self.call(Method::Get, path, vec![], None).await?;
        Ok(listed.models)
    }

    /// Asks Cloudflare whether `token` runs models on `account`.
    pub async fn check_cloudflare(
        &self,
        token: &str,
        account: &str,
    ) -> Result<TokenCheck, ClientError> {
        let path = "/api/providers/cloudflare/verify".to_owned();
        let body = json!({ "token": token, "account_id": account });
        self.call(Method::Post, path, vec![], Some(body)).await
    }

    /// The model that each router decides with, where the user set one.
    pub async fn routing_models(&self) -> Result<HashMap<String, String>, ClientError> {
        let path = "/api/routing/models".to_owned();
        let set: RoutingModels = self.call(Method::Get, path, vec![], None).await?;
        Ok(set.models)
    }

    /// Sets the model that `router` decides with. An empty one is its usual.
    pub async fn set_routing_model(&self, router: &str, model: &str) -> Result<(), ClientError> {
        let path = "/api/routing/models".to_owned();
        let body = json!({ "router": router, "model": model });
        let _: Value = self.call(Method::Put, path, vec![], Some(body)).await?;
        Ok(())
    }

    /// The user's servers, by name.
    pub async fn servers(&self) -> Result<Vec<Server>, ClientError> {
        self.call(Method::Get, SERVERS.to_owned(), vec![], None)
            .await
    }

    /// Saves a server. That doesn't connect to it.
    pub async fn add_server(&self, setup: &ServerSetup) -> Result<Server, ClientError> {
        let body = serde_json::to_value(setup)?;
        self.call(Method::Post, SERVERS.to_owned(), vec![], Some(body))
            .await
    }

    /// Saves the servers that Fleetify 0.4.0 kept, but those the user has already.
    pub async fn take_old_servers(
        &self,
        old: &[OldServer],
    ) -> Result<OldServersTaken, ClientError> {
        let path = "/api/remote/import".to_owned();
        let body = json!({ "hosts": old });
        self.call(Method::Post, path, vec![], Some(body)).await
    }

    /// Changes the fields of a server that are in `change`, whose names are
    /// those of [`ServerSetup`].
    pub async fn change_server(
        &self,
        id: &str,
        change: Map<String, Value>,
    ) -> Result<Server, ClientError> {
        let body = Some(change.into());
        self.call(Method::Patch, server_path(id), vec![], body)
            .await
    }

    /// Forgets a server. One that sessions use stays.
    pub async fn remove_server(&self, id: &str) -> Result<ServerRemoved, ClientError> {
        let removed = self.call(Method::Delete, server_path(id), vec![], None);
        match removed.await.map(done) {
            Err(ClientError::Refused {
                status: 409,
                message,
            }) => match serde_json::from_str::<ServerInUse>(&message) {
                Ok(refusal) if refusal.error == "in_use" => {
                    Ok(ServerRemoved::InUse(refusal.sessions))
                }
                _ => Err(ClientError::Refused {
                    status: 409,
                    message,
                }),
            },
            removed => removed.map(|()| ServerRemoved::Gone),
        }
    }

    /// Tries out a server that may not be saved. The backend stops when the
    /// future is dropped.
    pub async fn test_server(&self, setup: &ServerSetup) -> Result<ServerTest, ClientError> {
        let body = serde_json::to_value(setup)?;
        let answer: TestAnswer = self
            .call_slowly(format!("{SERVERS}/test"), Some(body))
            .await?;
        Ok(answer.into())
    }

    /// Connects to a server and stays connected. How it stands now, which its
    /// state says too ([`servers`](crate::servers)).
    pub async fn connect_server(&self, id: &str) -> Result<ServerState, ClientError> {
        let path = format!("{}/connect", server_path(id));
        let answer: ServerStands = self.call_slowly(path, None).await?;
        Ok(answer.state)
    }

    /// What is in a folder of a server that is connected.
    pub async fn server_folder(
        &self,
        id: &str,
        at: &ServerPlace,
    ) -> Result<ServerFolder, ClientError> {
        let path = format!("{}/list-dir", server_path(id));
        let body = match at {
            ServerPlace::Usual => json!({ "path": null }),
            ServerPlace::Folder(path) => json!({ "path": path }),
            ServerPlace::Drives => json!({ "path": null, "drives": true }),
        };
        self.call(Method::Post, path, vec![], Some(body)).await
    }

    /// Leaves a server, or stops connecting to it.
    pub async fn disconnect_server(&self, id: &str) -> Result<(), ClientError> {
        let path = format!("{}/disconnect", server_path(id));
        self.call(Method::Post, path, vec![], None).await.map(done)
    }

    /// Looks again what there is on a server, and connects to it first if need
    /// be. What it finds comes as an event too.
    pub async fn probe_server(&self, id: &str) -> Result<Probe, ClientError> {
        let path = format!("{}/probe", server_path(id));
        self.call_slowly(path, None).await
    }

    /// Whether Docker can be used here.
    pub async fn docker_status(&self) -> Result<DockerStatus, ClientError> {
        let path = "/api/docker/status".to_owned();
        self.call(Method::Get, path, vec![], None).await
    }

    /// The containers that run.
    pub async fn docker_containers(&self) -> Result<Vec<DockerContainer>, ClientError> {
        let path = "/api/docker/containers".to_owned();
        let answer: DockerContainers = self.call(Method::Get, path, vec![], None).await?;
        Ok(answer.containers)
    }

    /// The images on this computer.
    pub async fn docker_images(&self) -> Result<Vec<DockerImage>, ClientError> {
        let path = "/api/docker/images".to_owned();
        let answer: DockerImages = self.call(Method::Get, path, vec![], None).await?;
        Ok(answer.images)
    }

    /// What is in the folder `path` of a container.
    pub async fn container_folder(
        &self,
        container: &str,
        path: &str,
    ) -> Result<ContainerFolder, ClientError> {
        let body = json!({ "container_id": container, "path": path });
        let to = "/api/docker/list-dir".to_owned();
        self.call(Method::Post, to, vec![], Some(body)).await
    }

    /// Whether the program `agent` is in a container.
    pub async fn container_has(&self, container: &str, agent: &str) -> Result<bool, ClientError> {
        let body = json!({ "container_id": container, "agent": agent });
        let path = "/api/docker/probe-agent".to_owned();
        let answer: AgentInside = self.call(Method::Post, path, vec![], Some(body)).await?;
        Ok(answer.present)
    }

    /// Writes a compose file to `folder` that has `image` and, beside it, a
    /// container for the agent. One that is there stays, and this fails.
    pub async fn write_compose_file(
        &self,
        folder: &str,
        image: &str,
    ) -> Result<ComposeFile, ClientError> {
        let body = json!({ "dir": folder, "image": image });
        let path = "/api/docker/compose-scaffold".to_owned();
        self.call(Method::Post, path, vec![], Some(body)).await
    }

    /// The hosts of the user's `~/.ssh/config` that aren't saved yet.
    pub async fn ssh_config_hosts(&self) -> Result<Vec<ConfigHost>, ClientError> {
        let path = "/api/remote/ssh-config-hosts".to_owned();
        self.call(Method::Get, path, vec![], None).await
    }

    /// The MCP servers that every agent gets, with what came of the last look at
    /// each. Rows that can't be read are left out.
    pub async fn mcp_servers(&self) -> Result<Vec<McpServer>, ClientError> {
        let path = MCP_SERVERS.to_owned();
        let rows: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(readable(rows)?)
    }

    /// Saves a new one. Nobody has looked at it then.
    pub async fn add_mcp_server(
        &self,
        name: &str,
        config: &Map<String, Value>,
    ) -> Result<McpServer, ClientError> {
        let body = json!({ "name": name, "config": config });
        let path = MCP_SERVERS.to_owned();
        self.call(Method::Post, path, vec![], Some(body)).await
    }

    /// Replaces what is saved of one.
    pub async fn set_mcp_server(
        &self,
        name: &str,
        config: &Map<String, Value>,
    ) -> Result<McpServer, ClientError> {
        let body = json!({ "config": config });
        self.call(Method::Put, mcp_path(name), vec![], Some(body))
            .await
    }

    /// Removes one, with its sign-in.
    pub async fn remove_mcp_server(&self, name: &str) -> Result<(), ClientError> {
        self.call(Method::Delete, mcp_path(name), vec![], None)
            .await
            .map(done)
    }

    /// Says which GitHub sign-in the servers that use the app's get: `oauth`,
    /// `cli`, or none.
    pub async fn set_github_method(&self, method: Option<&str>) -> Result<(), ClientError> {
        let path = "/api/mcp/github".to_owned();
        let body = json!({ "method": method });
        self.call(Method::Put, path, vec![], Some(body))
            .await
            .map(done)
    }

    /// Looks whether one answers, and what it can do.
    pub async fn probe_mcp_server(&self, name: &str) -> Result<McpProbe, ClientError> {
        let path = format!("{}/probe", mcp_path(name));
        self.call(Method::Post, path, vec![], None).await
    }

    /// Looks at all of them. What it finds is in the list then.
    pub async fn probe_mcp_servers(&self) -> Result<(), ClientError> {
        let path = "/api/mcp/probe-all".to_owned();
        self.call(Method::Post, path, vec![], None).await.map(done)
    }

    /// The file they are saved in.
    pub async fn mcp_file(&self) -> Result<String, ClientError> {
        let path = "/api/mcp/config-path".to_owned();
        self.call_mcp(Method::Get, path, None, "path").await
    }

    /// Opens that file in what the system opens it with.
    pub async fn open_mcp_file(&self) -> Result<(), ClientError> {
        let path = "/api/mcp/open-config".to_owned();
        self.attempt(Method::Post, path, None).await.map(|_| ())
    }

    /// Begins a sign-in to one. Gives the page where the user goes on with it.
    pub async fn sign_in_to_mcp_server(&self, name: &str) -> Result<String, ClientError> {
        let path = format!("{}/auth/start", mcp_path(name));
        self.call_mcp(Method::Post, path, None, "authorize_url")
            .await
    }

    pub async fn sign_out_of_mcp_server(&self, name: &str) -> Result<(), ClientError> {
        let path = format!("{}/auth/signout", mcp_path(name));
        self.attempt(Method::Post, path, None).await.map(|_| ())
    }

    /// Reads an MCP bundle, and keeps it for [`install_mcp_bundle`].
    ///
    /// [`install_mcp_bundle`]: Self::install_mcp_bundle
    pub async fn read_mcp_bundle(&self, file: Arc<[u8]>) -> Result<McpBundle, ClientError> {
        let path = "/api/mcp/mcpb/inspect".to_owned();
        self.call_mcp(Method::Post, path, Some(Body::File(file)), "bundle")
            .await
    }

    /// Installs the bundle `id` with what the user set, by key. Gives the name
    /// of its server.
    pub async fn install_mcp_bundle(
        &self,
        id: &str,
        settings: &Map<String, Value>,
    ) -> Result<String, ClientError> {
        let path = "/api/mcp/mcpb/install".to_owned();
        let body = Body::Json(json!({ "id": id, "user_config": settings }));
        self.call_mcp(Method::Post, path, Some(body), "server")
            .await
    }

    /// What is in the library: the user's own, and what plugins bring that the
    /// backend can list. Rows that can't be read are left out.
    pub async fn library_items(&self) -> Result<Vec<LibraryItem>, ClientError> {
        let path = LIBRARY.to_owned();
        let rows: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(readable(rows)?)
    }

    /// Saves a new item, and writes it to where its agents look for it.
    pub async fn add_library_item(&self, item: &LibraryDraft) -> Result<LibraryItem, ClientError> {
        let body = serde_json::to_value(item)?;
        self.call(Method::Post, LIBRARY.to_owned(), vec![], Some(body))
            .await
    }

    /// Changes one that the user wrote, where its agents look for it too.
    pub async fn set_library_item(
        &self,
        id: &str,
        item: &LibraryDraft,
    ) -> Result<LibraryItem, ClientError> {
        let body = serde_json::to_value(item)?;
        self.call(Method::Put, library_path(id), vec![], Some(body))
            .await
    }

    /// Removes one that the user wrote, and what was written to its agents.
    pub async fn remove_library_item(&self, id: &str) -> Result<(), ClientError> {
        self.call(Method::Delete, library_path(id), vec![], None)
            .await
            .map(done)
    }

    /// The plugins that are installed. Rows that can't be read are left out.
    pub async fn plugins(&self) -> Result<Vec<PluginInstall>, ClientError> {
        let path = PLUGINS.to_owned();
        let rows: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(readable(rows)?)
    }

    /// Installs a plugin for every project.
    pub async fn install_plugin(&self, order: &PluginOrder) -> Result<PluginChange, ClientError> {
        let mut body = serde_json::to_value(order)?;
        body["scope"] = json!({ "scope_type": "user", "scope_id": null });
        self.change_plugin(format!("{PLUGINS}/install"), body).await
    }

    /// Updates one to what its source has. `is_asked` where the user asked for
    /// it: else the backend holds back what they should look at first.
    pub async fn update_plugin(
        &self,
        id: &str,
        shown: &PluginShown,
        is_asked: bool,
    ) -> Result<PluginChange, ClientError> {
        let mut body = serde_json::to_value(shown)?;
        body["attended"] = is_asked.into();
        self.change_plugin(format!("{}/update", plugin_path(id)), body)
            .await
    }

    async fn change_plugin(&self, path: String, body: Value) -> Result<PluginChange, ClientError> {
        match self.call_slowly(path, Some(body)).await {
            Err(ClientError::Refused {
                status: 409,
                message,
            }) => match serde_json::from_str(&message) {
                Ok(PluginConflict::InventoryExceedsDeclared(review)) => {
                    Ok(PluginChange::Exceeds(review))
                }
                Ok(PluginConflict::UpdateNeedsReview { reasons }) => {
                    Ok(PluginChange::Held(reasons))
                }
                Err(_) => Err(ClientError::Refused {
                    status: 409,
                    message,
                }),
            },
            changed => changed.map(PluginChange::Done),
        }
    }

    /// Removes one, with all that it brought. Gives where the user's own changes
    /// to its files are now, if there were any.
    pub async fn uninstall_plugin(&self, id: &str) -> Result<Option<String>, ClientError> {
        let path = format!("{}/uninstall", plugin_path(id));
        self.move_plugin(path, json!({})).await
    }

    /// Gives the agents what one brings, or takes it back. Gives what
    /// [`uninstall_plugin`](Self::uninstall_plugin) does.
    pub async fn enable_plugin(&self, id: &str, on: bool) -> Result<Option<String>, ClientError> {
        let path = format!("{}/enabled", plugin_path(id));
        self.move_plugin(path, json!({ "enabled": on })).await
    }

    async fn move_plugin(&self, path: String, body: Value) -> Result<Option<String>, ClientError> {
        let body = Some(Body::Json(body));
        let answer = self.attempt(Method::Post, path, body).await?;
        let done: PluginDone = serde_json::from_value(Value::Object(answer))?;
        Ok(done.backup)
    }

    /// Whether one is updated without asking while that is safe.
    pub async fn set_plugin_updates(&self, id: &str, on: bool) -> Result<(), ClientError> {
        let body = Some(Body::Json(json!({ "auto_update": on })));
        self.attempt(Method::Patch, plugin_path(id), body)
            .await
            .map(|_| ())
    }

    /// The secrets that an installed plugin wants, and which of them it has.
    pub async fn plugin_secrets(&self, id: &str) -> Result<Vec<PluginSecret>, ClientError> {
        let path = format!("{}/secrets", plugin_path(id));
        let answer: PluginSecrets = self.call(Method::Get, path, vec![], None).await?;
        Ok(answer.secrets)
    }

    /// Saves some of them, by key. An empty one takes back what was saved.
    pub async fn set_plugin_secrets(
        &self,
        id: &str,
        secrets: &BTreeMap<String, String>,
    ) -> Result<Vec<PluginSecret>, ClientError> {
        let path = format!("{}/secrets", plugin_path(id));
        let body = Some(json!({ "secrets": secrets }));
        let answer: PluginSecrets = self.call(Method::Put, path, vec![], body).await?;
        Ok(answer.secrets)
    }

    /// The folders that the user's own changes to plugins were moved to, the
    /// newest first.
    pub async fn plugin_backups(&self) -> Result<Vec<PluginBackup>, ClientError> {
        let path = format!("{PLUGINS}/backups");
        let rows: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(readable(rows)?)
    }

    /// Where the plugins are from. Rows that can't be read are left out.
    pub async fn plugin_sources(&self) -> Result<Vec<PluginSource>, ClientError> {
        let path = PLUGIN_SOURCES.to_owned();
        let rows: Value = self.call(Method::Get, path, vec![], None).await?;
        Ok(readable(rows)?)
    }

    pub async fn add_plugin_source(&self, repo_url: &str, name: &str) -> Result<(), ClientError> {
        let body = Some(json!({ "repo_url": repo_url, "name": name }));
        self.call(Method::Post, PLUGIN_SOURCES.to_owned(), vec![], body)
            .await
            .map(done)
    }

    pub async fn remove_plugin_source(&self, id: &str) -> Result<(), ClientError> {
        self.call(Method::Delete, plugin_source_path(id), vec![], None)
            .await
            .map(done)
    }

    /// Lists a source's plugins in the catalog, or leaves them out.
    pub async fn enable_plugin_source(&self, id: &str, on: bool) -> Result<(), ClientError> {
        let body = Some(json!({ "enabled": on }));
        self.call(Method::Patch, plugin_source_path(id), vec![], body)
            .await
            .map(done)
    }

    /// Has the backend read a source again.
    pub async fn refresh_plugin_source(&self, id: &str) -> Result<(), ClientError> {
        let path = format!("{}/refresh", plugin_source_path(id));
        let answer: Attempted = self.call_slowly(path, None).await?;
        attempted(answer).map(|_| ())
    }

    /// What the sources list. `anew` has the backend read all of them again.
    /// Rows that can't be read are left out.
    pub async fn plugin_catalog(&self, anew: bool) -> Result<Vec<CatalogPlugin>, ClientError> {
        let refresh = anew.then(|| ("refresh", "true".to_owned()));
        let request = Request {
            method: Method::Get,
            path: CATALOG.to_owned(),
            query: refresh.into_iter().collect(),
            body: None,
            // It asks every source's server.
            is_slow: true,
        };
        let rows: Value = self.ask(request).await?;
        Ok(readable(rows)?)
    }

    /// All about the plugin at `path` in a source.
    pub async fn plugin_detail(
        &self,
        source_id: &str,
        path: &str,
    ) -> Result<PluginDetail, ClientError> {
        // A path can't be empty in an address.
        let path = if path.is_empty() { "_root" } else { path };
        let parts = [source_id].into_iter().chain(path.split('/'));
        let parts: Vec<_> = parts
            .map(|part| utf8_percent_encode(part, PATH_PART).to_string())
            .collect();
        let path = format!("{CATALOG}/{}", parts.join("/"));
        self.call(Method::Get, path, vec![], None).await
    }

    /// Calls a route that says in its answer whether it worked out, and gives
    /// what it has under `name`.
    async fn call_mcp<T: DeserializeOwned>(
        &self,
        method: Method,
        path: String,
        body: Option<Body>,
        name: &str,
    ) -> Result<T, ClientError> {
        let mut answer = self.attempt(method, path, body).await?;
        let given = answer.remove(name).unwrap_or_default();
        Ok(serde_json::from_value(given)?)
    }

    async fn attempt(
        &self,
        method: Method,
        path: String,
        body: Option<Body>,
    ) -> Result<Map<String, Value>, ClientError> {
        let request = Request {
            method,
            path,
            query: vec![],
            body,
            is_slow: false,
        };
        attempted(self.ask(request).await?)
    }

    /// Reads the switch at `path`, or turns it `to` on or off.
    async fn switch(&self, path: &str, to: Option<bool>) -> Result<bool, ClientError> {
        let method = if to.is_some() {
            Method::Put
        } else {
            Method::Get
        };
        let body = to.map(|on| json!({ "enabled": on }));
        let switched: Switched = self.call(method, path.to_owned(), vec![], body).await?;
        Ok(switched.enabled)
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: String,
        query: Vec<(&'static str, String)>,
        body: Option<Value>,
    ) -> Result<T, ClientError> {
        self.ask(Request {
            method,
            path,
            query,
            body: body.map(Body::Json),
            is_slow: false,
        })
        .await
    }

    /// Posts to a route whose answer can take many minutes.
    async fn call_slowly<T: DeserializeOwned>(
        &self,
        path: String,
        body: Option<Value>,
    ) -> Result<T, ClientError> {
        self.ask(Request {
            method: Method::Post,
            path,
            query: vec![],
            body: body.map(Body::Json),
            is_slow: true,
        })
        .await
    }

    async fn ask<T: DeserializeOwned>(&self, request: Request) -> Result<T, ClientError> {
        let mut response = self.transport.request(request.clone()).await?;
        // The token expired, or was signed out elsewhere: a refused call did
        // nothing, so it can be made again.
        if response.status == 401 && self.transport.renew_access().await {
            response = self.transport.request(request).await?;
        }
        match response.status {
            204 => Ok(serde_json::from_slice(b"null")?),
            200..=299 => Ok(serde_json::from_slice(&response.body)?),
            401 => Err(ClientError::Unauthorized),
            status => Err(ClientError::Refused {
                status,
                message: String::from_utf8_lossy(&response.body).into_owned(),
            }),
        }
    }
}

/// The answer to a question on the side, as it is written. Dropping it gives it
/// up.
pub struct SideAnswer {
    body: Box<dyn ByteStream>,
    lines: Lines,
    heard: VecDeque<SideEvent>,
}

impl SideAnswer {
    /// The next event, or `None` once the stream has ended.
    pub async fn next(&mut self) -> Option<Result<SideEvent, TransportError>> {
        loop {
            if let Some(event) = self.heard.pop_front() {
                return Some(Ok(event));
            }
            let bytes = match self.body.next().await? {
                Ok(bytes) => bytes,
                Err(error) => return Some(Err(error)),
            };
            let events = self.lines.read(&bytes).into_iter();
            self.heard
                .extend(events.filter_map(|event| side_event(&event)));
        }
    }
}

fn side_event(event: &Event) -> Option<SideEvent> {
    let data: Value = serde_json::from_str(&event.data).ok()?;
    let text = |name: &str| data[name].as_str().map(str::to_owned);
    match &*event.name {
        "delta" => text("text").map(SideEvent::Text),
        "done" => Some(SideEvent::Done),
        "error" => {
            let why = text("error").filter(|why| !why.is_empty());
            let why = why.unwrap_or_else(|| "The agent could not answer.".to_owned());
            Some(SideEvent::Failed(why))
        }
        _ => None,
    }
}

fn session_path(session_id: &str) -> String {
    let id = utf8_percent_encode(session_id, PATH_PART);
    format!("/api/sessions/{id}")
}

fn in_folder(path: &str, session: Option<&str>) -> Vec<(&'static str, String)> {
    let mut query = vec![("path", path.to_owned())];
    query.extend(session.map(|session| ("session", session.to_owned())));
    query
}

fn project_note_path(session_id: &str, note_id: &str) -> String {
    let id = utf8_percent_encode(note_id, PATH_PART);
    format!("{}/memory/{id}", session_path(session_id))
}

fn agent_memory_file(session_id: &str) -> String {
    format!("{}/agent-memory/file", session_path(session_id))
}

fn user_memory_path(id: &str) -> String {
    let id = utf8_percent_encode(id, PATH_PART);
    format!("{USER_MEMORY}/{id}")
}

fn accounts_path(id: &str) -> String {
    let id = utf8_percent_encode(id, PATH_PART);
    format!("/api/providers/{id}/accounts")
}

fn account_path(id: &str, account: &str) -> String {
    let account = utf8_percent_encode(account, PATH_PART);
    format!("{}/{account}", accounts_path(id))
}

fn server_path(id: &str) -> String {
    let id = utf8_percent_encode(id, PATH_PART);
    format!("{SERVERS}/{id}")
}

fn mcp_path(name: &str) -> String {
    let name = utf8_percent_encode(name, PATH_PART);
    format!("{MCP_SERVERS}/{name}")
}

fn library_path(id: &str) -> String {
    let id = utf8_percent_encode(id, PATH_PART);
    format!("{LIBRARY}/{id}")
}

fn plugin_path(id: &str) -> String {
    let id = utf8_percent_encode(id, PATH_PART);
    format!("{PLUGINS}/{id}")
}

fn plugin_source_path(id: &str) -> String {
    let id = utf8_percent_encode(id, PATH_PART);
    format!("{PLUGIN_SOURCES}/{id}")
}

/// What an answer has that says whether it worked out.
fn attempted(answer: Attempted) -> Result<Map<String, Value>, ClientError> {
    if answer.ok == Some(false) {
        let why = answer.error.filter(|why| !why.is_empty());
        let why = why.unwrap_or_else(|| "It didn't work.".to_owned());
        return Err(ClientError::Failed(why));
    }
    Ok(answer.rest)
}

/// Has a scan look again, where its last answer won't do.
fn refreshed(anew: bool) -> Vec<(&'static str, String)> {
    let refresh = anew.then(|| ("refresh", "1".to_owned()));
    refresh.into_iter().collect()
}

/// Takes an answer that says no more than that it was done.
fn done(_: IgnoredAny) {}
