//! A push Fleetify makes on its own to a repository on disk runs that
//! repository's receive-pack without its hooks ([`local_receive_pack`]).

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::overrides::sq_quote;
use super::{hooks_off, lines};

/// The `--receive-pack` for a push to a repository on disk: git runs it on
/// that repository, through the shell, with none of this call's settings.
/// It runs none of that repository's hooks, alternates command, fsmonitor
/// or maintenance (gc, which runs its recentObjectsHook), and doesn't update
/// a checked-out branch in its working tree (which would run its filters).
#[cfg(feature = "tokio")]
pub(super) fn hardened_receive_pack() -> OsString {
    let mut hooks = OsString::from("core.hooksPath=");
    hooks.push(hooks_off());
    let mut command = OsString::from("git -c ");
    command.push(sq_quote(&hooks));
    command.push(
        " -c core.alternateRefsCommand= -c core.fsmonitor=false \
         -c receive.denyCurrentBranch=refuse -c receive.autogc=false receive-pack",
    );
    command
}

/// The repository a push sends to, from the arguments after `push`: the
/// first argument that isn't an option, else `--repo`.
#[cfg(feature = "tokio")]
pub(super) fn push_target<S: AsRef<OsStr>>(args: &[S]) -> Option<String> {
    let mut args = args
        .iter()
        .map(|a| a.as_ref().to_string_lossy().into_owned());
    let mut repo = None;
    while let Some(arg) = args.next() {
        if arg == "--end-of-options" {
            return args.next().or(repo);
        }
        if let Some(value) = arg.strip_prefix("--repo=") {
            repo = Some(value.to_string());
        } else if arg == "--repo" {
            repo = args.next();
        } else if matches!(
            arg.as_str(),
            "-o" | "--push-option" | "--receive-pack" | "--exec"
        ) {
            args.next();
        } else if !arg.starts_with('-') {
            return Some(arg);
        }
    }
    repo
}

/// Whether git reaches `url` through the local transport (a path or
/// `file://`), as git's `url_is_local_not_ssh` decides: no `:`, a `/` before
/// the first `:`, or a drive letter.
#[cfg(feature = "tokio")]
pub(super) fn is_local_url(url: &str) -> bool {
    if url.starts_with("file://") {
        return true;
    }
    if url.contains("://") {
        return false;
    }
    let bytes = url.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    match url.find(':') {
        None => true,
        Some(_) if drive => true,
        Some(colon) => url[..colon].contains('/'),
    }
}

/// For a push Fleetify makes on its own: [`hardened_receive_pack`] when the
/// repository it pushes to is on disk, `None` when it's remote. An error when
/// it pushes to both, as one `--receive-pack` would go to the remote one too.
#[cfg(feature = "tokio")]
pub(super) async fn local_receive_pack<S: AsRef<OsStr>>(
    program: &OsStr,
    dir: Option<&Path>,
    after_push: &[S],
) -> std::io::Result<Option<OsString>> {
    let target = match push_target(after_push) {
        Some(target) => target,
        None => default_push_remote(program, dir).await,
    };
    let urls = match lines(
        program,
        dir,
        &["remote", "get-url", "--push", "--all", &target],
    )
    .await
    {
        Some(urls) if !urls.is_empty() => urls,
        // Not a remote's name: a URL or path.
        _ => vec![target],
    };
    let local = urls.iter().filter(|url| is_local_url(url)).count();
    if local == 0 {
        Ok(None)
    } else if local == urls.len() {
        Ok(Some(hardened_receive_pack()))
    } else {
        Err(std::io::Error::other(
            "this push goes to a repository on disk and to a remote one at once; \
             Fleetify pushes to one kind at a time",
        ))
    }
}

/// The remote a `git push` with none named goes to: the branch's push
/// remote, `remote.pushDefault`, the branch's remote, else `origin`.
#[cfg(feature = "tokio")]
async fn default_push_remote(program: &OsStr, dir: Option<&Path>) -> String {
    let head = lines(program, dir, &["symbolic-ref", "--short", "-q", "HEAD"]).await;
    let branch = head.and_then(|l| l.into_iter().next());
    let mut keys = Vec::new();
    if let Some(b) = &branch {
        keys.push(format!("branch.{b}.pushRemote"));
    }
    keys.push("remote.pushDefault".to_string());
    if let Some(b) = &branch {
        keys.push(format!("branch.{b}.remote"));
    }
    for key in keys {
        if let Some(name) = lines(program, dir, &["config", "--get", &key])
            .await
            .and_then(|l| l.into_iter().next())
        {
            return name;
        }
    }
    "origin".to_string()
}
