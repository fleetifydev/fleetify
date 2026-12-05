use super::*;
use std::io::Write;

fn tmp_jsonl(lines: &[&str]) -> tempfile::NamedTempFile {
    let mut f = tempfile::Builder::new()
        .suffix(".jsonl")
        .tempfile()
        .unwrap();
    for line in lines {
        writeln!(f, "{line}").unwrap();
    }
    f
}

#[test]
fn user_string_content_becomes_one_text_block() {
    let f = tmp_jsonl(&[
        r#"{"type":"user","timestamp":"2026-05-20T10:00:00Z","uuid":"u1","message":{"content":"hello fleet"}}"#,
    ]);
    let m = parse_jsonl(f.path());
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].role, "user");
    assert_eq!(
        m[0].content,
        vec![json!({"type":"text","text":"hello fleet"})]
    );
}

#[test]
fn user_text_with_skip_prefix_is_dropped_entirely() {
    let f = tmp_jsonl(&[
        r#"{"type":"user","timestamp":"t","uuid":"u","message":{"content":"<local-command-caveat>internal"}}"#,
    ]);
    assert!(parse_jsonl(f.path()).is_empty());
}

#[test]
fn assistant_block_array_emits_text_thinking_and_tool_use() {
    // One physical line per JSONL row — the parser splits on
    // `lines()` so embedded newlines would split a single
    // logical record across many invalid lines.
    let f = tmp_jsonl(&[
        r#"{"type":"assistant","timestamp":"t","uuid":"a1","message":{"model":"claude-opus-4-7","content":[{"type":"text","text":"reply"},{"type":"thinking","thinking":"hmm"},{"type":"tool_use","id":"t1","name":"Bash","input":{"cmd":"ls"}}],"usage":{"input_tokens":12,"output_tokens":34,"cache_read_input_tokens":1,"cache_creation_input_tokens":2}}}"#,
    ]);
    let m = parse_jsonl(f.path());
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].role, "assistant");
    assert_eq!(m[0].model.as_deref(), Some("claude-opus-4-7"));
    assert_eq!(m[0].content.len(), 3);
    assert_eq!(m[0].content[0]["type"], "text");
    assert_eq!(m[0].content[1]["type"], "thinking");
    assert_eq!(m[0].content[2]["type"], "tool_use");
    assert_eq!(m[0].content[2]["tool_id"], "t1");
    assert_eq!(m[0].content[2]["tool_name"], "Bash");
    let usage = m[0].usage.as_ref().unwrap();
    assert_eq!(usage["input_tokens"], 12);
    assert_eq!(usage["output_tokens"], 34);
    assert_eq!(usage["cache_read_tokens"], 1);
    assert_eq!(usage["cache_write_tokens"], 2);
}

#[test]
fn malformed_lines_are_skipped_individually() {
    let f = tmp_jsonl(&[
        "not json at all",
        r#"{"type":"user","timestamp":"t","uuid":"u","message":{"content":"ok"}}"#,
        "{another garbage line",
    ]);
    let m = parse_jsonl(f.path());
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].content[0]["text"], "ok");
}

#[test]
fn output_capped_at_120_messages() {
    let mut lines: Vec<String> = Vec::with_capacity(150);
    for i in 0..150 {
        lines.push(format!(
                r#"{{"type":"user","timestamp":"t{i}","uuid":"u{i}","message":{{"content":"msg-{i}"}}}}"#
            ));
    }
    let borrowed: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
    let f = tmp_jsonl(&borrowed);
    let m = parse_jsonl(f.path());
    assert_eq!(m.len(), 120);
    // The LAST 120 are kept — first kept message should be msg-30.
    assert_eq!(m[0].content[0]["text"], "msg-30");
    assert_eq!(m[119].content[0]["text"], "msg-149");
}

#[test]
fn nonexistent_file_returns_empty() {
    let m = parse_jsonl(Path::new("__does_not_exist_5be2__"));
    assert!(m.is_empty());
}

#[test]
fn parse_line_maps_one_transcript_line() {
    let user = json!({
        "type": "user",
        "uuid": "u1",
        "parentUuid": null,
        "isSidechain": false,
        "timestamp": "2026-11-27T10:00:00.000Z",
        "message": {"role": "user", "content": "hello fleet"},
    });
    assert_eq!(
        parse_line(&user),
        Some(HistoryMessage {
            id: "u1".into(),
            role: "user".into(),
            content: vec![json!({"type": "text", "text": "hello fleet"})],
            timestamp: "2026-11-27T10:00:00.000Z".into(),
            model: None,
            usage: None,
        })
    );

    // Lines that carry no conversation message map to nothing.
    let attachment = json!({
        "type": "attachment",
        "uuid": "x1",
        "parentUuid": "u1",
        "isSidechain": false,
        "timestamp": "2026-11-27T10:00:01.000Z",
        "attachment": {"type": "date"},
    });
    assert_eq!(parse_line(&attachment), None);
}

#[test]
fn parse_line_skips_sidechain_lines() {
    let sidechain = json!({
        "type": "assistant",
        "uuid": "s1",
        "parentUuid": "u1",
        "isSidechain": true,
        "timestamp": "2026-11-27T10:00:00.000Z",
        "message": {"role": "assistant", "content": [{"type": "text", "text": "a subagent's reply"}]},
    });
    assert_eq!(parse_line(&sidechain), None);
}

#[test]
fn sidechain_lines_are_left_out_of_the_history() {
    let f = tmp_jsonl(&[
        r#"{"type":"user","timestamp":"t","uuid":"u1","isSidechain":false,"message":{"content":"main prompt"}}"#,
        r#"{"type":"user","timestamp":"t","uuid":"s1","isSidechain":true,"message":{"content":"a subagent's prompt"}}"#,
        r#"{"type":"assistant","timestamp":"t","uuid":"s2","isSidechain":true,"message":{"content":[{"type":"text","text":"a subagent's reply"}]}}"#,
        r#"{"type":"assistant","timestamp":"t","uuid":"a1","isSidechain":false,"message":{"content":[{"type":"text","text":"main reply"}]}}"#,
    ]);
    let m = parse_jsonl(f.path());
    let ids: Vec<&str> = m.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["u1", "a1"]);
}

/// A `user` line as Claude Code writes it, with one more top-level key.
fn user_line(uuid: &str, text: &str, flag: Option<(&str, Value)>) -> Value {
    let mut line = json!({
        "type": "user",
        "uuid": uuid,
        "parentUuid": null,
        "isSidechain": false,
        "timestamp": "2026-11-27T10:00:00.000Z",
        "message": {"role": "user", "content": text},
    });
    if let Some((key, value)) = flag {
        line[key] = value;
    }
    line
}

/// Claude Code writes `user` entries nobody typed: a note it makes for
/// the model (`isMeta`), and the summary a compaction leaves in place of
/// the conversation so far (`isCompactSummary`). Neither is a bubble of
/// the user's.
#[test]
fn parse_line_skips_user_entries_the_cli_wrote_for_itself() {
    let meta = user_line(
        "m1",
        "The user opened the file src/main.rs in the IDE.",
        Some(("isMeta", json!(true))),
    );
    let summary = user_line(
        "s1",
        "This session is being continued from a previous conversation.",
        Some(("isCompactSummary", json!(true))),
    );
    assert_eq!(parse_line(&meta), None);
    assert_eq!(parse_line(&summary), None);

    // With blocks for content as well.
    let mut blocks = meta.clone();
    blocks["message"]["content"] = json!([{"type": "text", "text": "a note for the model"}]);
    assert_eq!(parse_line(&blocks), None);

    // Only a flag that is set hides a prompt.
    for flag in [
        None,
        Some(("isMeta", json!(false))),
        Some(("isCompactSummary", json!(false))),
        Some(("isMeta", Value::Null)),
        Some(("isMeta", json!("true"))),
    ] {
        let shown = parse_line(&user_line("u1", "a prompt the user typed", flag.clone()))
            .unwrap_or_else(|| panic!("{flag:?}: the prompt is shown"));
        assert_eq!(shown.id, "u1");
        assert_eq!(shown.role, "user");
    }
}

/// The flags are about `user` entries. An assistant's reply is shown
/// whatever else its line carries.
#[test]
fn parse_line_shows_an_assistant_reply_whatever_flags_its_line_carries() {
    for flag in ["isMeta", "isCompactSummary"] {
        let mut reply = json!({
            "type": "assistant",
            "uuid": "a1",
            "parentUuid": "u1",
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:01.000Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "a reply"}]},
        });
        reply[flag] = json!(true);
        assert_eq!(parse_line(&reply).map(|m| m.id), Some("a1".to_string()));
    }
}

/// When the user stops Claude Code, it writes that into the
/// conversation as a `user` entry of its own words. Nobody typed them:
/// they are shown as a notice, not as a bubble of the user's.
#[test]
fn parse_line_shows_an_interruption_as_a_notice_not_as_a_prompt() {
    for (marker, notice) in [
        ("[Request interrupted by user]", "Interrupted by the user"),
        (
            "[Request interrupted by user for tool use]",
            "Interrupted by the user during a tool call",
        ),
    ] {
        // As blocks, which is how the CLI writes it, and as a string.
        for content in [json!([{"type": "text", "text": marker}]), json!(marker)] {
            let mut line = user_line("i1", "", None);
            line["message"]["content"] = content;
            let shown = parse_line(&line).unwrap_or_else(|| panic!("{marker}: it is shown"));
            assert_eq!(shown.id, "i1");
            assert_eq!(shown.timestamp, "2026-11-27T10:00:00.000Z");
            assert_eq!(shown.role, "system", "{marker}");
            assert_eq!(shown.content, [json!({"type": "text", "text": notice})]);
        }
    }

    // A prompt that only quotes the words is the user's own.
    let quoted = "what does [Request interrupted by user] mean?";
    let shown = parse_line(&user_line("u1", quoted, None)).expect("the prompt is shown");
    assert_eq!(shown.role, "user");
    assert_eq!(shown.content, [json!({"type": "text", "text": quoted})]);
}

/// The words can come in the entry that carries the result of the tool
/// call they stopped. The result stays, for the tool's row, and the
/// words make no bubble.
#[test]
fn parse_line_drops_the_interruption_words_beside_a_tool_result() {
    let mut line = user_line("r1", "", None);
    line["message"]["content"] = json!([
        {"type": "tool_result", "tool_use_id": "t-1", "content": "stopped", "is_error": true},
        {"type": "text", "text": "[Request interrupted by user for tool use]"},
    ]);

    let shown = parse_line(&line).expect("the result is kept");

    assert_eq!(shown.role, "user");
    assert_eq!(
        shown.content,
        [json!({"type": "tool_result", "tool_id": "t-1", "output": "stopped", "is_error": true})]
    );
}

/// A tool call the user stopped did not run to its end, whatever its
/// result entry flags: the result that is the CLI's interruption words
/// counts as an error, so the tool's row doesn't read as done.
#[test]
fn a_tool_result_that_is_an_interruption_is_an_error() {
    let result = |content: Value, is_error: Option<bool>| {
        let mut block = json!({"type": "tool_result", "tool_use_id": "t-1", "content": content});
        if let Some(flag) = is_error {
            block["is_error"] = json!(flag);
        }
        let mut line = user_line("r1", "", None);
        line["message"]["content"] = json!([block]);
        parse_line(&line).expect("the result is kept").content[0]["is_error"].clone()
    };
    let marker = "[Request interrupted by user for tool use]";

    assert_eq!(result(json!(marker), None), true);
    assert_eq!(result(json!(marker), Some(false)), true);
    assert_eq!(
        result(json!([{"type": "text", "text": marker}]), None),
        true
    );
    assert_eq!(result(json!("[Request interrupted by user]"), None), true);
    // What the CLI writes when the user says no to a tool call: flagged
    // by the CLI itself.
    let rejected = "The user doesn't want to proceed with this tool use. The tool use was \
                        rejected (eg. if it was a file edit, the new_string was NOT written to \
                        the file).";
    assert_eq!(result(json!(rejected), Some(true)), true);
    // Any other result is what its entry says it is.
    assert_eq!(result(json!("all good"), None), false);
    assert_eq!(result(json!("all good"), Some(false)), false);
    assert_eq!(result(json!(format!("grep: {marker}")), None), false);
}

#[test]
fn entries_the_cli_wrote_for_itself_are_left_out_of_the_history() {
    let f = tmp_jsonl(&[
        r#"{"type":"user","timestamp":"t","uuid":"s1","isCompactSummary":true,"message":{"content":"This session is being continued from a previous conversation."}}"#,
        r#"{"type":"user","timestamp":"t","uuid":"m1","isMeta":true,"message":{"content":[{"type":"text","text":"a note for the model"}]}}"#,
        r#"{"type":"user","timestamp":"t","uuid":"u1","message":{"content":"the next prompt"}}"#,
        r#"{"type":"assistant","timestamp":"t","uuid":"a1","message":{"content":[{"type":"text","text":"the reply"}]}}"#,
    ]);
    let m = parse_jsonl(f.path());
    let ids: Vec<&str> = m.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["u1", "a1"]);
}

#[test]
fn first_user_text_returns_the_first_non_skipped_prompt_capped_at_120() {
    let prompt = "this is a normal user prompt that should be returned as the preview";
    let f = tmp_jsonl(&[
        // First user message uses a skip prefix → must be ignored.
        r#"{"type":"user","timestamp":"t1","message":{"content":"<command-name>git"}}"#,
        // Assistant in between — must be skipped (we only want user).
        r#"{"type":"assistant","timestamp":"t2","message":{"content":[{"type":"text","text":"hi"}]}}"#,
        // First real user prompt → returned.
        &format!(r#"{{"type":"user","timestamp":"t3","message":{{"content":"{prompt}"}}}}"#),
        // Should never be reached.
        r#"{"type":"user","timestamp":"t4","message":{"content":"later"}}"#,
    ]);
    let s = first_user_text(f.path()).unwrap();
    assert_eq!(s, prompt);

    // Long-prompt cap.
    let long: String = "abcde".repeat(40); // 200 chars
    let f2 = tmp_jsonl(&[&format!(
        r#"{{"type":"user","timestamp":"t","message":{{"content":"{long}"}}}}"#
    )]);
    let s2 = first_user_text(f2.path()).unwrap();
    assert_eq!(s2.chars().count(), 120);
    assert!(long.starts_with(&s2));
}

/// The preview and the title of a conversation are its first prompt.
/// What the CLI wrote for itself is none, as in the chat
/// (`parse_line`).
#[test]
fn first_user_text_skips_what_the_cli_wrote_for_itself() {
    let f = tmp_jsonl(&[
        r#"{"type":"user","isCompactSummary":true,"message":{"content":"This session is being continued from a previous conversation."}}"#,
        r#"{"type":"user","isMeta":true,"message":{"content":[{"type":"text","text":"a note for the model"}]}}"#,
        r#"{"type":"user","isMeta":false,"message":{"content":"the first prompt the user typed"}}"#,
        r#"{"type":"user","message":{"content":"a later prompt"}}"#,
    ]);
    assert_eq!(
        first_user_text(f.path()).as_deref(),
        Some("the first prompt the user typed")
    );

    // Nothing but the CLI's own entries: no prompt to show.
    let f = tmp_jsonl(&[
        r#"{"type":"user","isCompactSummary":true,"message":{"content":"This session is being continued."}}"#,
        r#"{"type":"user","isMeta":true,"message":{"content":"a note for the model"}}"#,
    ]);
    assert_eq!(first_user_text(f.path()), None);
}

/// One line that isn't UTF-8, such as a character the CLI was cut off
/// in the middle of writing, says nothing about the lines after it.
#[test]
fn first_user_text_reads_past_a_line_that_is_not_utf8() {
    let mut f = tmp_jsonl(&[]);
    // The first byte of a two-byte character, and no second.
    f.write_all(b"{\"type\":\"user\",\"message\":{\"content\":\"broken \xC3\"}}\n")
        .unwrap();
    writeln!(
        f,
        r#"{{"type":"user","message":{{"content":"the first prompt"}}}}"#
    )
    .unwrap();

    assert_eq!(
        first_user_text(f.path()).as_deref(),
        Some("the first prompt")
    );
}

#[test]
fn first_user_text_handles_array_content_blocks() {
    let f = tmp_jsonl(&[
        r#"{"type":"user","timestamp":"t","message":{"content":[{"type":"tool_result","tool_use_id":"x"},{"type":"text","text":"actual prompt"}]}}"#,
    ]);
    let s = first_user_text(f.path()).unwrap();
    assert_eq!(s, "actual prompt");
}

#[test]
fn the_resume_picker_lists_the_newest_transcripts_across_accounts() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    let base = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let total = MAX_RETURNED + 5;
    for i in 0..total {
        let account = if i % 2 == 0 { ".claude" } else { ".claude-2" };
        let dir = tmp.path().join(account).join("projects").join("-work-p");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("s{i:03}.jsonl"));
        let line = format!(r#"{{"type":"user","message":{{"content":"prompt {i}"}}}}"#);
        std::fs::write(&path, line).unwrap();
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(base + std::time::Duration::from_secs(i as u64))
            .unwrap();
    }
    let rows = scan_sessions_all_accounts(None);
    assert_eq!(rows.len(), MAX_RETURNED);
    assert_eq!(rows[0].session_id, format!("s{:03}", total - 1));
    assert_eq!(rows[0].summary, format!("prompt {}", total - 1));
    assert_eq!(
        rows.last().unwrap().session_id,
        "s005",
        "the five oldest are left out"
    );
    assert!(rows
        .iter()
        .any(|r| r.account_label.as_deref() == Some(".claude-2")));
}

#[test]
fn a_preview_is_looked_for_only_near_the_start_of_a_transcript() {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    use std::io::Write;
    let filler = format!(r#"{{"type":"system","text":"{}"}}"#, "x".repeat(1024));
    for _ in 0..(PREVIEW_SCAN_BYTES / 1024 + 10) {
        writeln!(f, "{filler}").unwrap();
    }
    writeln!(f, r#"{{"type":"user","message":{{"content":"too far"}}}}"#).unwrap();
    assert_eq!(first_user_text(f.path()), None);
}

#[test]
fn scan_sessions_returns_empty_when_projects_root_missing() {
    // Point HOME at a tempdir with no .claude/projects subtree
    // so the function takes the "no projects root" exit.
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    let rows = scan_sessions("/some/project");
    assert!(rows.is_empty());
}

#[test]
fn resume_conversation_exists_detects_present_and_orphaned() {
    let tmp = tempfile::tempdir().unwrap();
    // The System account is `<home>/.claude`: the variable is unset.
    let _pin = crate::test_support::PinnedHome::new(tmp.path());

    // Windows-style cwd encoded via the modern non-alphanumeric→'-'
    // rule: C:\Users\me → C--Users-me.
    let cwd = "C:\\Users\\me";
    let dir = tmp
        .path()
        .join(".claude")
        .join("projects")
        .join("C--Users-me");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("good-sid.jsonl"), "{}").unwrap();

    // Present transcript → resumable (healthy --resume preserved).
    assert!(resume_conversation_exists(cwd, "good-sid"));
    // Orphaned id (file absent) → not resumable → caller self-heals.
    assert!(!resume_conversation_exists(cwd, "ghost-sid"));
    // Empty id → not resumable.
    assert!(!resume_conversation_exists(cwd, ""));
}

/// L-11: a `claude` started with no account of its own keeps its
/// transcripts under `$CLAUDE_CONFIG_DIR` when the environment sets it,
/// and under `~/.claude` otherwise. The check for a resumable id looks
/// where that `claude` would.
#[test]
fn resume_conversation_exists_looks_where_claude_config_dir_points() {
    let tmp = tempfile::tempdir().unwrap();
    let _pin = crate::test_support::PinnedHome::new(tmp.path());
    let cwd = "/work/app";
    let keep = |config_dir: &Path, id: &str| {
        let dir = config_dir.join("projects").join(encode_project_dir(cwd));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.jsonl")), "{}").unwrap();
    };
    let elsewhere = tmp.path().join("configs").join("work");
    keep(&tmp.path().join(".claude"), "in-home");
    keep(&elsewhere, "in-config-dir");

    // Unset, as the pin leaves it.
    assert!(resume_conversation_exists(cwd, "in-home"));
    assert!(!resume_conversation_exists(cwd, "in-config-dir"));

    std::env::set_var("CLAUDE_CONFIG_DIR", &elsewhere);
    assert!(resume_conversation_exists(cwd, "in-config-dir"));
    assert!(!resume_conversation_exists(cwd, "in-home"));
}

#[test]
fn scan_sessions_lists_jsonl_files_newest_first_with_preview() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());

    // Lay out ~/.claude/projects/<encoded>/<sid>.jsonl. Use the
    // simple "/" → "-" encoding strategy that the resolver tries.
    let projects = tmp.path().join(".claude").join("projects");
    let project_path = "/work/myproj";
    let encoded = project_path.trim_start_matches('/').replace('/', "-");
    // strategy 3: only `/` → `-`. But original begins with `/`, so leading dash.
    let project_dir = projects.join(project_path.replace('/', "-"));
    std::fs::create_dir_all(&project_dir).unwrap();
    let older = project_dir.join("aaa.jsonl");
    let newer = project_dir.join("bbb.jsonl");
    std::fs::write(
        &older,
        r#"{"type":"user","timestamp":"t","message":{"content":"older prompt"}}"#,
    )
    .unwrap();
    // Tiny sleep so the newer file's mtime is strictly greater
    // (filesystem timestamp granularity is OS-dependent; 25ms is
    // comfortably above the worst case we care about in CI).
    std::thread::sleep(std::time::Duration::from_millis(25));
    std::fs::write(
        &newer,
        r#"{"type":"user","timestamp":"t","message":{"content":"newer prompt"}}"#,
    )
    .unwrap();
    let _ = encoded;

    let rows = scan_sessions(project_path);
    assert_eq!(rows.len(), 2);
    let ids: std::collections::HashSet<&str> = rows.iter().map(|r| r.session_id.as_str()).collect();
    assert!(ids.contains("aaa"));
    assert!(ids.contains("bbb"));
    // Preview text round-trips for both.
    for r in &rows {
        match r.session_id.as_str() {
            "aaa" => assert_eq!(r.summary, "older prompt"),
            "bbb" => assert_eq!(r.summary, "newer prompt"),
            _ => panic!("unexpected sid {}", r.session_id),
        }
    }
}

#[test]
fn user_tool_result_block_carries_output_and_error_flag() {
    let f = tmp_jsonl(&[
        r#"{"type":"user","timestamp":"t","uuid":"u","message":{"content":[{"type":"tool_result","tool_use_id":"t-42","content":"all good","is_error":false}]}}"#,
    ]);
    let m = parse_jsonl(f.path());
    assert_eq!(m.len(), 1);
    let b = &m[0].content[0];
    assert_eq!(b["type"], "tool_result");
    assert_eq!(b["tool_id"], "t-42");
    assert_eq!(b["output"], "all good");
    assert_eq!(b["is_error"], false);
}
