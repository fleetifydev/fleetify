use super::*;

#[test]
fn parse_ssh_config_handles_alias_only_block_with_fallback_to_alias_as_host() {
    let cfg = "Host my-prod-box\n    User loseu\n    Port 2222\n";
    let parsed = parse_ssh_config(cfg);
    assert_eq!(parsed.len(), 1);
    // No HostName declared → host falls back to the alias.
    assert_eq!(parsed[0]["host"], "my-prod-box");
    assert_eq!(parsed[0]["user"], "loseu");
    assert_eq!(parsed[0]["port"], 2222);
}

#[test]
fn parse_ssh_config_drops_wildcard_and_match_blocks() {
    let cfg = "\
            Host github.com gitlab.com\n    User git\n\
            Host *\n    User wildcard\n\
            Host actual\n    HostName real.example.com\n    User loseu\n\
        ";
    let parsed = parse_ssh_config(cfg);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0]["host"], "real.example.com");
    assert_eq!(parsed[0]["user"], "loseu");
    assert_eq!(parsed[0]["label"], "actual");
}

#[test]
fn a_match_block_does_not_change_the_host_before_it() {
    let cfg = "\
            Host prod\n    HostName prod.example.com\n    User deploy\n    Port 2222\n\
            Match host *.internal\n    User root\n    Port 22\n\
            Host=eq\n  HostName = eq.example.com\n  User=me\n\
        ";
    let parsed = parse_ssh_config(cfg);
    assert_eq!(parsed.len(), 2, "{parsed:?}");
    assert_eq!(parsed[0]["user"], "deploy");
    assert_eq!(parsed[0]["port"], 2222);
    assert_eq!(parsed[1]["label"], "eq");
    assert_eq!(parsed[1]["host"], "eq.example.com");
    assert_eq!(parsed[1]["user"], "me");
}

#[test]
fn parse_ssh_config_keeps_identity_file_and_strips_quotes() {
    let cfg = "\
            Host box\n    HostName 1.2.3.4\n    User u\n    IdentityFile \"~/.ssh/id_ed25519\"\n\
        ";
    let parsed = parse_ssh_config(cfg);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0]["identity_file"], "~/.ssh/id_ed25519");
}

#[test]
fn validate_rejects_leading_dash_host_and_shell_chars() {
    let bad = SshTarget {
        host: "-oProxyCommand=bad".into(),
        user: "u".into(),
        port: 22,
        identity_file: None,
    };
    assert!(validate(&bad).is_err());
    let bad2 = SshTarget {
        host: "good".into(),
        user: "u".into(),
        port: 22,
        identity_file: Some("/etc/key; rm -rf /".into()),
    };
    assert!(validate(&bad2).is_err());
}

fn target(user: &str, identity_file: Option<&str>) -> SshTarget {
    SshTarget {
        host: "h".into(),
        user: user.into(),
        port: 22,
        identity_file: identity_file.map(Into::into),
    }
}

/// `user@host` is one argument and the identity file follows `-i`, but
/// either one starting with `-` would read as an ssh option.
#[test]
fn validate_rejects_a_user_or_identity_file_that_starts_with_a_dash() {
    assert!(validate(&target("-Jjump", None)).is_err());
    assert!(validate(&target("-v", None)).is_err());
    assert!(validate(&target("u", Some("-F/tmp/cfg"))).is_err());
    assert!(validate(&target("u", Some("-oProxyCommand"))).is_err());
    // A dash anywhere else stays legal.
    assert!(validate(&target("deploy-bot", Some("~/.ssh/id-ed25519"))).is_ok());
    assert!(validate(&target("u", Some("keys/id-rsa"))).is_ok());
}

/// The destination comes after `--`, so ssh never reads it as an option
/// even if validation ever lets one through.
#[test]
fn build_ssh_args_ends_the_options_before_the_destination() {
    let args = build_ssh_args(&target("u", Some("~/.ssh/id")), Path::new("/home/me"));
    let dest = args.iter().position(|a| a == "u@h").unwrap();
    assert_eq!(args[dest - 1], "--", "{args:?}");
    assert_eq!(dest, args.len() - 1, "{args:?}");
}

#[test]
fn build_ssh_args_expands_tilde_in_identity_file() {
    // The home is passed in, not read from USERPROFILE / HOME, which
    // other tests point at temp dirs. It has a `~` of its own, like a
    // Windows 8.3 short name (the CI runner's is `RUNNER~1`): only a
    // leading `~` stands for the home.
    let home = if cfg!(windows) {
        PathBuf::from(r"C:\Users\RUNNER~1")
    } else {
        PathBuf::from("/home/RUNNER~1")
    };
    let identity_arg = |identity_file: &str| {
        let t = SshTarget {
            host: "h".into(),
            user: "u".into(),
            port: 22,
            identity_file: Some(identity_file.into()),
        };
        let args = build_ssh_args(&t, &home);
        let idx = args.iter().position(|a| a == "-i").unwrap();
        args[idx + 1].clone()
    };
    // -i argument is the home-expanded path, not the literal "~".
    assert_eq!(
        identity_arg("~/.ssh/id_ed25519"),
        home.join(".ssh/id_ed25519").to_string_lossy()
    );
    assert_eq!(identity_arg("~"), home.to_string_lossy());
    // A `~` anywhere else is part of the path and stays as written.
    assert_eq!(identity_arg("keys/RUNNER~1/id"), "keys/RUNNER~1/id");
}

/// Runs the command the way the remote login shell would, from
/// another folder, against a folder with awkward names.
#[cfg(unix)]
#[test]
fn the_remote_listing_lists_the_asked_folder_with_whole_names() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("my project");
    std::fs::create_dir_all(target.join("sub dir")).unwrap();
    std::fs::write(target.join("a b.txt"), "hi").unwrap();
    std::fs::write(target.join(".hidden"), "").unwrap();
    std::fs::write(target.join("it's.md"), "").unwrap();
    let cmd = remote_list_command(&sh_quote(&target.to_string_lossy()));
    let out = fleetify_core::process::command("sh")
        .arg("-c")
        .arg(&cmd)
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let entries = super::super::parse_dir_listing(&String::from_utf8_lossy(&out.stdout));
    let names: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["sub dir", ".hidden", "a b.txt", "it's.md"]);
    assert_eq!(entries[0]["type"], "folder");
    assert_eq!(entries[2]["type"], "file");
    assert_eq!(entries[2]["size"], 2);

    let missing = remote_list_command(&sh_quote("/no/such/folder"));
    let status = fleetify_core::process::command("sh")
        .arg("-c")
        .arg(&missing)
        .status()
        .unwrap();
    assert!(
        !status.success(),
        "a missing folder is an error, not an empty list"
    );
}

#[test]
fn sh_quote_wraps_value_and_escapes_embedded_single_quote() {
    assert_eq!(sh_quote("hello"), "'hello'");
    assert_eq!(sh_quote(""), "''");
    assert_eq!(sh_quote("it's"), r"'it'\''s'");
}

#[test]
fn last_line_returns_last_nonempty_trimmed() {
    let txt = "first\nsecond\n\n  \n";
    assert_eq!(last_line(txt).as_deref(), Some("second"));
    assert!(last_line("").is_none());
}
