//! The launch and transport seam: how a driver's agent process is started
//! and how its stdio is reached.
//!
//! A driver describes the process it needs in a [`Launch`]: the program, its
//! arguments in order, the environment it needs that holds no secret, and
//! the folder it runs in. The host decides how that process is started (a
//! local child, or inside another process boundary) and adds what it alone
//! knows, such as credentials. It hands the driver the result as
//! [`Started`]: the process's stdin, stdout and stderr ([`AgentIo`]) and an
//! [`AgentProcess`] to kill and wait on it.

use std::io;
use std::path::PathBuf;
use std::pin::Pin;

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncWrite};

/// What a driver needs started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Launch {
    /// The program, as the driver names it (`claude`, `codex`). The host
    /// may resolve it to a path, or run it somewhere else entirely.
    pub program: String,
    /// Its arguments, in order.
    pub args: Vec<String>,
    /// Environment the driver needs set. Never a secret: a host passes
    /// credentials its own way, so they stay out of anything a driver
    /// builds, logs or shows.
    pub env: Vec<(String, String)>,
    /// The folder it runs in, as the process sees it. `None` leaves the
    /// choice to the host.
    pub cwd: Option<PathBuf>,
}

impl Launch {
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            env: Vec::new(),
            cwd: None,
        }
    }

    /// Adds one environment variable that holds no secret.
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Sets the folder the process runs in.
    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }
}

/// The process's stdin, wherever it is.
pub type AgentStdin = Pin<Box<dyn AsyncWrite + Send>>;
/// The process's stdout, wherever it is.
pub type AgentStdout = Pin<Box<dyn AsyncRead + Send>>;
/// The process's stderr, wherever it is.
pub type AgentStderr = Pin<Box<dyn AsyncRead + Send>>;

/// The streams of a started agent process.
pub struct AgentIo {
    /// `None` when the host started the process with no stdin, which only a
    /// driver that writes nothing accepts.
    pub stdin: Option<AgentStdin>,
    pub stdout: AgentStdout,
    /// `None` when the host keeps stderr to itself.
    pub stderr: Option<AgentStderr>,
}

/// A handle to kill and wait on a started agent process.
#[async_trait]
pub trait AgentProcess: Send {
    /// The process's id, where the host has one to give.
    fn id(&self) -> Option<u32>;
    /// Asks the process to end, without waiting for it.
    fn start_kill(&mut self) -> io::Result<()>;
    /// Waits for the process to exit: its exit code, or `None` when it
    /// ended without one (a signal).
    async fn wait(&mut self) -> io::Result<Option<i32>>;
}

/// A local child process, for a host that spawns one.
#[async_trait]
impl AgentProcess for tokio::process::Child {
    fn id(&self) -> Option<u32> {
        tokio::process::Child::id(self)
    }

    fn start_kill(&mut self) -> io::Result<()> {
        tokio::process::Child::start_kill(self)
    }

    async fn wait(&mut self) -> io::Result<Option<i32>> {
        tokio::process::Child::wait(self)
            .await
            .map(|status| status.code())
    }
}

/// What a host hands a driver once the process is running.
pub struct Started {
    pub io: AgentIo,
    pub process: Box<dyn AgentProcess>,
}

impl Started {
    /// A local child started with piped stdout (and stdin and stderr, when
    /// the driver uses them). Fails when stdout isn't piped, which would
    /// leave the driver nothing to read, and then kills the child: its only
    /// handle goes with the error.
    pub fn from_child(mut child: tokio::process::Child) -> io::Result<Self> {
        let Some(stdout) = child.stdout.take() else {
            let _ = child.start_kill();
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the agent process has no stdout pipe",
            ));
        };
        let stdin = child.stdin.take().map(|pipe| Box::pin(pipe) as AgentStdin);
        let stderr = child
            .stderr
            .take()
            .map(|pipe| Box::pin(pipe) as AgentStderr);
        Ok(Self {
            io: AgentIo {
                stdin,
                stdout: Box::pin(stdout),
                stderr,
            },
            process: Box::new(child),
        })
    }
}
