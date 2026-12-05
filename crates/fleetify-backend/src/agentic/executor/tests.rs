use super::*;
use crate::agentic::permissions::StaticGate;
use tempfile::tempdir;

fn call(name: &str, input: serde_json::Value) -> ToolCall {
    ToolCall {
        id: "tc-1".into(),
        name: name.into(),
        input,
    }
}

/// Convenience wrapper: every test that doesn't care about the gate
/// passes `StaticGate(true)` so Mode-allowed AND Mode-Ask both
/// proceed. Tests that exercise the Ask + Deny path use the explicit
/// `execute(...)` call with their own `StaticGate(false)`.
async fn ex(call: &ToolCall, ws: &Workspace, mode: Mode) -> ToolResult {
    execute(call, ws, mode, &StaticGate(true), None).await
}

#[tokio::test]
async fn chat_mode_write_blocked_when_gate_denies() {
    // Mode::Chat asks for write; gate=StaticGate(false) refuses.
    // No filesystem mutation; clear error in the tool_result.
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = execute(
        &call(
            "write_file",
            serde_json::json!({"path": "x.txt", "content": "x"}),
        ),
        &ws,
        Mode::Chat,
        &StaticGate(false),
        None,
    )
    .await;
    assert!(r.is_error);
    assert!(r.content.contains("denied permission"));
    assert!(
        !dir.path().join("x.txt").exists(),
        "deny must not write to disk"
    );
}

#[tokio::test]
async fn chat_mode_write_succeeds_when_gate_approves() {
    // Same Mode::Chat + write_file, but gate=StaticGate(true) — the
    // user clicked Approve in the dialog. File lands.
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = execute(
        &call(
            "write_file",
            serde_json::json!({"path": "x.txt", "content": "x"}),
        ),
        &ws,
        Mode::Chat,
        &StaticGate(true),
        None,
    )
    .await;
    assert!(!r.is_error, "got: {}", r.content);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("x.txt")).unwrap(),
        "x"
    );
}

/// `.git/` holds the config git runs commands from (hooks, fsmonitor,
/// filters), and `.claude/`, `.codex/` and `.gemini/` the hooks, servers
/// and settings agent CLIs load from the project. Below Autonomous the
/// agent writes none of them, approved or not.
#[tokio::test]
async fn writes_into_git_and_agent_config_folders_need_autonomous_mode() {
    let dir = tempdir().unwrap();
    for sub in [".git", ".claude", ".codex", ".gemini", "pkg/.git"] {
        std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        std::fs::write(dir.path().join(sub).join("config"), "old\n").unwrap();
    }
    let ws = Workspace::new(dir.path()).unwrap();
    let targets = [
        ".git/config",
        ".git/hooks/pre-commit",
        ".claude/settings.json",
        ".codex/config.toml",
        ".gemini/settings.json",
        "pkg/.git/config",
        "./.git/config",
        ".GIT/config",
        ".git./config",
    ];
    for mode in [Mode::Chat, Mode::AcceptEdits] {
        for path in targets {
            let write = call(
                "write_file",
                serde_json::json!({"path": path, "content": "new\n"}),
            );
            let r = execute(&write, &ws, mode, &StaticGate(true), None).await;
            assert!(r.is_error, "{mode:?} wrote {path}: {}", r.content);
            assert!(r.content.contains("Autonomous"), "{}", r.content);
        }
        let edit = call(
            "edit_file",
            serde_json::json!({"path": ".git/config", "old_string": "old", "new_string": "new"}),
        );
        let r = execute(&edit, &ws, mode, &StaticGate(true), None).await;
        assert!(r.is_error, "{mode:?} edited .git/config: {}", r.content);
    }
    for sub in [".git", ".claude", ".codex", ".gemini", "pkg/.git"] {
        let config = std::fs::read_to_string(dir.path().join(sub).join("config")).unwrap();
        assert_eq!(config, "old\n", "{sub}/config changed");
    }
    assert!(!dir.path().join(".git/hooks").exists());

    // Names that only look alike are ordinary files.
    for path in [
        ".gitignore",
        ".github/workflows/ci.yml",
        "docs/.claude-notes.md",
    ] {
        let write = call(
            "write_file",
            serde_json::json!({"path": path, "content": "x"}),
        );
        let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
        assert!(!r.is_error, "{path}: {}", r.content);
    }
    // Autonomous mode may.
    let write = call(
        "write_file",
        serde_json::json!({"path": ".git/config", "content": "new\n"}),
    );
    let r = execute(&write, &ws, Mode::Autonomous, &StaticGate(true), None).await;
    assert!(!r.is_error, "{}", r.content);
}

/// Agent CLIs also load `.mcp.json`, `.cursor/`, `.opencode/`,
/// `opencode.json`, `.grok/` and `.kimi/` from the project.
#[tokio::test]
async fn writes_into_other_agent_config_need_autonomous_mode() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    for path in [
        ".mcp.json",
        "sub/.mcp.json",
        ".cursor/mcp.json",
        ".opencode/plugin/x.js",
        "opencode.json",
        "opencode.jsonc",
        ".grok/settings.json",
        ".kimi/config.toml",
    ] {
        let write = call(
            "write_file",
            serde_json::json!({"path": path, "content": "{}"}),
        );
        let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
        assert!(r.is_error, "wrote {path}: {}", r.content);
        assert!(r.content.contains("Autonomous"), "{}", r.content);
        assert!(!dir.path().join(path).exists(), "{path} was written");
    }
}

/// The folder the repo's `core.hooksPath` names holds the hooks git runs
/// on the user's own commits, and for husky's `.husky/_` the scripts in
/// `.husky/` are what those hooks run: below Autonomous the agent writes
/// into neither. Other files next to them are ordinary.
#[tokio::test]
async fn writes_into_the_repos_hooks_folder_need_autonomous_mode() {
    for (hooks_path, refused, allowed) in [
        (
            ".husky/_",
            &[".husky/pre-commit", ".husky/_/h"][..],
            "src/main.rs",
        ),
        (
            "tools/hooks",
            &["tools/hooks/pre-commit"][..],
            "tools/build.sh",
        ),
    ] {
        let dir = tempdir().unwrap();
        let git = |args: &[&str]| {
            let out = fleetify_core::git::trap::isolated(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "core.hooksPath", hooks_path]);
        let ws = Workspace::new(dir.path()).unwrap();
        for path in refused {
            let write = call(
                "write_file",
                serde_json::json!({"path": path, "content": "x"}),
            );
            let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
            assert!(r.is_error, "{hooks_path}: wrote {path}: {}", r.content);
            assert!(!dir.path().join(path).exists(), "{path} was written");
        }
        let write = call(
            "write_file",
            serde_json::json!({"path": allowed, "content": "x"}),
        );
        let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
        assert!(!r.is_error, "{hooks_path}: {allowed}: {}", r.content);
    }
}

/// A link to `.git/` inside the project doesn't get a write into it.
#[cfg(unix)]
#[tokio::test]
async fn a_link_to_the_git_folder_gets_no_write_into_it() {
    let dir = tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::os::unix::fs::symlink(".git", dir.path().join("gitdir")).unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let write = call(
        "write_file",
        serde_json::json!({"path": "gitdir/config", "content": "x"}),
    );
    let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
    assert!(r.is_error, "{}", r.content);
    assert!(!dir.path().join(".git/config").exists());
}

#[tokio::test]
async fn read_file_returns_numbered_lines_within_offset_limit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "line1\nline2\nline3\nline4\n").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();

    let r = ex(
        &call(
            "read_file",
            serde_json::json!({"path": "a.txt", "offset": 1, "limit": 2}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error, "got: {}", r.content);
    assert!(r.content.contains("line2"));
    assert!(r.content.contains("line3"));
    assert!(!r.content.contains("line1"));
    assert!(r.content.contains("truncated"), "expected truncation note");
}

#[tokio::test]
async fn edit_file_unique_match_succeeds_ambiguous_fails() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "foo bar foo\n").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();

    // Two "foo" → ambiguous without replace_all.
    let r = ex(
        &call(
            "edit_file",
            serde_json::json!({"path": "a.txt", "old_string": "foo", "new_string": "baz"}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(r.is_error);
    assert!(r.content.contains("appears 2 times"));

    // replace_all=true rewrites every match.
    let r = ex(
        &call(
            "edit_file",
            serde_json::json!({
                "path": "a.txt",
                "old_string": "foo",
                "new_string": "baz",
                "replace_all": true,
            }),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error);
    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(content, "baz bar baz\n");
}

#[tokio::test]
async fn write_file_creates_parent_dirs() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call(
            "write_file",
            serde_json::json!({"path": "a/b/c.txt", "content": "hi"}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error);
    let content = std::fs::read_to_string(dir.path().join("a/b/c.txt")).unwrap();
    assert_eq!(content, "hi");
}

#[tokio::test]
async fn list_dir_excludes_hidden_by_default_sorts_dirs_first() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("visible.txt"), "").unwrap();
    std::fs::write(dir.path().join(".secret"), "").unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call("list_dir", serde_json::json!({})),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error);
    assert!(r.content.contains("visible.txt"));
    assert!(r.content.contains("sub/"));
    assert!(!r.content.contains(".secret"));
    // Dirs-first invariant: "sub/" comes before "visible.txt".
    let sub_idx = r.content.find("sub/").unwrap();
    let vis_idx = r.content.find("visible.txt").unwrap();
    assert!(sub_idx < vis_idx);
}

#[tokio::test]
async fn grep_finds_pattern_with_relative_paths_and_line_numbers() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "alpha\nbeta\nalpha2\n").unwrap();
    std::fs::write(dir.path().join("b.txt"), "no match here\n").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call("grep", serde_json::json!({"pattern": "alpha"})),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error);
    assert!(r.content.contains("a.txt:1:"));
    assert!(r.content.contains("a.txt:3:"));
    assert!(!r.content.contains("b.txt"));
}

#[tokio::test]
async fn grep_filters_by_glob() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "needle\n").unwrap();
    std::fs::write(dir.path().join("a.txt"), "needle\n").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call(
            "grep",
            serde_json::json!({"pattern": "needle", "glob": "*.rs"}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error);
    assert!(r.content.contains("a.rs"));
    assert!(!r.content.contains("a.txt"));
}

#[tokio::test]
async fn glob_finds_files_by_pattern() {
    let dir = tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/a.rs"), "").unwrap();
    std::fs::write(dir.path().join("src/b.ts"), "").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call("glob", serde_json::json!({"pattern": "**/*.rs"})),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error);
    assert!(r.content.contains("a.rs"));
    assert!(!r.content.contains("b.ts"));
}

#[tokio::test]
async fn run_command_echo_returns_stdout_and_exit_code() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call("run_command", serde_json::json!({"command": "echo hello"})),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error, "got: {}", r.content);
    assert!(r.content.contains("hello"));
    assert!(r.content.contains("exit code: 0"));
}

#[tokio::test]
async fn run_command_times_out_cleanly() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let cmd = if cfg!(windows) {
        // `ping -n N` waits N-1 seconds; 30 pings = 29s wall. Plenty
        // to exceed our 1s timeout. Named by full path: cmd.exe
        // truncates a long PATH (the next test covers that), and the
        // full path keeps this test about the timeout alone.
        r"%SystemRoot%\System32\ping.exe -n 30 127.0.0.1 >NUL"
    } else {
        "sleep 30"
    };
    let r = ex(
        &call(
            "run_command",
            serde_json::json!({"command": cmd, "timeout_secs": 1}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(r.is_error, "expected timeout error, got: {}", r.content);
    assert!(r.content.contains("timed out"));
}

#[cfg(windows)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn run_command_finds_programs_when_inherited_path_is_too_long() {
    // cmd.exe truncates a PATH over 8191 chars, and then even System32
    // programs are "not recognized". The dev launch chain grows PATH
    // past that, so run_command must not hand the shell the inherited one.
    //
    // PATH is process-wide: hold the env lock across the run, and put
    // the original back on the way out, even if an assertion fails.
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    struct RestorePath(Option<std::ffi::OsString>);
    impl Drop for RestorePath {
        fn drop(&mut self) {
            match self.0.take() {
                Some(path) => std::env::set_var("PATH", path),
                None => std::env::remove_var("PATH"),
            }
        }
    }
    let original = std::env::var_os("PATH");
    let _restore = RestorePath(original.clone());

    // Junk entries alone go past the limit; the real PATH follows them.
    let mut long = std::ffi::OsString::new();
    let mut i = 0;
    while long.len() <= 8191 {
        long.push(format!(r"C:\fleetify-test-path-padding\{i:04};"));
        i += 1;
    }
    if let Some(path) = &original {
        long.push(path);
    }
    std::env::set_var("PATH", &long);

    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call("run_command", serde_json::json!({"command": "where cmd"})),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error, "got: {}", r.content);
    assert!(r.content.contains("exit code: 0"), "got: {}", r.content);
    assert!(
        r.content.to_ascii_lowercase().contains("cmd.exe"),
        "got: {}",
        r.content
    );
}

#[tokio::test]
async fn unknown_tool_returns_clear_error() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call("frobnicate", serde_json::json!({})),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(r.is_error);
    assert!(r.content.contains("not in the catalog"));
}

#[tokio::test]
async fn path_escape_attempt_is_rejected() {
    let dir = tempdir().unwrap();
    std::fs::create_dir(dir.path().join("inner")).unwrap();
    let ws = Workspace::new(dir.path().join("inner")).unwrap();
    let r = ex(
        &call(
            "read_file",
            serde_json::json!({"path": "../../../etc/passwd"}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(r.is_error);
}

#[tokio::test]
async fn grep_skips_noise_dirs() {
    let dir = tempdir().unwrap();
    std::fs::create_dir(dir.path().join("node_modules")).unwrap();
    std::fs::write(dir.path().join("node_modules/x.js"), "needle\n").unwrap();
    std::fs::write(dir.path().join("ok.txt"), "needle\n").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call("grep", serde_json::json!({"pattern": "needle"})),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error);
    assert!(r.content.contains("ok.txt"));
    assert!(!r.content.contains("node_modules"));
}

#[tokio::test]
async fn edit_file_rejects_empty_old_string_on_a_non_empty_file() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "abc").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call(
            "edit_file",
            serde_json::json!({
                "path": "a.txt", "old_string": "", "new_string": "x", "replace_all": true
            }),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(r.is_error, "got: {}", r.content);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "abc"
    );
}

#[tokio::test]
async fn edit_file_with_empty_old_string_fills_an_empty_file() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call(
            "edit_file",
            serde_json::json!({"path": "a.txt", "old_string": "", "new_string": "hello"}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error, "got: {}", r.content);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "hello"
    );
}

#[tokio::test]
async fn read_file_refuses_a_file_over_the_size_limit() {
    let dir = tempdir().unwrap();
    let big = std::fs::File::create(dir.path().join("big.log")).unwrap();
    big.set_len(MAX_READ_FILE_BYTES + 1).unwrap(); // sparse: no real disk use
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call("read_file", serde_json::json!({"path": "big.log"})),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(r.is_error, "got: {}", r.content);
    assert!(r.content.contains("read_file limit"), "got: {}", r.content);
}

#[test]
fn cap_output_truncates_on_a_char_boundary_and_says_so() {
    let long = "ş".repeat(MAX_TOOL_OUTPUT); // 2 bytes each: twice the cap
    let capped = cap_output(long);
    assert!(capped.len() < MAX_TOOL_OUTPUT + 100);
    assert!(
        capped.contains("[output truncated"),
        "{}",
        &capped[capped.len() - 80..]
    );
    assert_eq!(cap_output("short".into()), "short");
}

#[cfg(unix)]
#[tokio::test]
async fn run_command_caps_a_huge_output() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call(
            "run_command",
            serde_json::json!({"command": "head -c 5000000 /dev/zero | tr '\\0' a"}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(
        !r.is_error,
        "got: {}",
        &r.content[..200.min(r.content.len())]
    );
    assert!(
        r.content.len() <= MAX_TOOL_OUTPUT + 200,
        "len {}",
        r.content.len()
    );
    assert!(r.content.contains("truncated"));
}

#[cfg(unix)]
#[tokio::test]
async fn run_command_returns_when_the_shell_exits_despite_a_background_process() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let started = std::time::Instant::now();
    let r = ex(
        &call(
            "run_command",
            serde_json::json!({"command": "sleep 30 & echo started", "timeout_secs": 20}),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(!r.is_error, "got: {}", r.content);
    assert!(r.content.contains("started"), "got: {}", r.content);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "waited {:?} for a pipe the background sleep held open",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn run_command_timeout_kills_what_the_shell_started() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let r = ex(
        &call(
            "run_command",
            serde_json::json!({
                "command": "sleep 30 & echo $! > bg.pid; wait",
                "timeout_secs": 1
            }),
        ),
        &ws,
        Mode::Autonomous,
    )
    .await;
    assert!(
        r.is_error && r.content.contains("timed out"),
        "got: {}",
        r.content
    );

    let pid = std::fs::read_to_string(dir.path().join("bg.pid")).unwrap();
    let pid = pid.trim();
    let mut alive = true;
    for _ in 0..40 {
        alive = fleetify_core::process::command("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        if !alive {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        !alive,
        "the backgrounded sleep (pid {pid}) outlived the timeout"
    );
}
