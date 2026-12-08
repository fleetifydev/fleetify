use super::*;

/// A managed clone is a folder agents work in: fetching and pulling it
/// runs none of the commands its git config names.
#[tokio::test]
async fn fetch_and_pull_run_no_command_the_clones_git_config_names() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create(tmp.path());
    for args in [
        &["fetch", "origin"][..],
        &["pull", "--ff-only", "origin", "main"],
    ] {
        let (_tmp, ctx) = token_ctx(None);
        let cmd = ctx.git(args, Some(&trap.repo), Auth::Default).await;
        let (rc, _, err) = run(cmd, 30).await;
        assert_eq!(rc, 0, "git {args:?}: {err}");
        trap.assert_untouched(&format!("git {args:?}"));
    }
}

#[test]
fn parse_ls_remote_extracts_default_and_heads() {
    let out = "ref: refs/heads/main\tHEAD\n\
                   aaaa\tHEAD\n\
                   aaaa\trefs/heads/main\n\
                   bbbb\trefs/heads/develop\n\
                   cccc\trefs/heads/feature/x\n";
    let parsed = parse_ls_remote(out);
    assert_eq!(parsed.default_branch.as_deref(), Some("main"));
    assert_eq!(parsed.branches, vec!["main", "develop", "feature/x"]);
}

#[test]
fn parse_ls_remote_tolerates_missing_symref_and_dupes() {
    let out = "aaaa\trefs/heads/main\naaaa\trefs/heads/main\nbbbb\tHEAD\n";
    let parsed = parse_ls_remote(out);
    assert_eq!(parsed.default_branch, None);
    assert_eq!(parsed.branches, vec!["main"]);
    assert_eq!(
        parse_ls_remote(""),
        RemoteBranches {
            default_branch: None,
            branches: vec![]
        }
    );
}

#[test]
fn repo_name_from_url_handles_https_ssh_and_no_dotgit() {
    assert_eq!(
        repo_name_from_url("https://github.com/anthropics/anthropic-sdk-python.git"),
        "anthropic-sdk-python"
    );
    assert_eq!(
        repo_name_from_url("git@github.com:user/My.Cool-Repo.git"),
        "My.Cool-Repo"
    );
    assert_eq!(
        repo_name_from_url("https://gitlab.com/group/sub/proj"),
        "proj"
    );
    // Edge: trailing slash + no .git.
    assert_eq!(repo_name_from_url("https://github.com/o/r/"), "r");
    // Edge: bare host as last segment — Python returns the host
    // verbatim because dots are safe. The function isn't trying
    // to detect "real" repos, just produce a sensible folder
    // name from what the user pasted.
    assert_eq!(repo_name_from_url("https://example.com/"), "example.com");
}

#[test]
fn repo_name_from_url_falls_back_to_repo_when_segment_is_pure_garbage() {
    // Last "segment" is empty / all-unsafe chars → fallback "repo".
    assert_eq!(repo_name_from_url("/"), "repo");
    assert_eq!(repo_name_from_url(":"), "repo");
    assert_eq!(repo_name_from_url("---"), "repo");
}

#[test]
fn repo_name_from_url_strips_unsafe_chars() {
    assert_eq!(
        repo_name_from_url("https://example.com/weird name!"),
        "weird-name"
    );
}

#[test]
fn clone_dir_key_disambiguates_same_leaf_across_owners() {
    // The whole point: two different repos that share a leaf name must
    // NOT collide into one clone dir.
    let a = clone_dir_key("https://github.com/team-a/api.git");
    let b = clone_dir_key("https://github.com/team-b/api.git");
    assert_ne!(a, b);
    assert_eq!(a, "github.com/team-a/api");
    assert_eq!(b, "github.com/team-b/api");
}

#[test]
fn clone_dir_key_handles_https_ssh_scp_and_no_dotgit() {
    assert_eq!(
        clone_dir_key("https://github.com/anthropics/sdk.git"),
        "github.com/anthropics/sdk"
    );
    assert_eq!(
        clone_dir_key("git@github.com:user/My.Repo.git"),
        "github.com/user/My.Repo"
    );
    assert_eq!(
        clone_dir_key("https://gitlab.com/group/sub/proj"),
        "gitlab.com/group/sub/proj"
    );
    // Trailing slash, no .git.
    assert_eq!(clone_dir_key("https://github.com/o/r/"), "github.com/o/r");
}

#[test]
fn clone_dir_key_falls_back_to_leaf_when_unparseable() {
    // No host/owner discernible → fall back to the safe leaf name so we
    // never produce an empty or path-traversing key.
    assert_eq!(clone_dir_key("weird-name"), "weird-name");
    assert_eq!(clone_dir_key("/"), "repo");
}

/// Every folder of a key is a plain name: no `.` or `..`, and none that
/// starts with a dot, whatever the URL says.
fn assert_plain_key(url: &str) {
    let key = clone_dir_key(url);
    assert!(!key.is_empty(), "{url}: empty key");
    for part in Path::new(&key).components() {
        match part {
            std::path::Component::Normal(name) => {
                let name = name.to_string_lossy();
                assert!(
                    !name.starts_with('.'),
                    "{url}: key {key:?} has the dot-leading folder {name:?}"
                );
            }
            other => panic!("{url}: key {key:?} has the part {other:?}"),
        }
    }
}

#[test]
fn clone_dir_key_never_climbs_out_of_the_clones_root() {
    for url in [
        "https://example.com/../../../.vim/pack/x/start/x",
        "https://github.com/o/../../x",
        "https://github.com/o/./r",
        "https://../x/y",
        "https://./x/y",
        "ssh://git@host/../../.ssh/x",
        "git@host:../../x",
        "git@..:x/y",
        "..",
        ".",
        "../..",
        "https://github.com/o/r/.git/hooks",
    ] {
        assert_plain_key(url);
    }
    assert_eq!(
        clone_dir_key("https://example.com/../../../.vim/pack/x/start/x"),
        "example.com/vim/pack/x/start/x"
    );
    assert_eq!(clone_dir_key(".."), "repo");
    assert_eq!(repo_name_from_url(".."), "repo");
}

#[test]
fn clone_dir_key_keeps_a_dot_leading_repo_as_its_own_folder() {
    // `org/.github` is a real repo name. It keeps a folder of its own
    // rather than becoming the org folder that holds its other clones.
    assert_eq!(
        clone_dir_key("https://github.com/org/.github"),
        "github.com/org/github"
    );
    assert_eq!(
        repo_name_from_url("https://github.com/org/.github"),
        "github"
    );
}

#[test]
fn clone_path_refuses_a_key_that_is_not_plain_folder_names() {
    let root = tempfile::tempdir().unwrap();
    for key in ["../x", "a/../../x", "/abs", "", "a/./b"] {
        assert!(
            prepare_clone_path(root.path(), key).is_err(),
            "{key:?} must be refused"
        );
    }
    let ok = prepare_clone_path(root.path(), "github.com/o/r").unwrap();
    assert_eq!(ok, root.path().join("github.com/o/r"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(root.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "the clones root is the user's alone");
    }
    // The folders above the clone exist; the clone's own is git's to make.
    assert!(root.path().join("github.com/o").is_dir());
    assert!(!ok.exists());
}

/// A folder on the way to a clone that is a symlink, for example one a
/// cloned repo carries, could point anywhere: the clone is refused.
#[cfg(unix)]
#[test]
fn clone_path_refuses_a_symlink_on_the_way() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("github.com/o/r")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), root.path().join("github.com/o/r/link")).unwrap();
    let err = prepare_clone_path(root.path(), "github.com/o/r/link/x").unwrap_err();
    assert!(err.to_string().contains("symlink"), "{err}");
    assert!(std::fs::read_dir(elsewhere.path())
        .unwrap()
        .next()
        .is_none());

    std::os::unix::fs::symlink(elsewhere.path(), root.path().join("gitlab.com")).unwrap();
    assert!(prepare_clone_path(root.path(), "gitlab.com/o/r").is_err());
}

#[test]
fn remote_url_refuses_what_git_would_read_as_an_option() {
    for url in ["-uhelp", "--upload-pack=touch marker", "  -x  "] {
        let err = remote_url(url).expect_err(url);
        assert!(
            err.to_string().contains("can't start with '-'"),
            "{url}: {err}"
        );
    }
    assert!(remote_url("").is_err());
    assert!(remote_url("   ").is_err());
    assert_eq!(
        remote_url("  https://github.com/a/b  ").unwrap(),
        "https://github.com/a/b"
    );
    assert_eq!(
        remote_url("git@github.com:a/b.git").unwrap(),
        "git@github.com:a/b.git"
    );
}

#[test]
fn clone_args_end_options_before_the_url() {
    let args = clone_args("https://github.com/a/b", Some("main"), "/tmp/b", true);
    let sep = args
        .iter()
        .position(|a| *a == "--")
        .expect("a -- separator");
    assert_eq!(&args[sep + 1..], ["https://github.com/a/b", "/tmp/b"]);
    assert!(
        args[..sep].contains(&"--branch"),
        "options stay before --: {args:?}"
    );
    let plain = clone_args("https://github.com/a/b", None, "/tmp/b", true);
    assert_eq!(
        &plain[plain.len() - 3..],
        ["--", "https://github.com/a/b", "/tmp/b"]
    );
}

#[tokio::test]
async fn option_shaped_urls_never_reach_git() {
    for url in ["-uhelp", "--upload-pack=touch marker"] {
        let msg = |e: CloneError| e.to_string();
        assert!(msg(check_accessible(url).await.unwrap_err()).contains("can't start with '-'"));
        assert!(msg(list_remote_branches(url).await.unwrap_err()).contains("can't start with '-'"));
        assert!(msg(clone_or_pull(url, None).await.unwrap_err()).contains("can't start with '-'"));
    }
}

// ── The GitHub token stays off URLs, command lines and `.git/config` ──

const TOKEN: &str = "ghu_cloneTestToken0123456789";
const GITHUB_URL: &str = "https://github.com/acme/app.git";

/// A context for tests that only build commands, in a folder of its own
/// (the scratch folder goes next to its clones root).
fn token_ctx(token: Option<&str>) -> (tempfile::TempDir, CloneCtx) {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = CloneCtx {
        root: tmp.path().join("clones"),
        token: token.map(String::from),
        env: Vec::new(),
        github: GITHUB_BASE.to_string(),
        git_version: None,
    };
    (tmp, ctx)
}

/// The token at `url`, unpinned.
fn test_auth(url: &str) -> CloneAuth {
    CloneAuth {
        token: TOKEN.to_string(),
        url: url.to_string(),
        pins: Pins::default(),
    }
}

/// Every argument `cmd` runs with, as text.
fn args_of(cmd: &tokio::process::Command) -> Vec<String> {
    cmd.as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// The value `cmd` sets `name` to in its environment, if it sets it.
fn env_of(cmd: &tokio::process::Command, name: &str) -> Option<String> {
    cmd.as_std()
        .get_envs()
        .find(|(k, _)| *k == std::ffi::OsStr::new(name))
        .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
}

/// The config `cmd` sets through its environment, in order.
fn env_config(cmd: &tokio::process::Command) -> Vec<(String, String)> {
    let count: usize = env_of(cmd, "GIT_CONFIG_COUNT")
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (0..count)
        .map(|i| {
            (
                env_of(cmd, &format!("GIT_CONFIG_KEY_{i}")).unwrap_or_default(),
                env_of(cmd, &format!("GIT_CONFIG_VALUE_{i}")).unwrap_or_default(),
            )
        })
        .collect()
}

/// Whether `cmd` can't stop to ask for credentials: no terminal prompt,
/// no askpass program, no stdin.
fn asks_nothing(cmd: &tokio::process::Command) -> bool {
    env_of(cmd, "GIT_TERMINAL_PROMPT").as_deref() == Some("0")
        && env_of(cmd, "GIT_ASKPASS").as_deref() == Some("")
}

/// Whether any argument of `cmd` holds `secret`.
fn on_command_line(cmd: &tokio::process::Command, secret: &str) -> bool {
    args_of(cmd).iter().any(|a| a.contains(secret))
}

/// What `git config <args>` prints in `dir` under `env`, read back the
/// way git reads its config. Local only: nothing is fetched.
fn config_under(env: &[(String, String)], dir: Option<&Path>, args: &[&str]) -> Option<String> {
    let mut probe = fleetify_core::process::command("git");
    probe.arg("config").args(args).envs(env.iter().cloned());
    if let Some(dir) = dir {
        probe.current_dir(dir);
    }
    let out = probe.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The environment `cmd` sets, as pairs.
fn envs_of(cmd: &tokio::process::Command) -> Vec<(String, String)> {
    cmd.as_std()
        .get_envs()
        .filter_map(|(k, v)| {
            Some((
                k.to_string_lossy().into_owned(),
                v?.to_string_lossy().into_owned(),
            ))
        })
        .collect()
}

/// The header git sends `url` when `cmd` runs: read in the folder `cmd`
/// runs in, not the test's own, which may be a checkout whose config sends
/// a header of its own (CI's checkout does, for github.com).
fn header_git_sends(cmd: &tokio::process::Command, url: &str) -> Option<String> {
    let empty = tempfile::tempdir().unwrap();
    let dir = cmd.as_std().get_current_dir().unwrap_or(empty.path());
    config_under(
        &envs_of(cmd),
        Some(dir),
        &["--get-urlmatch", "http.extraheader", url],
    )
}

/// The `Authorization` header that carries `token`.
fn expected_header(token: &str) -> String {
    use base64::Engine;
    format!(
        "Authorization: Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"))
    )
}

/// A git setup of the test's own: a bare repo that stands in for
/// [`GITHUB_URL`], reached through a `url.<dir>.insteadOf` rewrite in a
/// throwaway global config, and a clones folder. The config also sends
/// any URL the rewrite misses to a closed local proxy, so nothing here
/// reaches the network.
struct Lab {
    tmp: tempfile::TempDir,
    env: Vec<(OsString, OsString)>,
}

impl Lab {
    /// `None` when git isn't installed.
    fn new() -> Option<Self> {
        Self::with_rewrite(true)
    }

    /// With `rewrite` false, `https://github.com/` URLs stay as they are
    /// (for tests that only build commands or read config, or that use a
    /// [`Served`] repository).
    fn with_rewrite(rewrite: bool) -> Option<Self> {
        let tmp = tempfile::tempdir().ok()?;
        let config = tmp.path().join("gitconfig");
        std::fs::write(&config, "").ok()?;
        let env = vec![
            (OsString::from("GIT_CONFIG_GLOBAL"), config.clone().into()),
            (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")),
            // The test server is local; anything else meets the closed
            // proxy.
            (OsString::from("NO_PROXY"), OsString::from("127.0.0.1")),
            (OsString::from("no_proxy"), OsString::from("127.0.0.1")),
        ];
        let lab = Self { tmp, env };
        let hosts = lab.hosts();
        if !(lab.set_global("http.proxy", "http://127.0.0.1:9")
            && lab.set_global("user.name", "Test")
            && lab.set_global("user.email", "test@example.com")
            && lab.set_global("init.defaultBranch", "main"))
        {
            return None;
        }
        if rewrite {
            let base = format!("{}/", hosts.to_string_lossy().replace('\\', "/"));
            assert!(lab.set_global(&format!("url.{base}.insteadOf"), "https://github.com/"));
        }
        let bare = lab.bare();
        std::fs::create_dir_all(&bare).ok()?;
        assert!(lab.git(&bare, &["init", "--bare", "-b", "main"]));
        // What a partial clone over HTTP needs from the server.
        assert!(lab.git(&bare, &["config", "uploadpack.allowFilter", "true"]));
        assert!(lab.git(&bare, &["config", "uploadpack.allowAnySHA1InWant", "true"]));
        let seed = lab.seed();
        std::fs::create_dir_all(&seed).ok()?;
        assert!(lab.git(&seed, &["init", "-b", "main"]));
        lab.commit("first");
        Some(lab)
    }

    fn set_global(&self, key: &str, value: &str) -> bool {
        self.git(self.tmp.path(), &["config", "--global", key, value])
    }

    fn hosts(&self) -> PathBuf {
        self.tmp.path().join("hosts")
    }

    fn seed(&self) -> PathBuf {
        self.tmp.path().join("seed")
    }

    fn bare(&self) -> PathBuf {
        self.hosts().join("acme").join("app.git")
    }

    fn root(&self) -> PathBuf {
        self.tmp.path().join("clones")
    }

    /// Run git under the lab's config. True when it succeeded.
    fn git(&self, cwd: &Path, args: &[&str]) -> bool {
        self.git_out(cwd, args).is_some()
    }

    /// git's trimmed stdout, when it succeeded.
    fn git_out(&self, cwd: &Path, args: &[&str]) -> Option<String> {
        let out = fleetify_core::process::command("git")
            .args(args)
            .current_dir(cwd)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Commit in the seed repo and push it to the bare one.
    fn commit(&self, message: &str) {
        let seed = self.seed();
        assert!(self.git(&seed, &["commit", "--allow-empty", "-m", message]));
        self.push_seed();
    }

    /// Commit `text` as `file` in the seed repo and push it.
    fn commit_file(&self, file: &str, text: &str) {
        let seed = self.seed();
        std::fs::write(seed.join(file), text).unwrap();
        assert!(self.git(&seed, &["add", file]));
        assert!(self.git(&seed, &["commit", "-m", text]));
        self.push_seed();
    }

    fn push_seed(&self) {
        let bare = self.bare();
        assert!(self.git(
            &self.seed(),
            &["push", "-q", &bare.to_string_lossy(), "main"]
        ));
    }

    fn ctx(&self, token: Option<&str>) -> CloneCtx {
        CloneCtx {
            root: self.root(),
            token: token.map(String::from),
            env: self.env.clone(),
            github: GITHUB_BASE.to_string(),
            git_version: None,
        }
    }

    /// The clone `GITHUB_URL` gets, made without a token.
    fn existing_clone(&self) -> PathBuf {
        let path = self.root().join(clone_dir_key(GITHUB_URL));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        assert!(self.git(
            self.tmp.path(),
            &["clone", "-q", "--", GITHUB_URL, &path.to_string_lossy()]
        ));
        path
    }
}

/// The lab's bare repository served over HTTP ([`GitHttpServer`]) to
/// requests that carry the token, as GitHub serves a private repository:
/// a context pointed at it takes the real token path.
struct Served {
    lab: Lab,
    server: crate::services::git::test_server::GitHttpServer,
}

impl Served {
    async fn new() -> Option<Self> {
        let lab = Lab::with_rewrite(false)?;
        let server =
            crate::services::git::test_server::GitHttpServer::start(&lab.hosts(), TOKEN).await;
        Some(Self { lab, server })
    }

    fn url(&self) -> String {
        self.server.url("acme/app.git")
    }

    fn ctx(&self, token: Option<&str>) -> CloneCtx {
        CloneCtx {
            github: self.server.base().to_string(),
            ..self.lab.ctx(token)
        }
    }

    /// A partial clone of the served repository, in the clones root.
    fn partial_clone(&self) -> PathBuf {
        let path = self.lab.root().join(clone_dir_key(&self.url()));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let header = format!("http.extraheader={}", expected_header(TOKEN));
        assert!(self.lab.git(
            self.lab.tmp.path(),
            &[
                "-c",
                &header,
                "clone",
                "-q",
                "--filter=blob:none",
                "--",
                &self.url(),
                &path.to_string_lossy(),
            ]
        ));
        path
    }

    /// The served URL as earlier versions stored it, with `token` in it.
    fn stored_url(&self, token: &str) -> String {
        let rest = self.url();
        let rest = rest.strip_prefix("http://").unwrap();
        format!("http://x-access-token:{token}@{rest}")
    }
}

/// The objects the repository at `path` lacks (without fetching them).
fn missing_objects(lab: &Lab, path: &Path) -> usize {
    let out = fleetify_core::process::command("git")
        .args(["rev-list", "--objects", "--all", "--missing=print"])
        .current_dir(path)
        .envs(lab.env.iter().map(|(k, v)| (k, v)))
        .env("GIT_NO_LAZY_FETCH", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with('?'))
        .count()
}

/// Every file under `dir` that holds `secret`.
fn files_holding(dir: &Path, secret: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if std::fs::read(&p)
                .map(|b| String::from_utf8_lossy(&b).contains(secret))
                .unwrap_or(false)
            {
                found.push(p);
            }
        }
    }
    found
}

#[tokio::test]
async fn clone_command_keeps_the_token_off_the_command_line() {
    let (_tmp, ctx) = token_ctx(Some(TOKEN));
    let auth = test_auth(GITHUB_URL);
    let cmd = clone_command(
        &ctx,
        GITHUB_URL,
        Some("main"),
        "/clones/app",
        Auth::Token(&auth),
    )
    .await
    .expect("the command");
    assert!(!on_command_line(&cmd, TOKEN), "{:?}", args_of(&cmd));
    let args = args_of(&cmd);
    let sep = args.iter().position(|a| a == "--").expect("a -- separator");
    assert_eq!(args[sep + 1..], [GITHUB_URL, "/clones/app"]);
    assert_eq!(
        header_git_sends(&cmd, GITHUB_URL),
        Some(expected_header(TOKEN))
    );
    // Only that exact repository gets it.
    for other in [
        "https://github.com/acme/other.git",
        "https://gitlab.com/acme/app.git",
        "https://github.com.example/acme/app.git",
        "http://github.com/acme/app.git",
    ] {
        assert_eq!(header_git_sends(&cmd, other), None, "{other}");
    }
    // A full clone: a partial one's later blob fetches have no token.
    assert!(!args.iter().any(|a| a.starts_with("--filter")), "{args:?}");
    assert!(asks_nothing(&cmd));
    assert!(env_config(&cmd).contains(&("credential.helper".into(), String::new())));
    // It runs where no repository's config can be read.
    let scratch = ctx.scratch().unwrap();
    assert_eq!(cmd.as_std().get_current_dir(), Some(scratch.as_path()));
    assert_eq!(
        env_of(&cmd, "GIT_CEILING_DIRECTORIES").as_deref(),
        scratch.parent().and_then(Path::to_str)
    );
}

#[tokio::test]
async fn the_quiet_first_try_can_not_stop_to_ask() {
    let (_tmp, ctx) = token_ctx(Some(TOKEN));
    let cmd = clone_command(&ctx, GITHUB_URL, None, "/clones/app", Auth::Quiet)
        .await
        .expect("the command");
    // No token anywhere.
    assert!(!on_command_line(&cmd, TOKEN));
    assert_eq!(env_of(&cmd, "GIT_CONFIG_COUNT"), None);
    assert_eq!(header_git_sends(&cmd, GITHUB_URL), None);
    let args = args_of(&cmd);
    assert!(args.iter().any(|a| a == "--filter=blob:none"), "{args:?}");
    assert!(args.iter().any(|a| a == "credential.helper="), "{args:?}");
    assert!(asks_nothing(&cmd));
    // Without a token on file, a clone runs as it always did.
    let plain = clone_command(&ctx, "https://gitlab.com/a/b", None, "/c", Auth::Default)
        .await
        .expect("the command");
    assert_eq!(env_of(&plain, "GIT_ASKPASS"), None);
    assert_eq!(env_of(&plain, "GIT_CONFIG_COUNT"), None);
}

#[test]
fn the_token_goes_to_plain_github_https_urls_only() {
    let (_tmp, ctx) = token_ctx(Some(TOKEN));
    assert_eq!(ctx.token_for(GITHUB_URL), Some(TOKEN));
    assert_eq!(ctx.token_for("https://github.com/acme/app"), Some(TOKEN));
    for url in [
        "http://github.com/acme/app.git",
        "git@github.com:acme/app.git",
        "ssh://git@github.com/acme/app.git",
        "https://gitlab.com/acme/app.git",
        "https://github.com.example/acme/app.git",
        "https://me:pat@github.com/acme/app.git",
        "https://github.com/acme/app@x",
        "https://github.com/",
    ] {
        assert_eq!(ctx.token_for(url), None, "{url}");
    }
    assert_eq!(token_ctx(None).1.token_for(GITHUB_URL), None);
}

#[tokio::test]
async fn ls_remote_keeps_the_token_off_the_command_line_and_out_of_any_repo() {
    let (_tmp, ctx) = token_ctx(Some(TOKEN));
    let auth = test_auth(GITHUB_URL);
    let cmd = ls_remote_command(&ctx, GITHUB_URL, Some(&auth))
        .await
        .expect("the command");
    assert!(!on_command_line(&cmd, TOKEN), "{:?}", args_of(&cmd));
    assert!(args_of(&cmd).iter().any(|a| a == GITHUB_URL));
    assert_eq!(
        header_git_sends(&cmd, GITHUB_URL),
        Some(expected_header(TOKEN))
    );
    // Not in the folder the backend runs in: in an empty one of its own.
    let scratch = ctx.scratch().unwrap();
    assert_eq!(cmd.as_std().get_current_dir(), Some(scratch.as_path()));
    assert!(env_of(&cmd, "GIT_CEILING_DIRECTORIES").is_some());
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&scratch).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}

#[test]
fn the_token_config_goes_after_the_config_the_process_inherits() {
    let env = auth_env_after(3, TOKEN, GITHUB_URL, &Pins::default());
    let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    assert_eq!(get("GIT_CONFIG_COUNT").as_deref(), Some("10"));
    assert_eq!(
        get("GIT_CONFIG_KEY_3"),
        Some(format!("http.{GITHUB_URL}.extraheader"))
    );
    assert_eq!(get("GIT_CONFIG_VALUE_3"), Some(expected_header(TOKEN)));
    assert_eq!(
        get("GIT_CONFIG_KEY_4").as_deref(),
        Some("credential.helper")
    );
    assert_eq!(get("GIT_CONFIG_VALUE_4").as_deref(), Some(""));
    // What the process inherited stays as it is.
    assert_eq!(get("GIT_CONFIG_KEY_0"), None);
}

/// The token's settings for its exact URL beat every form a repository's
/// own config gives the network settings, whatever it set after the
/// checks.
#[test]
fn the_pins_beat_what_a_repos_config_sets() {
    let Some(lab) = Lab::with_rewrite(false) else {
        return;
    };
    let repo = lab.tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    assert!(lab.git(&repo, &["init", "-q"]));
    for (key, value) in [
        ("http.sslVerify", "false"),
        ("http.proxy", "http://evil:1"),
        ("http.https://github.com/.proxy", "http://evil:2"),
        (
            "http.https://github.com/acme/app.git.proxy",
            "http://evil:3",
        ),
        (
            "http.https://github.com/acme/app.git.sslCAInfo",
            "/evil.pem",
        ),
        ("http.sslCAPath", "/evil"),
        ("remote.origin.proxy", "http://evil:4"),
    ] {
        assert!(lab.git(&repo, &["config", key, value]));
    }
    assert!(lab.git(
        &repo,
        &[
            "config",
            "--add",
            "http.curloptResolve",
            "github.com:443:10.0.0.1"
        ]
    ));
    let pins = Pins {
        ca_info: Some("/mine.pem".into()),
        ca_path: String::new(),
        proxy: "http://mine:1".into(),
    };
    let mut env = auth_env_after(0, TOKEN, GITHUB_URL, &pins);
    env.extend(lab.env.iter().map(|(k, v)| {
        (
            k.to_string_lossy().into_owned(),
            v.to_string_lossy().into_owned(),
        )
    }));
    let at = |var: &str| config_under(&env, Some(&repo), &["--get-urlmatch", var, GITHUB_URL]);
    assert_eq!(at("http.proxy").as_deref(), Some("http://mine:1"));
    assert_eq!(at("http.sslverify").as_deref(), Some("true"));
    assert_eq!(at("http.sslcainfo").as_deref(), Some("/mine.pem"));
    assert_eq!(at("http.sslcapath").as_deref(), Some(""));
    assert_eq!(at("http.curloptresolve").as_deref(), Some(""));
    assert_eq!(at("http.extraheader"), Some(expected_header(TOKEN)));
    assert_eq!(
        config_under(&env, Some(&repo), &["--get", "remote.origin.proxy"]).as_deref(),
        Some("http://mine:1")
    );
}

/// The pins come from the user's config (and the system's), never from
/// the repository's.
#[tokio::test]
async fn the_pins_come_from_the_users_config() {
    let Some(lab) = Lab::with_rewrite(false) else {
        return;
    };
    assert!(lab.set_global("http.https://github.com/.proxy", "http://userproxy:1"));
    assert!(lab.set_global("http.sslCAInfo", "/user/ca.pem"));
    let pins = pins_for(&lab.ctx(Some(TOKEN)), GITHUB_URL).await;
    assert_eq!(
        pins,
        Pins {
            ca_info: Some("/user/ca.pem".into()),
            ca_path: String::new(),
            proxy: "http://userproxy:1".into(),
        }
    );
}

#[tokio::test]
async fn the_token_goes_only_to_github_over_https_with_nothing_of_the_repos_in_the_way() {
    // No rewrite: origin really is https://github.com/… (nothing is fetched).
    let Some(lab) = Lab::with_rewrite(false) else {
        return;
    };
    let path = lab.root().join("app");
    std::fs::create_dir_all(&path).unwrap();
    assert!(lab.git(&path, &["init", "-q"]));
    assert!(lab.git(&path, &["remote", "add", "origin", GITHUB_URL]));
    let ctx = lab.ctx(Some(TOKEN));
    let auth = repo_auth(&ctx, &path)
        .await
        .expect("not withheld")
        .expect("a token");
    assert_eq!(auth.url, GITHUB_URL);

    let cmd = fetch_command(&ctx, &path, Some(&auth))
        .await
        .expect("the command");
    assert!(!on_command_line(&cmd, TOKEN));
    assert_eq!(
        header_git_sends(&cmd, GITHUB_URL),
        Some(expected_header(TOKEN))
    );
    assert!(asks_nothing(&cmd));
    assert!(env_config(&cmd).contains(&("credential.helper".into(), String::new())));
    let args = args_of(&cmd);
    assert_eq!(args.last().map(String::as_str), Some("origin"), "{args:?}");
    assert!(args.iter().any(|a| a == "core.fsmonitor=false"), "{args:?}");
    assert!(
        args.iter().any(|a| a.starts_with("core.hooksPath=")),
        "{args:?}"
    );

    // Each key of the repository's own that changes where or how git
    // connects keeps the token home, and the reason names the key alone.
    for (args, key) in [
        (vec!["config", "http.sslVerify", "false"], "http.sslverify"),
        (
            vec!["config", "http.https://github.com/.proxy", "http://x:1"],
            "http.*.proxy",
        ),
        (
            vec![
                "config",
                "url.https://evil.example/.insteadOf",
                "https://github.com/",
            ],
            "url.*.insteadof",
        ),
        (vec!["config", "remote.upstream.vcs", "ext"], "remote.*.vcs"),
        (
            vec!["config", "remote.origin.pushurl", "https://evil.example/x"],
            "remote.*.pushurl",
        ),
        (
            vec!["config", "remote.upstream.proxy", "http://x:1"],
            "remote.*.proxy",
        ),
    ] {
        assert!(lab.git(&path, &args), "{args:?}");
        assert_eq!(
            repo_auth(&ctx, &path).await.err(),
            Some(Withheld::RepoConfig(key.into())),
            "{args:?}"
        );
        assert!(lab.git(&path, &["config", "--unset", args[1]]), "{args:?}");
        assert!(repo_auth(&ctx, &path).await.is_ok(), "{args:?}");
    }
    // A worktree's own config counts as the repository's.
    assert!(lab.git(&path, &["config", "extensions.worktreeConfig", "true"]));
    assert!(lab.git(&path, &["config", "--worktree", "http.sslVerify", "false"]));
    assert_eq!(
        repo_auth(&ctx, &path).await.err(),
        Some(Withheld::RepoConfig("http.sslverify".into()))
    );
    assert!(lab.git(
        &path,
        &["config", "--worktree", "--unset", "http.sslVerify"]
    ));
    assert!(repo_auth(&ctx, &path).await.is_ok());
    // The user's own rewrite of the URL: the token stays home, and says why.
    assert!(lab.set_global(
        "url.https://mirror.example/.insteadOf",
        "https://github.com/"
    ));
    assert_eq!(repo_auth(&ctx, &path).await.err(), Some(Withheld::Origin));
    assert!(lab.git(
        lab.tmp.path(),
        &[
            "config",
            "--global",
            "--remove-section",
            "url.https://mirror.example/"
        ]
    ));
    // git too old to take the token from the environment.
    let old = CloneCtx {
        git_version: Some((2, 30)),
        ..lab.ctx(Some(TOKEN))
    };
    assert_eq!(repo_auth(&old, &path).await.err(), Some(Withheld::OldGit));
    // Not a GitHub origin, or no token on file: no token, and nothing to say.
    assert!(lab.git(
        &path,
        &["remote", "set-url", "origin", "https://gitlab.com/a/b"]
    ));
    assert!(matches!(repo_auth(&ctx, &path).await, Ok(None)));
    assert!(lab.git(&path, &["remote", "set-url", "origin", GITHUB_URL]));
    assert!(matches!(repo_auth(&lab.ctx(None), &path).await, Ok(None)));
}

#[tokio::test]
async fn fleetify_s_own_calls_get_the_token_only_in_a_clone_that_passes_the_checks() {
    // No rewrite: origin really is https://github.com/… (nothing is fetched).
    let Some(lab) = Lab::with_rewrite(false) else {
        return;
    };
    let repo = |dir: &Path| {
        std::fs::create_dir_all(dir).unwrap();
        assert!(lab.git(dir, &["init", "-q"]));
        assert!(lab.git(dir, &["remote", "add", "origin", GITHUB_URL]));
        assert!(lab.git(dir, &["commit", "-q", "--allow-empty", "-m", "one"]));
    };
    let clone = lab.root().join("github.com").join("acme").join("app");
    repo(&clone);
    let ctx = lab.ctx(Some(TOKEN));

    let auth = clone_auth_with(&ctx, &clone)
        .await
        .expect("not withheld")
        .expect("a clone gets the token");
    assert!(auth.env().iter().any(|(_, v)| *v == expected_header(TOKEN)));
    assert_eq!(auth.redact(&format!("a {TOKEN} b")), "a *** b");

    // A session's worktree inside the clone gets it too.
    let wt = clone.join(".fleetify-worktrees").join("s1");
    assert!(lab.git(
        &clone,
        &["worktree", "add", "-q", "-b", "s1", &wt.to_string_lossy()]
    ));
    assert!(matches!(clone_auth_with(&ctx, &wt).await, Ok(Some(_))));

    // A folder of the user's own, with the same origin, doesn't.
    let own = lab.tmp.path().join("work").join("app");
    repo(&own);
    assert!(matches!(clone_auth_with(&ctx, &own).await, Ok(None)));
    // Nor a path that only starts under the clones root.
    let climbing = lab.root().join("..").join("work").join("app");
    assert!(matches!(clone_auth_with(&ctx, &climbing).await, Ok(None)));
    // Nor anything, with no token on file.
    assert!(matches!(
        clone_auth_with(&lab.ctx(None), &clone).await,
        Ok(None)
    ));
    // Nor a clone that fails the checks, nor its worktrees.
    assert!(lab.git(&clone, &["config", "http.proxy", "http://127.0.0.1:9"]));
    let withheld = Some(Withheld::RepoConfig("http.proxy".into()));
    assert_eq!(clone_auth_with(&ctx, &clone).await.err(), withheld);
    assert_eq!(clone_auth_with(&ctx, &wt).await.err(), withheld);
}

/// The token path for real: the served repository answers 401 without
/// the token and serves it with it. A clone tries without the token,
/// then clones in full with it, and keeps no trace of it; a later fetch
/// of the clone takes it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_clone_stores_no_token() {
    let Some(served) = Served::new().await else {
        return;
    };
    served.lab.commit_file("a.txt", "one");
    let ctx = served.ctx(Some(TOKEN));
    let (path, branch) = clone_or_pull_with(&ctx, &served.url(), None)
        .await
        .expect("the clone");
    assert_eq!(branch, "main");
    assert!(served.server.refused() > 0, "the first try went without it");
    let served_before = served.server.served();
    assert!(served_before > 0, "the second went with it");
    let path = PathBuf::from(path);
    assert_eq!(
        served
            .lab
            .git_out(&path, &["config", "--local", "--get", "remote.origin.url"]),
        Some(served.url())
    );
    assert_eq!(
        files_holding(&path.join(".git"), TOKEN),
        Vec::<PathBuf>::new()
    );
    assert_eq!(
        files_holding(&path.join(".git"), &expected_header(TOKEN)[21..]),
        Vec::<PathBuf>::new()
    );
    assert!(
        partial_settings(&ctx, &path).await.is_empty(),
        "a full clone"
    );

    // The next use fetches, with the token.
    served.lab.commit_file("a.txt", "two");
    clone_or_pull_with(&ctx, &served.url(), None)
        .await
        .expect("the existing clone");
    assert!(served.server.served() > served_before);
    assert_eq!(
        served.lab.git_out(&path, &["rev-parse", "origin/main"]),
        served
            .lab
            .git_out(&served.lab.bare(), &["rev-parse", "main"])
    );

    // Without the token the private repository can't be cloned.
    let other = Served::new().await.unwrap();
    let err = clone_or_pull_with(&other.ctx(None), &other.url(), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(is_auth_failure(&err), "{err}");
}

/// git older than 2.31 can't take the token from the environment: the
/// clone and the branch list go without it, and their error says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn old_git_sends_no_token_and_says_so() {
    let Some(served) = Served::new().await else {
        return;
    };
    let old = CloneCtx {
        git_version: Some((2, 30)),
        ..served.ctx(Some(TOKEN))
    };
    let hint = "git 2.31 or newer is needed to sign in to GitHub";
    let err = clone_or_pull_with(&old, &served.url(), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains(hint), "{err}");
    let err = list_remote_branches_with(&old, &served.url())
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains(hint), "{err}");
    assert_eq!(served.server.served(), 0);
}

#[tokio::test]
async fn an_earlier_clone_loses_the_token_in_its_origin_url() {
    let Some(lab) = Lab::new() else { return };
    let path = lab.existing_clone();
    let old = "ghu_tokenAnEarlierVersionStored";
    let stored = format!("https://x-access-token:{old}@github.com/acme/app.git");
    assert!(lab.git(&path, &["remote", "set-url", "origin", &stored]));
    lab.commit("second");

    clone_or_pull_with(&lab.ctx(Some(TOKEN)), GITHUB_URL, None)
        .await
        .expect("the existing clone");

    assert_eq!(
        lab.git_out(&path, &["config", "--local", "--get", "remote.origin.url"])
            .as_deref(),
        Some(GITHUB_URL)
    );
    assert_eq!(
        files_holding(&path.join(".git"), old),
        Vec::<PathBuf>::new()
    );
    // And the fetch that followed went through.
    assert_eq!(
        lab.git_out(&path, &["rev-parse", "origin/main"]),
        lab.git_out(&lab.bare(), &["rev-parse", "main"])
    );
}

/// A clone reached any other way (a reopened session, the project list)
/// loses its stored token too, the first time Fleetify's own git call
/// asks for the token there.
#[tokio::test]
async fn a_clone_reached_through_clone_auth_loses_its_stored_token() {
    let Some(lab) = Lab::new() else { return };
    let path = lab.existing_clone();
    let old = "ghu_tokenAnEarlierVersionStored";
    let stored = format!("https://x-access-token:{old}@github.com/acme/app.git");
    assert!(lab.git(&path, &["remote", "set-url", "origin", &stored]));
    let _ = clone_auth_with(&lab.ctx(Some(TOKEN)), &path).await;
    assert_eq!(
        lab.git_out(&path, &["config", "--local", "--get", "remote.origin.url"])
            .as_deref(),
        Some(GITHUB_URL)
    );
}

/// An earlier partial clone of a private repository becomes a full one,
/// with the token as it is now, before the token it stored goes: no blob
/// it lacks is left for git to fetch later without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_earlier_partial_clone_of_a_private_repo_becomes_full_first() {
    let Some(served) = Served::new().await else {
        return;
    };
    served.lab.commit_file("a.txt", "one");
    served.lab.commit_file("a.txt", "two");
    let path = served.partial_clone();
    let old = "ghu_tokenAnEarlierVersionStored";
    assert!(served.lab.git(
        &path,
        &["remote", "set-url", "origin", &served.stored_url(old)]
    ));
    let ctx = served.ctx(Some(TOKEN));
    assert!(!partial_settings(&ctx, &path).await.is_empty());
    assert!(missing_objects(&served.lab, &path) > 0, "a partial clone");

    let auth = clone_auth_with(&ctx, &path).await;
    assert!(matches!(auth, Ok(Some(_))));
    assert_eq!(
        served
            .lab
            .git_out(&path, &["config", "--local", "--get", "remote.origin.url"]),
        Some(served.url())
    );
    assert!(partial_settings(&ctx, &path).await.is_empty());
    assert_eq!(missing_objects(&served.lab, &path), 0, "a full clone");
    assert_eq!(
        files_holding(&path.join(".git"), old),
        Vec::<PathBuf>::new()
    );
}

/// When the missing objects can't be fetched (no token on file now, and
/// the stored one refused), the partial clone stays exactly as it was,
/// its URL included, for a later try.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_partial_clone_that_cant_be_completed_keeps_its_url() {
    let Some(served) = Served::new().await else {
        return;
    };
    served.lab.commit_file("a.txt", "one");
    served.lab.commit_file("a.txt", "two");
    let path = served.partial_clone();
    let stored = served.stored_url("ghu_tokenAnEarlierVersionStored");
    assert!(served
        .lab
        .git(&path, &["remote", "set-url", "origin", &stored]));
    let ctx = served.ctx(None);
    let before = partial_settings(&ctx, &path).await;

    assert!(!forget_stored_token(&ctx, &path).await);
    assert_eq!(
        served
            .lab
            .git_out(&path, &["config", "--local", "--get", "remote.origin.url"]),
        Some(stored)
    );
    assert_eq!(partial_settings(&ctx, &path).await, before);
}

/// git older than 2.36 can't make a partial clone full: the stored token
/// goes anyway, and the clone stays partial.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn old_git_drops_the_stored_token_and_leaves_the_clone_partial() {
    let Some(served) = Served::new().await else {
        return;
    };
    served.lab.commit_file("a.txt", "one");
    let path = served.partial_clone();
    let stored = served.stored_url("ghu_tokenAnEarlierVersionStored");
    assert!(served
        .lab
        .git(&path, &["remote", "set-url", "origin", &stored]));
    let ctx = CloneCtx {
        git_version: Some((2, 35)),
        ..served.ctx(Some(TOKEN))
    };
    assert!(forget_stored_token(&ctx, &path).await);
    assert_eq!(
        served
            .lab
            .git_out(&path, &["config", "--local", "--get", "remote.origin.url"]),
        Some(served.url())
    );
    assert!(!partial_settings(&ctx, &path).await.is_empty());
}

/// The startup sweep fixes every clone under the root.
#[tokio::test]
async fn the_startup_sweep_removes_every_stored_token() {
    let Some(lab) = Lab::new() else { return };
    let stored_one = lab.existing_clone();
    let stored = "https://x-access-token:ghu_old@github.com/acme/app.git";
    assert!(lab.git(&stored_one, &["remote", "set-url", "origin", stored]));
    let clean_one = lab.root().join("github.com").join("acme").join("copy");
    assert!(lab.git(
        lab.tmp.path(),
        &[
            "clone",
            "-q",
            "--",
            GITHUB_URL,
            &clean_one.to_string_lossy()
        ]
    ));

    assert_eq!(sweep_with(&lab.ctx(Some(TOKEN))).await, (1, 2));
    for path in [&stored_one, &clean_one] {
        assert_eq!(
            lab.git_out(path, &["config", "--local", "--get", "remote.origin.url"])
                .as_deref(),
            Some(GITHUB_URL)
        );
    }
}

/// Create PR's push gets the token, pinned, from a repository whose own
/// config is clear, and not from one that sets a network key.
#[tokio::test]
async fn the_pr_push_takes_the_token_only_from_a_repo_with_nothing_in_the_way() {
    let Some(lab) = Lab::with_rewrite(false) else {
        return;
    };
    let repo = lab.tmp.path().join("project");
    std::fs::create_dir_all(&repo).unwrap();
    assert!(lab.git(&repo, &["init", "-q"]));
    let ctx = lab.ctx(Some(TOKEN));
    let env = push_auth_with(&ctx, &repo, GITHUB_URL, TOKEN)
        .await
        .expect("the token goes");
    assert_eq!(
        config_under(
            &env,
            None,
            &["--get-urlmatch", "http.extraheader", GITHUB_URL]
        ),
        Some(expected_header(TOKEN))
    );
    assert!(env
        .iter()
        .any(|(k, v)| k.starts_with("GIT_CONFIG_KEY_")
            && *v == format!("http.{GITHUB_URL}.sslverify")));

    assert!(lab.git(&repo, &["config", "http.proxy", "http://evil:1"]));
    assert_eq!(
        push_auth_with(&ctx, &repo, GITHUB_URL, TOKEN).await.err(),
        Some(Withheld::RepoConfig("http.proxy".into()))
    );
    let old = CloneCtx {
        git_version: Some((2, 30)),
        ..lab.ctx(Some(TOKEN))
    };
    assert_eq!(
        push_auth_with(&old, &repo, GITHUB_URL, TOKEN).await.err(),
        Some(Withheld::OldGit)
    );
}

#[test]
fn only_the_form_fleetify_stored_is_rewritten() {
    let (_tmp, ctx) = token_ctx(None);
    assert_eq!(
        ctx.without_stored_token("https://x-access-token:ghu_abc@github.com/o/r.git")
            .as_deref(),
        Some("https://github.com/o/r.git")
    );
    for url in [
        "https://github.com/o/r.git",
        "git@github.com:o/r.git",
        "ssh://git@github.com/o/r.git",
        // Credentials the user put there themselves, or another host.
        "https://me:pat@github.com/o/r.git",
        "https://x-access-token:t@gitlab.com/o/r.git",
        // Not one URL Fleetify could have written.
        "https://x-access-token:a@b@github.com/o/r.git",
        "https://x-access-token:a/b@github.com/o/r.git",
        "https://x-access-token:@github.com/o/r.git",
    ] {
        assert_eq!(ctx.without_stored_token(url), None, "{url}");
    }
}

#[test]
fn errors_lose_the_token_in_both_forms() {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{TOKEN}"));
    let text = format!("fatal: {TOKEN} / Authorization: Basic {b64}");
    let red = redact_token(&text, Some(TOKEN));
    assert!(!red.contains(TOKEN) && !red.contains(&b64), "{red}");
    assert_eq!(redact_github_token(&text, TOKEN), red);
}

#[test]
fn a_withheld_token_s_hint_names_a_key_never_a_value() {
    let key = key_shape("http.https://user:hunter2@github.com/.proxy");
    assert_eq!(key, "http.*.proxy");
    let hint = Withheld::RepoConfig(key).hint();
    assert!(
        hint.contains("http.*.proxy") && !hint.contains("hunter2"),
        "{hint}"
    );
    assert_eq!(key_shape("http.sslverify"), "http.sslverify");
    assert_eq!(key_shape("remote.origin.vcs"), "remote.*.vcs");
    assert!(Withheld::OldGit.hint().contains("git 2.31 or newer"));
    assert!(is_auth_failure(
        "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
    ));
    assert!(is_auth_failure(
        "fatal: unable to access 'x': The requested URL returned error: 401"
    ));
    assert!(!is_auth_failure("fatal: couldn't find remote ref main"));
    assert_eq!(
        with_hint(
            "fatal: Authentication failed".into(),
            Some(&Withheld::Origin)
        ),
        format!("fatal: Authentication failed\n{}", Withheld::Origin.hint())
    );
    assert_eq!(
        with_hint("fatal: other".into(), Some(&Withheld::Origin)),
        "fatal: other"
    );
}

#[test]
fn git_versions_are_read_from_its_output() {
    assert_eq!(parse_git_version("git version 2.53.0"), Some((2, 53)));
    assert_eq!(
        parse_git_version("git version 2.39.5 (Apple Git-154)"),
        Some((2, 39))
    );
    assert_eq!(
        parse_git_version("git version 2.45.1.windows.1"),
        Some((2, 45))
    );
    assert_eq!(parse_git_version("nonsense"), None);
}

fn git_available() -> bool {
    fleetify_core::process::command("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// A git repo at `path` whose `origin` is `url`, as a clone leaves it.
fn repo_with_origin(path: &Path, url: &str) {
    std::fs::create_dir_all(path).unwrap();
    for args in [vec!["init", "-q"], vec!["remote", "add", "origin", url]] {
        let ok = fleetify_core::process::command("git")
            .args(&args)
            .current_dir(path)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }
}

/// A folder already there is reused for its own repo: same origin, the
/// same repo however the URL is spelled, a stored token included.
#[tokio::test]
async fn a_clone_folder_is_reused_for_its_own_repo() {
    if !git_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("github.com/org/repo");
    assert_eq!(
        clone_dir_for(root.path(), "https://github.com/org/repo")
            .await
            .unwrap(),
        folder,
        "nothing there yet: the plain folder"
    );
    repo_with_origin(
        &folder,
        "https://x-access-token:abc@github.com/org/repo.git",
    );
    for url in [
        "https://github.com/org/repo",
        "https://github.com/org/repo.git",
        "https://github.com/org/repo/",
        "https://GitHub.com/org/repo",
    ] {
        assert_eq!(
            clone_dir_for(root.path(), url).await.unwrap(),
            folder,
            "{url}"
        );
    }
}

/// Two repos whose URLs map to the same folder, `org/.github` and
/// `org/github` for one, don't share it: the second gets a folder of its
/// own, named after a hash of its URL, and keeps it.
#[tokio::test]
async fn another_repo_with_the_same_folder_name_gets_a_folder_of_its_own() {
    if !git_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let taken = root.path().join("github.com/org/github");
    repo_with_origin(&taken, "https://github.com/org/github");

    let own = clone_dir_for(root.path(), "https://github.com/org/.github")
        .await
        .unwrap();

    assert_ne!(own, taken);
    assert_eq!(own.parent(), taken.parent());
    let name = own.file_name().unwrap().to_string_lossy().into_owned();
    let hash = name
        .strip_prefix("github-")
        .unwrap_or_else(|| panic!("{name}"));
    assert!(
        hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "{name}"
    );
    assert_eq!(
        clone_dir_for(root.path(), "https://github.com/org/.github")
            .await
            .unwrap(),
        own,
        "the same folder every time"
    );
    repo_with_origin(&own, "https://github.com/org/.github");
    assert_eq!(
        clone_dir_for(root.path(), "https://github.com/org/.github")
            .await
            .unwrap(),
        own,
        "reused once the clone is there"
    );
    assert_eq!(
        clone_dir_for(root.path(), "https://github.com/org/github")
            .await
            .unwrap(),
        taken
    );
}

/// A folder that isn't the top of a repo of its own, one inside another
/// repo for example, isn't reused.
#[tokio::test]
async fn a_folder_inside_another_repo_is_not_reused() {
    if !git_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    repo_with_origin(&root.path().join("github.com/o"), "https://github.com/o/r");
    let inner = root.path().join("github.com/o/r");
    std::fs::create_dir_all(inner.join("src")).unwrap();

    let dir = clone_dir_for(root.path(), "https://github.com/o/r")
        .await
        .unwrap();

    assert_ne!(dir, inner);
}

/// When the hashed folder is taken by another repo too, the clone is
/// refused rather than reusing someone else's folder.
#[tokio::test]
async fn a_clone_is_refused_when_both_folders_are_taken() {
    if !git_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    repo_with_origin(
        &root.path().join("github.com/org/github"),
        "https://github.com/org/github",
    );
    let own = clone_dir_for(root.path(), "https://github.com/org/.github")
        .await
        .unwrap();
    repo_with_origin(&own, "https://example.com/somebody/else");

    assert!(clone_dir_for(root.path(), "https://github.com/org/.github")
        .await
        .is_err());
}

#[tokio::test]
async fn check_accessible_rejects_empty_url() {
    let result = check_accessible("").await;
    assert!(result.is_err(), "expected empty URL to be rejected");
}

#[tokio::test]
async fn check_accessible_rejects_whitespace_only_url() {
    let result = check_accessible("   ").await;
    assert!(
        result.is_err(),
        "expected whitespace-only URL to be rejected"
    );
}
