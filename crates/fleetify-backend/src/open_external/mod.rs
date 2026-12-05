//! Opening a link or a path with the system's default handler: the one way
//! the app does it, for the shell and the backend alike.
//!
//! On Windows, `open::that` runs `cmd /c start "" "<arg>"` with the argument
//! inserted raw. A `"` ends the quoting, `&` chains another command, and
//! `%NAME%` expands even inside the quotes. URL parsing lets `"` and `&` into
//! a host: the markdown link `https://x%22&calc.exe&%22y.com/` comes out as
//! `https://x"&calc.exe&"y.com/`. The links the app opens come from markdown
//! it didn't write, provider CLI output and repository remotes.
//!
//! - [`validate_external_url`] accepts only http and https links with a
//!   host, and mailto links that fill in only the recipients, subject and
//!   body (no `;` in the fields), and only when the serialized URL holds no
//!   `"`, whitespace or control character. It drops a link's username and
//!   password, and percent-encodes `$` and backticks for PowerShell under
//!   WSL (refusing them in a host).
//! - [`open_url`] validates, then opens the serialized URL, never the raw
//!   input.
//! - [`open_path`] opens a file or folder the app chose itself,
//!   [`open_ui_path`] a folder or document the UI asks for, and
//!   [`path_to_reveal`] resolves an item to show in the file manager. All
//!   three refuse a Windows network or device path before anything touches
//!   it, resolve the path, and check what it resolved to (an absolute path;
//!   from the UI, a folder or a document; for what is launched, no package
//!   on macOS and no character PowerShell acts on under WSL). The first two
//!   open that resolved path; Reveal shows the item itself in its resolved
//!   folder, so a symlink is selected rather than its target.
//!
//! On Windows they launch through `ShellExecuteExW` (`open::that_detached`
//! with the crate's `shellexecute-on-windows` feature): no command shell,
//! no `%` expansion. Elsewhere they use `open::that`, as before: it reports
//! a launcher's failed exit status, which callers rely on to fall back.
//!
//! The workspace's `clippy.toml` forbids every `open` launcher outside this
//! module.

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};

use url::Url;

mod launch;
mod paths;
mod urls;

use launch::*;
pub use paths::*;
pub use urls::*;

#[cfg(test)]
mod tests;
