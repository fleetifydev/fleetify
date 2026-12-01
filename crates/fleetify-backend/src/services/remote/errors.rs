//! Turns a failed `ssh` run into something the user can act on: an
//! [`ErrorKind`] read from ssh's stderr and a plain-English message naming
//! the server. The connection manager and the UI show these.

use serde::{Deserialize, Serialize};

/// Most stderr lines [`stderr_tail`] keeps.
const TAIL_MAX_LINES: usize = 20;
/// Most bytes [`stderr_tail`] keeps.
const TAIL_MAX_BYTES: usize = 4096;

/// Why connecting to a server failed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// No `ssh` program to run. Set by the connection manager.
    SshMissing,
    /// The host name didn't resolve, or nothing answered on its port.
    Unreachable,
    /// The server turned down every key and password offered.
    AuthFailed,
    /// The server's host key differs from the one in `known_hosts`.
    HostKeyChanged,
    /// The server's host key wasn't accepted.
    HostKeyRejected,
    Timeout,
    /// The user stopped the connection. Set by the connection manager.
    Cancelled,
    Other,
}

impl ErrorKind {
    /// Its name on the wire, as serde writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::SshMissing => "ssh_missing",
            ErrorKind::Unreachable => "unreachable",
            ErrorKind::AuthFailed => "auth_failed",
            ErrorKind::HostKeyChanged => "host_key_changed",
            ErrorKind::HostKeyRejected => "host_key_rejected",
            ErrorKind::Timeout => "timeout",
            ErrorKind::Cancelled => "cancelled",
            ErrorKind::Other => "other",
        }
    }

    /// Whether trying again on its own may get past it: a network that is
    /// down or slow can come back. A refused sign-in or host key, a missing
    /// ssh program or a question the user turned down stay until the user
    /// acts, and trying again would only repeat them: a server can lock
    /// the account out after a few refused sign-ins (fail2ban), and the
    /// host key warning would be replaced by a "Connecting…".
    pub fn retries(self) -> bool {
        matches!(
            self,
            ErrorKind::Unreachable | ErrorKind::Timeout | ErrorKind::Other
        )
    }
}

/// What ssh's stderr contains for each kind, checked in this order: a
/// changed host key also prints "Host key verification failed".
const CLASSIFICATION: &[(&[&str], ErrorKind)] = &[
    (
        &["REMOTE HOST IDENTIFICATION HAS CHANGED"],
        ErrorKind::HostKeyChanged,
    ),
    (
        &["Host key verification failed"],
        ErrorKind::HostKeyRejected,
    ),
    (
        &[
            "Permission denied",
            "Too many authentication failures",
            "No supported authentication methods",
        ],
        ErrorKind::AuthFailed,
    ),
    (
        &[
            "Could not resolve hostname",
            "No route to host",
            "Connection refused",
            "Network is unreachable",
            "Name or service not known",
        ],
        ErrorKind::Unreachable,
    ),
    // "not responding": a live connection's server stopped answering.
    (&["timed out", "not responding"], ErrorKind::Timeout),
];

/// The kind of failure ssh's stderr describes, ignoring case.
pub fn classify(stderr: &str) -> ErrorKind {
    let stderr = stderr.to_ascii_lowercase();
    CLASSIFICATION
        .iter()
        .find(|(needles, _)| {
            needles
                .iter()
                .any(|needle| stderr.contains(&needle.to_ascii_lowercase()))
        })
        .map_or(ErrorKind::Other, |&(_, kind)| kind)
}

/// What to tell the user, naming the server by `dest_label`
/// ([`SshDest::label`](super::ssh_cmd::SshDest::label)).
pub fn user_message(kind: ErrorKind, dest_label: &str) -> String {
    let dest = dest_label;
    match kind {
        ErrorKind::SshMissing => "Fleetify couldn't find the ssh program. Install OpenSSH (on Windows: Settings → Optional features → OpenSSH Client).".to_owned(),
        ErrorKind::Unreachable => format!("Can't reach {dest}. Check the host name and your network."),
        ErrorKind::AuthFailed => format!("{dest} refused the sign-in. Check the user name and key, or add the key to ssh-agent."),
        ErrorKind::HostKeyChanged => format!("{dest}'s host key has changed. This can mean someone is intercepting the connection. If the server was reinstalled, remove its old line from ~/.ssh/known_hosts and connect again."),
        ErrorKind::HostKeyRejected => "The server's host key wasn't trusted, so Fleetify didn't connect.".to_owned(),
        ErrorKind::Timeout => format!("{dest} didn't answer in time."),
        ErrorKind::Cancelled => "Connection cancelled.".to_owned(),
        ErrorKind::Other => format!("Couldn't connect to {dest}."),
    }
}

/// What a connect whose sign-in question waited too long for the user says.
/// Its kind stays [`ErrorKind::Cancelled`] (what the UI acts on); only the
/// words differ from a question the user turned down.
pub const PROMPT_TIMED_OUT: &str = "The sign-in prompt timed out.";

/// The end of ssh's stderr for a "Details" view: the last 20 non-empty
/// lines, LF-separated whatever the platform wrote, cut from the front to at
/// most 4 KiB without splitting a character.
pub fn stderr_tail(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(TAIL_MAX_LINES)..].join("\n");
    if tail.len() <= TAIL_MAX_BYTES {
        return tail;
    }
    let mut start = tail.len() - TAIL_MAX_BYTES;
    while !tail.is_char_boundary(start) {
        start += 1;
    }
    tail[start..].to_owned()
}

/// A failed remote operation. Displays as the message for the user.
#[derive(Clone, Debug, thiserror::Error)]
pub enum RemoteError {
    /// ssh ran and failed. `detail` is the tail of its stderr.
    #[error("{message}")]
    Ssh {
        kind: ErrorKind,
        message: String,
        detail: String,
    },
    /// A step took too long.
    #[error("{0}")]
    Timeout(String),
    /// Starting or talking to a process failed.
    #[error("{0}")]
    Io(String),
}

impl RemoteError {
    /// The error for an ssh run that failed with `stderr`.
    pub fn from_ssh(stderr: &str, dest_label: &str) -> Self {
        let kind = classify(stderr);
        RemoteError::Ssh {
            kind,
            message: user_message(kind, dest_label),
            detail: stderr_tail(stderr),
        }
    }

    pub fn kind(&self) -> ErrorKind {
        match self {
            RemoteError::Ssh { kind, .. } => *kind,
            RemoteError::Timeout(_) => ErrorKind::Timeout,
            RemoteError::Io(_) => ErrorKind::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_openssh_messages_map_to_kinds() {
        let cases = [
            (
                "ubuntu@10.0.0.5: Permission denied (publickey,password).",
                ErrorKind::AuthFailed,
            ),
            (
                "Received disconnect from 10.0.0.5 port 22:2: Too many authentication failures",
                ErrorKind::AuthFailed,
            ),
            (
                "ubuntu@10.0.0.5: No supported authentication methods available (server sent: publickey)",
                ErrorKind::AuthFailed,
            ),
            (
                "ssh: Could not resolve hostname nope: Name or service not known",
                ErrorKind::Unreachable,
            ),
            // macOS and Windows word the resolver error differently.
            (
                "ssh: Could not resolve hostname nope: nodename nor servname provided, or not known",
                ErrorKind::Unreachable,
            ),
            (
                "ssh: Could not resolve hostname nope: No such host is known. ",
                ErrorKind::Unreachable,
            ),
            (
                "ssh: connect to host 10.0.0.9 port 22: No route to host",
                ErrorKind::Unreachable,
            ),
            (
                "ssh: connect to host 10.0.0.9 port 22: Network is unreachable",
                ErrorKind::Unreachable,
            ),
            (
                "ssh: connect to host 10.0.0.9 port 22: Connection refused",
                ErrorKind::Unreachable,
            ),
            (
                "ssh: connect to host 10.0.0.9 port 22: Connection timed out",
                ErrorKind::Timeout,
            ),
            (
                "ssh: connect to host 10.0.0.9 port 22: Operation timed out",
                ErrorKind::Timeout,
            ),
            (
                "@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n...\nHost key verification failed.",
                ErrorKind::HostKeyChanged,
            ),
            ("Host key verification failed.", ErrorKind::HostKeyRejected),
            (
                "kex_exchange_identification: read: Connection reset by peer",
                ErrorKind::Other,
            ),
            ("", ErrorKind::Other),
        ];
        for (s, k) in cases {
            assert_eq!(classify(s), k, "{s}");
        }
    }

    #[test]
    fn a_connection_that_stopped_answering_is_a_timeout() {
        // What OpenSSH prints when ServerAliveCountMax trips on a live master.
        assert_eq!(
            classify("Timeout, server staging not responding."),
            ErrorKind::Timeout
        );
    }

    #[test]
    fn classification_ignores_case() {
        assert_eq!(classify("PERMISSION DENIED"), ErrorKind::AuthFailed);
        assert_eq!(classify("connection Refused"), ErrorKind::Unreachable);
        assert_eq!(classify("Connection Timed Out"), ErrorKind::Timeout);
    }

    #[test]
    fn windows_line_endings_classify_and_leave_no_carriage_returns() {
        let stderr = "@@@@@@@@\r\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\r\nHost key verification failed.\r\n";
        assert_eq!(classify(stderr), ErrorKind::HostKeyChanged);
        let tail = stderr_tail(stderr);
        assert!(!tail.contains('\r'), "{tail:?}");
        assert_eq!(
            tail,
            "@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nHost key verification failed."
        );
    }

    #[test]
    fn messages_name_the_destination() {
        assert_eq!(
            user_message(ErrorKind::AuthFailed, "staging"),
            "staging refused the sign-in. Check the user name and key, or add the key to ssh-agent."
        );
        for kind in [
            ErrorKind::Unreachable,
            ErrorKind::AuthFailed,
            ErrorKind::HostKeyChanged,
            ErrorKind::Timeout,
            ErrorKind::Other,
        ] {
            let msg = user_message(kind, "ubuntu@10.0.0.5:2222");
            assert!(msg.contains("ubuntu@10.0.0.5:2222"), "{kind:?}: {msg}");
        }
        for kind in [
            ErrorKind::SshMissing,
            ErrorKind::HostKeyRejected,
            ErrorKind::Cancelled,
        ] {
            let msg = user_message(kind, "staging");
            assert!(
                !msg.is_empty() && !msg.contains("staging"),
                "{kind:?}: {msg}"
            );
        }
    }

    #[test]
    fn tail_keeps_the_last_twenty_non_empty_lines() {
        let stderr: String = (1..=100).map(|i| format!("line {i}\n\n   \n")).collect();
        let tail = stderr_tail(&stderr);
        let lines: Vec<&str> = tail.lines().collect();
        assert_eq!(lines.len(), 20);
        assert_eq!(lines[0], "line 81");
        assert_eq!(lines[19], "line 100");
        assert_eq!(stderr_tail("only\n"), "only");
        assert_eq!(stderr_tail("\n  \n"), "");
    }

    #[test]
    fn tail_is_at_most_4_kib_keeps_the_end_and_never_splits_a_character() {
        // 19 lines of 3-byte characters, then a last line whose length moves
        // the 4 KiB cut through each byte of a character in turn.
        let euros = format!("{}\n", "€".repeat(400)).repeat(19);
        for pad in 0..3 {
            let last = format!("{}end", "x".repeat(pad));
            let tail = stderr_tail(&format!("{euros}{last}\n"));
            assert!(tail.len() <= 4096, "pad {pad}: {} bytes", tail.len());
            assert!(tail.len() >= 4094, "pad {pad}: {} bytes", tail.len());
            assert!(tail.ends_with(&format!("€\n{last}")), "pad {pad}");
        }
    }

    #[test]
    fn from_ssh_classifies_and_keeps_the_stderr_tail_as_detail() {
        let err = RemoteError::from_ssh(
            "ubuntu@10.0.0.5: Permission denied (publickey).\r\n",
            "staging",
        );
        assert_eq!(err.kind(), ErrorKind::AuthFailed);
        assert_eq!(
            err.to_string(),
            user_message(ErrorKind::AuthFailed, "staging")
        );
        let RemoteError::Ssh { detail, .. } = err else {
            panic!("expected RemoteError::Ssh, got {err:?}");
        };
        assert_eq!(detail, "ubuntu@10.0.0.5: Permission denied (publickey).");
    }

    #[test]
    fn timeout_and_io_errors_have_kinds_and_show_their_message() {
        let err = RemoteError::Timeout("staging didn't answer in time.".into());
        assert_eq!(err.kind(), ErrorKind::Timeout);
        assert_eq!(err.to_string(), "staging didn't answer in time.");
        let err = RemoteError::Io("couldn't start ssh".into());
        assert_eq!(err.kind(), ErrorKind::Other);
        assert_eq!(err.to_string(), "couldn't start ssh");
    }

    const ALL: [ErrorKind; 8] = [
        ErrorKind::SshMissing,
        ErrorKind::Unreachable,
        ErrorKind::AuthFailed,
        ErrorKind::HostKeyChanged,
        ErrorKind::HostKeyRejected,
        ErrorKind::Timeout,
        ErrorKind::Cancelled,
        ErrorKind::Other,
    ];

    #[test]
    fn a_kinds_name_is_its_wire_name() {
        for kind in ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
        }
    }

    #[test]
    fn only_failures_that_may_pass_are_retried() {
        let retried: Vec<_> = ALL.into_iter().filter(|k| k.retries()).collect();
        assert_eq!(
            retried,
            [ErrorKind::Unreachable, ErrorKind::Timeout, ErrorKind::Other]
        );
    }

    #[test]
    fn kinds_serialize_as_snake_case() {
        let json = serde_json::to_value([
            ErrorKind::SshMissing,
            ErrorKind::AuthFailed,
            ErrorKind::HostKeyChanged,
            ErrorKind::HostKeyRejected,
        ])
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                "ssh_missing",
                "auth_failed",
                "host_key_changed",
                "host_key_rejected"
            ])
        );
    }
}
