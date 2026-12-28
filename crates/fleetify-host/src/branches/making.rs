//! Making a pull request for a session's branch.

use std::path::PathBuf;
use std::sync::Arc;

use fleetify_client::protocol::Session;
use fleetify_desktop::{config, git, git_ai};
use fleetify_viewmodel::chat::branches::WAITS;
use fleetify_viewmodel::chat::pulls::{Doing, Look, Making, State, Status};
use serde_json::Value;

use super::pulls::trouble;
use super::{Kept, SessionBranches};

/// How long a title gets that nobody wrote.
const LONGEST: usize = 80;

/// What the user wrote of a pull request. What is empty is written for them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Written {
    pub title: String,
    pub body: String,
    pub is_draft: bool,
}

/// One that was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub number: u64,
    pub url: String,
}

/// What an agent wrote about the branch's changes, in Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub text: String,
    /// The agent's CLI.
    pub by: String,
}

impl SessionBranches {
    /// Makes a pull request, and says in the chat what goes wrong.
    pub fn make_pull(&self) {
        let kept = self.kept.clone();
        self.kept.links.runtime.spawn(async move {
            if let Err(why) = kept.clone().make(Written::default()).await {
                tracing::warn!(%why, "no pull request was made");
                kept.links.chat.note_error(&why);
            }
        });
    }

    /// Makes a pull request as the user wrote it. Runs on the host's runtime.
    ///
    /// # Errors
    ///
    /// When it can't be made, with why for the user.
    pub async fn make_written(&self, written: Written) -> Result<Made, String> {
        let making = self
            .kept
            .links
            .runtime
            .spawn(self.kept.clone().make(written));
        making.await.unwrap_or_else(|error| Err(error.to_string()))
    }

    /// What there is to make one of, with what it is called unless the user says.
    /// `None` when there is nothing.
    pub fn making(&self) -> Option<(Making, String)> {
        let session = self.kept.session()?;
        let now = self.kept.now.borrow().clone();
        let making = Look::of(&now, &session, self.kept.is_running()).making?;
        let title = making.title(&session);
        Some((making, title))
    }

    /// What the branch's changes are compared with.
    pub fn base(&self) -> String {
        let base = self.kept.now.borrow().git.base.clone();
        base.unwrap_or_else(|| "main".to_owned())
    }

    /// Has the session's agent read what the branch changes, and what isn't
    /// committed. Runs on the host's runtime.
    ///
    /// # Errors
    ///
    /// When it doesn't, with why for the user.
    pub async fn review(&self) -> Result<Review, String> {
        let (kept, base) = (self.kept.clone(), self.base());
        let reviewing = self.kept.links.runtime.spawn(async move {
            let tool = kept.session().map(|session| session.tool.clone());
            let folder = kept.folder.to_string_lossy().into_owned();
            let said = git_ai::review_diff(folder, Some(base), tool).await;
            if let Some(why) = trouble(&said, "Review failed.") {
                return Err(why);
            }
            let text = |key: &str| said[key].as_str().unwrap_or_default().trim().to_owned();
            Ok(Review {
                text: text("review"),
                by: text("cli"),
            })
        });
        reviewing
            .await
            .unwrap_or_else(|error| Err(error.to_string()))
    }

    /// Has the session's agent write a title and a description. Runs on the
    /// host's runtime.
    ///
    /// # Errors
    ///
    /// When it doesn't, with why for the user.
    pub async fn write_pull(&self) -> Result<(String, String), String> {
        let (kept, base) = (self.kept.clone(), self.base());
        let writing = self
            .kept
            .links
            .runtime
            .spawn(async move { kept.write(&base).await });
        writing.await.unwrap_or_else(|error| Err(error.to_string()))
    }
}

impl Kept {
    /// The session as it is now.
    fn session(&self) -> Option<Arc<Session>> {
        let sessions = self.links.sessions.sessions().snapshot();
        let mut sessions = sessions.0.iter();
        let id = self.links.chat.session_id();
        sessions.find(|session| session.id == id).cloned()
    }

    async fn write(&self, base: &str) -> Result<(String, String), String> {
        let tool = self.session().map(|session| session.tool.clone());
        let folder = self.folder.to_string_lossy().into_owned();
        let said = git_ai::generate_pr_summary(folder, Some(base.to_owned()), tool).await;
        if let Some(why) = trouble(&said, "Nothing came back.") {
            return Err(why);
        }
        let text = |key: &str| said[key].as_str().unwrap_or_default().trim().to_owned();
        Ok((text("title"), text("body")))
    }

    async fn make(self: Arc<Self>, written: Written) -> Result<Made, String> {
        let now = self.now.borrow().clone();
        let session = self.session().ok_or("The session isn't there any more.")?;
        let is_running = self.is_running();
        let making = Look::of(&now, &session, is_running).making;
        let making = making.ok_or("There is nothing to make a pull request of.")?;
        if is_running {
            return Err(WAITS.to_owned());
        }
        if !making.button.can_press || !self.begin(Doing::Making) {
            let why = Some(making.button.hint).filter(|why| !why.is_empty());
            return Err(why.unwrap_or_else(|| "Something else isn't done yet.".to_owned()));
        }
        let made = self.make_as(&making, &session, written).await;
        self.look_at_branch().await;
        if let Ok(made) = &made {
            self.now.send_modify(|now| {
                // GitHub takes a moment to say it itself.
                now.pulls.picked = None;
                now.pulls.own = Some(Some(Status {
                    number: made.number,
                    url: Some(made.url.clone()),
                    state: State::Open,
                    head: now.git.branch.clone().unwrap_or_default(),
                    base: making.base.clone(),
                    ..Status::default()
                }));
            });
        }
        self.look_at_pulls().await;
        self.now.send_modify(|now| now.pulls.doing = None);
        made
    }

    async fn make_as(
        &self,
        making: &Making,
        session: &Session,
        written: Written,
    ) -> Result<Made, String> {
        let Written {
            mut title,
            mut body,
            is_draft,
        } = written;
        if making.has_more {
            self.is_whole().await?;
        }
        // It reads what isn't committed too. Without a commit there is nothing to
        // compare with.
        if title.trim().is_empty() && making.has_more {
            match self.write(&making.base).await {
                Ok(both) => {
                    title = both.0.chars().take(LONGEST).collect();
                    body = both.1;
                }
                Err(why) => tracing::info!(%why, "nobody wrote the pull request"),
            }
        }
        if title.trim().is_empty() {
            title = making.title(session);
        }
        let title = title.trim();
        let head = match making.is_new {
            true => Some(self.free_name(&making.head).await),
            false => None,
        };
        let method = self.method();
        let config = self.links.services.data_dir();
        let config = config.map(|dir| config::load_config_from(&dir));
        let said = git::create_pr(
            &self.folder,
            title,
            Some(body.trim()).filter(|body| !body.is_empty()),
            Some(&making.base),
            is_draft,
            head.as_deref(),
            Some(&session.tool),
            method,
            config.is_none_or(|config| config::git_attribution_from(&config)),
            true,
        )
        .await;
        made(&said)
    }

    /// Checks that nothing was begun in the folder that a commit would end.
    async fn is_whole(&self) -> Result<(), String> {
        const BEGUN: [(&str, &str); 5] = [
            ("MERGE_HEAD", "merge"),
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
        ];
        // A worktree has its own, elsewhere than in the folder.
        let args = ["rev-parse", "--absolute-git-dir"];
        let (code, own, why) = git::run("git", &args, &self.folder, super::pulls::SAYS).await;
        if code != 0 {
            return Err(why.trim().to_owned());
        }
        let own = PathBuf::from(own.trim());
        let begun = BEGUN.iter().find(|(mark, _)| own.join(mark).exists());
        begun.map_or(Ok(()), |(_, what)| {
            Err(format!(
                "The folder is in the middle of a {what}, and a commit would end it. Go on with \
                 `git {what} --continue`, or leave it with `git {what} --abort`."
            ))
        })
    }

    /// `head`, or with a number if there is a branch that is called so: what is
    /// on that one isn't to be let go of.
    async fn free_name(&self, head: &str) -> String {
        let is_free = async |name: &str| {
            let name = format!("refs/heads/{name}");
            let args = [
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &name,
            ];
            git::run("git", &args, &self.folder, super::pulls::SAYS)
                .await
                .0
                != 0
        };
        let mut name = head.to_owned();
        for nth in 2..100 {
            if is_free(&name).await {
                break;
            }
            name = format!("{head}-{nth}");
        }
        name
    }
}

/// Reads what making one answers.
fn made(said: &Value) -> Result<Made, String> {
    if let Some(why) = trouble(said, "GitHub didn't say why.") {
        return Err(match said["code"].as_str() {
            Some("REPO_CREATE_FORBIDDEN") => "GitHub denied repository creation. Create the repo \
                                              on github.com/new first, then retry Create PR."
                .to_owned(),
            _ => why,
        });
    }
    let number = said["prNumber"]
        .as_u64()
        .ok_or("GitHub didn't say its number.")?;
    let url = said["prUrl"].as_str().unwrap_or_default().to_owned();
    Ok(Made { number, url })
}
