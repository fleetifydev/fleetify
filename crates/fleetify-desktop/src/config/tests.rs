use super::*;

/// The `fleet.config.json.corrupt-*` backups in `dir`. Each must be
/// named by 16 lowercase hex characters (its content hash).
fn corrupt_backups(dir: &Path) -> Vec<std::path::PathBuf> {
    let prefix = format!("{CONFIG_FILE}.corrupt-");
    let backups: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            name.starts_with(&prefix)
        })
        .collect();
    for path in &backups {
        let name = path.file_name().unwrap().to_str().unwrap();
        let hash = &name[prefix.len()..];
        assert!(
            hash.len() == 16 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "backup not named by 16 lowercase hex characters: {name}"
        );
    }
    backups
}

/// What `fleet.config.json` in `dir` holds now; `None` once it's gone.
fn live_bytes(dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(dir.join(CONFIG_FILE)).ok()
}

#[test]
fn a_missing_file_loads_as_empty_without_a_backup() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(load_config_from(tmp.path()), json!({}));
    assert!(corrupt_backups(tmp.path()).is_empty());
}

#[test]
fn roundtrip_save_then_load() {
    let tmp = tempfile::tempdir().unwrap();
    let v = json!({"theme":"dark","apiKeys":{"openai":"sk-test"}});
    save_config_to(tmp.path(), &v).unwrap();
    assert_eq!(load_config_from(tmp.path()), v);
}

/// Temp files left in `dir`.
fn temp_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}

/// Reads `dir`'s live config over and over until stopped, as the app
/// does on every load, and lists each read that found it torn. Unix
/// only: there a rename replaces the file atomically even while a reader
/// has it open. On Windows an open reader can make the rename itself
/// fail, which is not what the test below asks.
#[cfg(unix)]
struct TornReader {
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    reads: std::thread::JoinHandle<Vec<String>>,
}

#[cfg(unix)]
impl TornReader {
    fn start(dir: std::sync::Arc<std::path::PathBuf>, filler_len: usize) -> Self {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = std::sync::Arc::clone(&done);
        let reads = std::thread::spawn(move || {
            let mut torn = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                let Ok(bytes) = std::fs::read(dir.join(CONFIG_FILE)) else {
                    torn.push("missing".to_string());
                    continue;
                };
                match serde_json::from_slice::<Value>(&bytes) {
                    Ok(cfg) if cfg["filler"].as_str().map(str::len) == Some(filler_len) => {}
                    _ => torn.push(format!("{} bytes", bytes.len())),
                }
            }
            torn
        });
        Self { done, reads }
    }

    fn stop(self) -> Vec<String> {
        self.done.store(true, Ordering::Relaxed);
        self.reads.join().unwrap()
    }
}

#[test]
fn concurrent_saves_all_succeed_and_the_live_file_always_parses() {
    use std::sync::Arc;

    // The privacy setters and the renderer's config_set can save at the
    // same time. Large enough that one write takes a while, so they
    // overlap.
    const FILLER: usize = 256 * 1024;
    let tmp = tempfile::tempdir().unwrap();
    let dir = Arc::new(tmp.path().to_path_buf());
    let filler = Arc::new("x".repeat(FILLER));
    save_config_to(&dir, &json!({ "writer": -1, "filler": *filler })).unwrap();

    #[cfg(unix)]
    let reader = TornReader::start(Arc::clone(&dir), FILLER);

    let writers: Vec<_> = (0..8)
        .map(|writer| {
            let (dir, filler) = (Arc::clone(&dir), Arc::clone(&filler));
            std::thread::spawn(move || {
                (0..12)
                    .map(|i| {
                        save_config_to(
                            &dir,
                            &json!({ "writer": writer, "i": i, "filler": *filler }),
                        )
                        .map_err(|e| e.to_string())
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let failed: Vec<String> = writers
        .into_iter()
        .flat_map(|w| w.join().unwrap())
        .filter_map(Result::err)
        .collect();
    #[cfg(unix)]
    let torn = reader.stop();

    assert!(failed.is_empty(), "saves that failed: {failed:?}");
    #[cfg(unix)]
    assert!(torn.is_empty(), "reads of a torn live file: {torn:?}");
    let cfg = load_config_from(&dir);
    assert_eq!(cfg["filler"].as_str().map(str::len), Some(FILLER));
    assert!(temp_files(&dir).is_empty(), "{:?}", temp_files(&dir));
    assert!(corrupt_backups(&dir).is_empty());
}

#[test]
fn a_failed_save_leaves_no_temp_file_and_the_old_file_whole() {
    let tmp = tempfile::tempdir().unwrap();
    // A folder where the live file should be: the write works, the rename
    // over it fails.
    let live = tmp.path().join(CONFIG_FILE);
    std::fs::create_dir(&live).unwrap();
    std::fs::write(live.join("keep"), "x").unwrap();

    assert!(save_config_to(tmp.path(), &json!({ "theme": "dark" })).is_err());

    assert!(
        temp_files(tmp.path()).is_empty(),
        "{:?}",
        temp_files(tmp.path())
    );
    assert_eq!(std::fs::read(live.join("keep")).unwrap(), b"x");
}

#[test]
fn a_save_never_writes_through_another_saves_temp_file() {
    // The old fixed temp name, as a save from another writer would be
    // filling it. Each save now has a temp file of its own.
    let tmp = tempfile::tempdir().unwrap();
    let other = tmp.path().join(format!("{CONFIG_FILE}.tmp"));
    std::fs::write(&other, "half-written").unwrap();

    save_config_to(tmp.path(), &json!({ "theme": "dark" })).unwrap();

    assert_eq!(std::fs::read(&other).unwrap(), b"half-written");
    assert_eq!(load_config_from(tmp.path()), json!({ "theme": "dark" }));
}

#[test]
fn update_config_keeps_every_change_from_two_writers_at_once() {
    use std::sync::Arc;

    // The privacy switches, the provider setters and the renderer's
    // config_set can all save at the same time. Each load-change-save
    // has to start from the one before it, or a change is lost.
    let tmp = tempfile::tempdir().unwrap();
    let dir = Arc::new(tmp.path().to_path_buf());
    let writers: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|key| {
            let dir = Arc::clone(&dir);
            std::thread::spawn(move || {
                for _ in 0..200 {
                    update_config(&dir, |cfg| {
                        let n = cfg[key].as_u64().unwrap_or(0);
                        cfg[key] = json!(n + 1);
                    })
                    .unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }

    let cfg = load_config_from(&dir);
    assert_eq!((&cfg["a"], &cfg["b"]), (&json!(200), &json!(200)), "{cfg}");
    assert!(temp_files(&dir).is_empty(), "{:?}", temp_files(&dir));
}

#[test]
fn update_config_leaves_a_file_it_cant_parse_as_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    // An opt-out cut short: a save over it would drop the opt-out, and
    // every other setting with it.
    let original = br#"{"theme": "dark", "telemetry": {"cloud_sync_enabled": false"#;
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    let mut ran = false;
    let err = update_config(tmp.path(), |cfg| {
        ran = true;
        cfg["theme"] = json!("light");
    })
    .unwrap_err();

    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData, "{err}");
    assert!(!ran, "the change never ran");
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&original[..]),
        "live file untouched"
    );
    assert!(
        temp_files(tmp.path()).is_empty(),
        "{:?}",
        temp_files(tmp.path())
    );
}

#[test]
fn update_config_leaves_a_file_it_cant_read_as_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    // A folder where the file belongs: it is there but can't be read.
    let live = tmp.path().join(CONFIG_FILE);
    std::fs::create_dir(&live).unwrap();
    std::fs::write(live.join("keep"), "x").unwrap();

    let mut ran = false;
    let err = update_config(tmp.path(), |_| ran = true).unwrap_err();

    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData, "{err}");
    assert!(!ran, "the change never ran");
    assert_eq!(std::fs::read(live.join("keep")).unwrap(), b"x");
    assert!(
        temp_files(tmp.path()).is_empty(),
        "{:?}",
        temp_files(tmp.path())
    );
}

#[cfg(unix)]
#[test]
fn update_config_leaves_a_file_without_read_permission_as_it_is() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(CONFIG_FILE);
    let original = br#"{"theme": "dark", "telemetry": {"cloud_sync_enabled": false}}"#;
    std::fs::write(&file, original).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&file).is_ok() {
        eprintln!("skipped: permissions don't stop this user's reads (root?)");
        return;
    }

    let err = update_config(tmp.path(), |cfg| cfg["theme"] = json!("light")).unwrap_err();

    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData, "{err}");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), original, "file untouched");
}

#[test]
fn the_renderers_save_keeps_the_saved_telemetry_choice() {
    let tmp = tempfile::tempdir().unwrap();
    save_config_to(
        tmp.path(),
        &json!({
            "theme": "dark",
            "userName": "Mira",
            "telemetry": {"cloud_sync_enabled": false, "posthog_enabled": false}
        }),
    )
    .unwrap();

    // A stale renderer copy, read before the user turned both off.
    replace_config_keeping_telemetry(
        tmp.path(),
        json!({
            "theme": "light",
            "launchOnStartup": true,
            "telemetry": {"cloud_sync_enabled": true, "posthog_enabled": true}
        }),
    )
    .unwrap();

    // The payload replaces the whole file, except the telemetry section.
    assert_eq!(
        load_config_from(tmp.path()),
        json!({
            "theme": "light",
            "launchOnStartup": true,
            "telemetry": {"cloud_sync_enabled": false, "posthog_enabled": false}
        })
    );
}

#[test]
fn the_renderers_save_cant_record_a_telemetry_choice() {
    // A saved `cloud_sync_enabled` counts as the user's answer to the
    // dashboard notice; only the privacy switches may write one.
    let tmp = tempfile::tempdir().unwrap();
    let payload = json!({"theme": "light", "telemetry": {"cloud_sync_enabled": true}});

    // No file yet...
    replace_config_keeping_telemetry(tmp.path(), payload.clone()).unwrap();
    assert_eq!(load_config_from(tmp.path()), json!({"theme": "light"}));

    // ...and a file without the section.
    save_config_to(tmp.path(), &json!({"theme": "dark"})).unwrap();
    replace_config_keeping_telemetry(tmp.path(), payload).unwrap();
    assert_eq!(load_config_from(tmp.path()), json!({"theme": "light"}));
}

#[test]
fn the_renderers_save_keeps_the_legacy_opt_out() {
    // A top-level `telemetryEnabled: false` still counts as a cloud sync
    // opt-out (cloud_choice_from), so the renderer's copy may neither
    // drop it nor change it, nor add one the file doesn't have.
    let tmp = tempfile::tempdir().unwrap();
    save_config_to(
        tmp.path(),
        &json!({"theme": "dark", "telemetryEnabled": false}),
    )
    .unwrap();

    for payload in [
        json!({"theme": "light"}),
        json!({"theme": "light", "telemetryEnabled": true}),
    ] {
        replace_config_keeping_telemetry(tmp.path(), payload).unwrap();
        assert_eq!(
            load_config_from(tmp.path()),
            json!({"theme": "light", "telemetryEnabled": false})
        );
        assert_eq!(saved_cloud_choice(tmp.path()), Some(false));
    }

    save_config_to(tmp.path(), &json!({"theme": "dark"})).unwrap();
    replace_config_keeping_telemetry(
        tmp.path(),
        json!({"theme": "light", "telemetryEnabled": false}),
    )
    .unwrap();
    assert_eq!(load_config_from(tmp.path()), json!({"theme": "light"}));
}

#[test]
fn the_setting_with_its_default_stays_private_to_this_module() {
    // cloud_sync_from answers `true` for a user who never chose: a caller
    // elsewhere could take that for a saved choice. The rest of the app
    // asks saved_cloud_choice or startup_cloud_decision. Whitespace
    // removed; the needles are built at run time, so this test never
    // matches itself.
    let source: String = include_str!("mod.rs").split_whitespace().collect();
    let name = ["cloud", "sync", "from"].join("_");
    assert!(
        source.contains(&format!("fn{name}(cfg:&Value)->bool{{")),
        "config.rs defines {name}"
    );
    for visibility in ["pub", "pub(crate)", "pub(super)", "pub(self)"] {
        assert!(
            !source.contains(&format!("{visibility}fn{name}(")),
            "{name} must stay private to config.rs"
        );
    }
}

#[test]
fn the_renderers_save_refuses_settings_that_are_not_an_object() {
    let tmp = tempfile::tempdir().unwrap();
    save_config_to(tmp.path(), &json!({"theme": "dark"})).unwrap();
    let before = live_bytes(tmp.path());

    for payload in [json!(null), json!([1, 2]), json!("theme")] {
        let err = replace_config_keeping_telemetry(tmp.path(), payload).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{err}");
    }
    assert_eq!(live_bytes(tmp.path()), before, "live file untouched");
}

#[test]
fn a_valid_file_loads_unchanged_without_a_backup() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join(CONFIG_FILE),
        r#"{"theme": "dark", "providers": {"a": 1}}"#,
    )
    .unwrap();
    assert_eq!(
        load_config_from(tmp.path()),
        json!({"theme": "dark", "providers": {"a": 1}})
    );
    assert!(corrupt_backups(tmp.path()).is_empty());
    assert!(tmp.path().join(CONFIG_FILE).exists());
}

#[test]
fn a_corrupt_file_is_backed_up_and_loads_as_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let original = br#"{"providers": {"a": 1},"#;
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    assert_eq!(load_config_from(tmp.path()), json!({}));
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&original[..]),
        "live file untouched"
    );
    let backups = corrupt_backups(tmp.path());
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), original);
    // Named by the first 16 hex characters of the bytes' SHA-256
    // (`printf '%s' '{"providers": {"a": 1},' | sha256sum`).
    assert_eq!(
        backups[0].file_name().unwrap(),
        "fleet.config.json.corrupt-16e4fbebb8eabfec"
    );
}

#[test]
fn a_file_that_is_not_an_object_is_backed_up_too() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join(CONFIG_FILE), "[1,2]").unwrap();

    assert_eq!(load_config_from(tmp.path()), json!({}));
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&b"[1,2]"[..]),
        "live file untouched"
    );
    let backups = corrupt_backups(tmp.path());
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), b"[1,2]");
}

#[test]
fn a_file_that_is_not_utf8_is_backed_up_too() {
    // JSON must be UTF-8, so these bytes are a corrupt config like any
    // other, not an unreadable file to leave for the next save.
    let tmp = tempfile::tempdir().unwrap();
    let original = b"{\"theme\": \"\xff\xfe\"}";
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    assert_eq!(load_config_from(tmp.path()), json!({}));
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&original[..]),
        "live file untouched"
    );
    let backups = corrupt_backups(tmp.path());
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), original);
}

#[test]
fn loading_the_same_corrupt_file_twice_keeps_one_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let original = br#"{"providers": {"a": 1},"#;
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    assert_eq!(load_config_from(tmp.path()), json!({}));
    assert_eq!(load_config_from(tmp.path()), json!({}));
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&original[..]),
        "live file untouched"
    );
    let backups = corrupt_backups(tmp.path());
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), original);
}

#[test]
fn a_changed_corrupt_file_gets_a_second_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let first = br#"{"providers": {"a": 1},"#;
    let second = br#"{"providers": {"a": 2},"#;
    std::fs::write(tmp.path().join(CONFIG_FILE), first).unwrap();
    assert_eq!(load_config_from(tmp.path()), json!({}));

    std::fs::write(tmp.path().join(CONFIG_FILE), second).unwrap();
    assert_eq!(load_config_from(tmp.path()), json!({}));
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&second[..]),
        "live file untouched"
    );
    let mut kept: Vec<Vec<u8>> = corrupt_backups(tmp.path())
        .iter()
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    kept.sort();
    assert_eq!(kept, [first.to_vec(), second.to_vec()]);
}

#[test]
fn a_valid_file_with_a_bom_loads_without_a_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let original = b"\xEF\xBB\xBF{\"theme\": \"dark\", \"providers\": {\"a\": 1}}";
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    assert_eq!(
        load_config_from(tmp.path()),
        json!({"theme": "dark", "providers": {"a": 1}})
    );
    assert!(corrupt_backups(tmp.path()).is_empty());
    assert_eq!(live_bytes(tmp.path()).as_deref(), Some(&original[..]));
}

#[test]
fn a_corrupt_file_with_a_bom_is_backed_up_whole() {
    let tmp = tempfile::tempdir().unwrap();
    let original = b"\xEF\xBB\xBF{\"providers\": {\"a\": 1},";
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    assert_eq!(load_config_from(tmp.path()), json!({}));
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&original[..]),
        "live file untouched"
    );
    let backups = corrupt_backups(tmp.path());
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), original, "BOM kept");
    // Named by the hash of the raw bytes, BOM included.
    assert_eq!(
        backups[0].file_name().unwrap(),
        "fleet.config.json.corrupt-421aca0a03c1d36a"
    );
}

#[test]
fn a_setter_leaves_a_corrupt_file_and_its_backup_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let original = br#"{"providers": {"a": 1},"#;
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    let err = persist_cloud_choice(tmp.path(), true).unwrap_err();

    assert!(
        err.starts_with("Couldn't save the cloud sync setting: "),
        "{err}"
    );
    // A save would drop every other setting: the file stays as it was,
    // for startup to handle, and its copy is kept.
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&original[..]),
        "live file untouched"
    );
    let backups = corrupt_backups(tmp.path());
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), original);
}

#[test]
fn the_load_status_says_what_was_found() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(CONFIG_FILE);
    assert_eq!(
        load_config_with_status(tmp.path()),
        (json!({}), ConfigLoad::Missing)
    );

    std::fs::write(&file, b"\xEF\xBB\xBF{\"theme\": \"dark\"}").unwrap();
    assert_eq!(
        load_config_with_status(tmp.path()),
        (json!({"theme": "dark"}), ConfigLoad::Ok)
    );

    std::fs::write(&file, "{\"theme\": ").unwrap();
    assert_eq!(
        load_config_with_status(tmp.path()),
        (json!({}), ConfigLoad::Corrupt)
    );
    std::fs::write(&file, "[1,2]").unwrap();
    assert_eq!(
        load_config_with_status(tmp.path()),
        (json!({}), ConfigLoad::Corrupt)
    );

    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert_eq!(
        load_config_with_status(tmp.path()),
        (json!({}), ConfigLoad::Unreadable)
    );
}

#[test]
fn a_corrupt_config_keeps_sync_off_and_saves_the_opt_out() {
    let tmp = tempfile::tempdir().unwrap();
    // An opt-out cut short: the saved choice can't be read back.
    let original = br#"{"telemetry": {"cloud_sync_enabled": false"#;
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    assert!(
        !startup_cloud_decision(tmp.path()),
        "a corrupt config keeps sync off"
    );

    // The opt-out is saved, so later launches stay off as well...
    let cfg: Value = serde_json::from_slice(&live_bytes(tmp.path()).unwrap()).unwrap();
    assert_eq!(
        cfg["telemetry"]["cloud_sync_enabled"],
        json!(false),
        "{cfg}"
    );
    assert!(
        !startup_cloud_decision(tmp.path()),
        "the next launch stays off"
    );
    // ...and the corrupt bytes are still kept, as a copy: a file that
    // could be read is never moved aside.
    let backups = corrupt_backups(tmp.path());
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), original);
    assert!(unreadable_asides(tmp.path()).is_empty());
}

/// The `fleet.config.json.unreadable-*` files in `dir`, each named by
/// a time in Unix ms, maybe with `-<n>` added.
fn unreadable_asides(dir: &Path) -> Vec<std::path::PathBuf> {
    let prefix = format!("{CONFIG_FILE}.unreadable-");
    let asides: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            name.starts_with(&prefix)
        })
        .collect();
    for path in &asides {
        let name = path.file_name().unwrap().to_str().unwrap();
        let suffix = &name[prefix.len()..];
        assert!(
            suffix
                .split('-')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())),
            "aside not named by a time: {name}"
        );
    }
    asides
}

#[test]
fn an_unreadable_config_keeps_sync_off() {
    let tmp = tempfile::tempdir().unwrap();
    // A folder where the file belongs: it is there but can't be read. A
    // folder is never moved aside, and nothing can replace it, so the
    // opt-out can't be saved either.
    std::fs::create_dir(tmp.path().join(CONFIG_FILE)).unwrap();

    assert!(!startup_cloud_decision(tmp.path()));
    assert!(
        tmp.path().join(CONFIG_FILE).is_dir(),
        "the save failed, and sync still stays off"
    );
    assert!(
        unreadable_asides(tmp.path()).is_empty(),
        "a folder is never moved"
    );
    assert!(corrupt_backups(tmp.path()).is_empty());
    assert!(
        temp_files(tmp.path()).is_empty(),
        "{:?}",
        temp_files(tmp.path())
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_config_is_moved_aside_and_gets_the_opt_out() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(CONFIG_FILE);
    let original = br#"{"theme": "dark", "telemetry": {"cloud_sync_enabled": false}}"#;
    std::fs::write(&file, original).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&file).is_ok() {
        eprintln!("skipped: permissions don't stop this user's reads (root?)");
        return;
    }

    assert!(!startup_cloud_decision(tmp.path()));

    // The opt-out took the file's place...
    let cfg = load_config_from(tmp.path());
    assert_eq!(
        cfg["telemetry"]["cloud_sync_enabled"],
        json!(false),
        "{cfg}"
    );
    // ...and the unreadable file is kept whole beside it, mode and all.
    let asides = unreadable_asides(tmp.path());
    assert_eq!(asides.len(), 1, "{asides:?}");
    let kept = std::fs::metadata(&asides[0]).unwrap();
    assert_eq!(kept.len(), original.len() as u64);
    assert_eq!(kept.permissions().mode() & 0o777, 0o000, "mode kept");
    std::fs::set_permissions(&asides[0], std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(std::fs::read(&asides[0]).unwrap(), original);
}

/// Makes `dir`'s `fleet.config.json` a link to a folder, which nobody
/// can read, root included, and which isn't a folder itself. Returns the
/// folder.
#[cfg(unix)]
fn link_to_a_folder(dir: &Path) -> std::path::PathBuf {
    let target = dir.join("elsewhere");
    std::fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, dir.join(CONFIG_FILE)).unwrap();
    target
}

#[cfg(unix)]
#[test]
fn an_unreadable_link_is_moved_aside_and_its_folder_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let target = link_to_a_folder(tmp.path());

    assert!(!startup_cloud_decision(tmp.path()));

    let cfg = load_config_from(tmp.path());
    assert_eq!(
        cfg["telemetry"]["cloud_sync_enabled"],
        json!(false),
        "{cfg}"
    );
    let asides = unreadable_asides(tmp.path());
    assert_eq!(asides.len(), 1, "{asides:?}");
    assert_eq!(
        std::fs::read_link(&asides[0]).unwrap(),
        target,
        "the link itself was moved"
    );
    assert!(target.is_dir(), "the folder stays where it was");
}

#[cfg(unix)]
#[test]
fn the_opt_out_is_on_disk_before_an_unreadable_config_is_moved_aside() {
    let tmp = tempfile::tempdir().unwrap();
    let target = link_to_a_folder(tmp.path());
    let live = tmp.path().join(CONFIG_FILE);

    let mut in_place_while_writing = None;
    let open = decide_cloud_at_startup(tmp.path(), |path, bytes| {
        in_place_while_writing = Some(std::fs::read_link(&live).ok());
        write_synced(path, bytes)
    });

    assert!(!open);
    assert_eq!(
        in_place_while_writing,
        Some(Some(target.clone())),
        "nothing is moved until the opt-out is written"
    );
    let cfg = load_config_from(tmp.path());
    assert_eq!(
        cfg["telemetry"]["cloud_sync_enabled"],
        json!(false),
        "{cfg}"
    );
    let asides = unreadable_asides(tmp.path());
    assert_eq!(asides.len(), 1, "{asides:?}");
    assert_eq!(std::fs::read_link(&asides[0]).unwrap(), target);
    assert!(
        temp_files(tmp.path()).is_empty(),
        "{:?}",
        temp_files(tmp.path())
    );
}

#[cfg(unix)]
#[test]
fn a_failed_opt_out_write_leaves_an_unreadable_config_where_it_was() {
    let tmp = tempfile::tempdir().unwrap();
    let target = link_to_a_folder(tmp.path());
    let live = tmp.path().join(CONFIG_FILE);

    let mut in_place_while_writing = None;
    let open = decide_cloud_at_startup(tmp.path(), |_, _| {
        in_place_while_writing = Some(std::fs::read_link(&live).ok());
        Err(std::io::Error::other("disk full"))
    });

    assert!(!open, "sync stays off for this launch");
    assert_eq!(
        in_place_while_writing,
        Some(Some(target.clone())),
        "nothing is moved until the opt-out is written"
    );
    assert_eq!(
        std::fs::read_link(&live).unwrap(),
        target,
        "still in place, so the next launch doesn't take it for a new install"
    );
    assert!(unreadable_asides(tmp.path()).is_empty());
    assert!(
        temp_files(tmp.path()).is_empty(),
        "{:?}",
        temp_files(tmp.path())
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_config_is_put_back_when_the_opt_out_cant_take_its_place() {
    let tmp = tempfile::tempdir().unwrap();
    let target = link_to_a_folder(tmp.path());

    // The write reports success but leaves no file, so the rename into
    // place fails after the move aside.
    let open = decide_cloud_at_startup(tmp.path(), |_, _| Ok(()));

    assert!(!open, "sync stays off for this launch");
    assert_eq!(
        std::fs::read_link(tmp.path().join(CONFIG_FILE)).unwrap(),
        target,
        "put back, so the next launch doesn't take it for a new install"
    );
    assert!(unreadable_asides(tmp.path()).is_empty());
    assert!(
        temp_files(tmp.path()).is_empty(),
        "{:?}",
        temp_files(tmp.path())
    );
}

#[test]
fn a_failed_opt_out_write_leaves_a_corrupt_config_and_its_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let original = br#"{"telemetry": {"cloud_sync_enabled": false"#;
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();

    // The write fails part-way, as on a full disk: its temp file is
    // already there, half filled.
    let open = decide_cloud_at_startup(tmp.path(), |path, bytes| {
        std::fs::write(path, &bytes[..bytes.len() / 2])?;
        Err(std::io::Error::other("disk full"))
    });

    assert!(!open, "sync stays off for this launch");
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&original[..]),
        "still in place"
    );
    let backups = corrupt_backups(tmp.path());
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), original);
    assert!(
        temp_files(tmp.path()).is_empty(),
        "{:?}",
        temp_files(tmp.path())
    );
}

#[test]
fn an_aside_name_never_replaces_an_earlier_one() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(
        free_aside_name(tmp.path(), 42),
        "fleet.config.json.unreadable-42"
    );
    std::fs::write(tmp.path().join("fleet.config.json.unreadable-42"), "kept").unwrap();
    std::fs::write(tmp.path().join("fleet.config.json.unreadable-42-1"), "kept").unwrap();
    assert_eq!(
        free_aside_name(tmp.path(), 42),
        "fleet.config.json.unreadable-42-2"
    );
}

#[test]
fn a_temp_file_is_stale_only_when_another_run_left_it_long_ago() {
    let now = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let ago = |secs: u64| now - Duration::from_secs(secs);
    let own_pid = 4242;
    let cases = [
        // This run's own, however old: it may be filling it.
        ("fleet.config.json.4242.0.tmp", ago(60 * 60), false),
        // Another run's, 11 minutes old.
        ("fleet.config.json.4243.7.tmp", ago(11 * 60), true),
        // Another run's, 1 minute old: that run may still be saving.
        ("fleet.config.json.4243.7.tmp", ago(60), false),
        // Older than 10 minutes, not 10 minutes exactly.
        ("fleet.config.json.4243.7.tmp", ago(10 * 60), false),
        // A time after now (the clock moved back): no age to go by.
        (
            "fleet.config.json.4243.7.tmp",
            now + Duration::from_secs(60),
            false,
        ),
        // The old fixed name, from before each save had its own.
        ("fleet.config.json.tmp", ago(60 * 60), true),
        ("fleet.config.json.tmp", ago(60), false),
        // The live file, the kept copies, and names not of this shape.
        ("fleet.config.json", ago(60 * 60), false),
        (
            "fleet.config.json.corrupt-16e4fbebb8eabfec",
            ago(60 * 60),
            false,
        ),
        (
            "fleet.config.json.unreadable-1700000000000",
            ago(60 * 60),
            false,
        ),
        ("fleet.config.json.4243.tmp", ago(60 * 60), false),
        ("fleet.config.json.+4243.7.tmp", ago(60 * 60), false),
        ("fleet.config.json.backup.7.tmp", ago(60 * 60), false),
        ("other.json.4243.7.tmp", ago(60 * 60), false),
    ];
    for (name, modified, stale) in cases {
        assert_eq!(
            is_stale_temp(name, modified, now, own_pid),
            stale,
            "{name} at {:?} ago",
            now.duration_since(modified).ok()
        );
    }
}

#[test]
fn the_startup_sweep_removes_only_stale_temp_files() {
    let tmp = tempfile::tempdir().unwrap();
    let long_ago = SystemTime::now() - Duration::from_secs(60 * 60);
    let other_pid = std::process::id().wrapping_add(1);
    let own = format!("{CONFIG_FILE}.{}.0.tmp", std::process::id());
    let stale = format!("{CONFIG_FILE}.{other_pid}.0.tmp");
    let fresh = format!("{CONFIG_FILE}.{other_pid}.1.tmp");
    let legacy = format!("{CONFIG_FILE}.tmp");
    let kept_copy = format!("{CONFIG_FILE}.corrupt-16e4fbebb8eabfec");
    let live = CONFIG_FILE.to_string();
    for (name, old) in [
        (&own, true),
        (&stale, true),
        (&fresh, false),
        (&legacy, true),
        (&kept_copy, true),
        (&live, true),
    ] {
        let path = tmp.path().join(name);
        std::fs::write(&path, "{}").unwrap();
        if old {
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        }
    }

    assert_eq!(sweep_stale_temp_files(tmp.path()), 2);

    let mut left: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let mut kept = vec![own, fresh, kept_copy, live];
    kept.sort();
    assert_eq!(left, kept);
}

#[test]
fn a_missing_config_keeps_sync_off_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(
        !startup_cloud_decision(tmp.path()),
        "a new install waits for the onboarding notice"
    );
    assert!(
        !tmp.path().join(CONFIG_FILE).exists(),
        "a new install saves no choice"
    );
}

/// The startup decision for a readable `fleet.config.json` holding
/// `cfg`, which it must leave as it was.
fn decide_on(cfg: &Value) -> bool {
    let tmp = tempfile::tempdir().unwrap();
    save_config_to(tmp.path(), cfg).unwrap();
    let open = startup_cloud_decision(tmp.path());
    assert_eq!(&load_config_from(tmp.path()), cfg, "left as it was");
    open
}

#[test]
fn a_config_with_no_choice_before_onboarding_keeps_sync_off() {
    assert!(!decide_on(&json!({"theme": "dark"})));
    assert!(!decide_on(
        &json!({"userName": "Mira", "onboardingComplete": false})
    ));
    assert!(!decide_on(&json!({"onboardingComplete": "true"})));
}

#[test]
fn an_onboarded_config_with_no_choice_keeps_sync_off() {
    // Finished onboarding before it asked about dashboard sync, or
    // marked finished by the renderer from its old localStorage marker:
    // the renderer asks once (DashboardSyncNotice), and sync waits for
    // the answer.
    assert!(!decide_on(
        &json!({"theme": "dark", "onboardingComplete": true})
    ));
    // A value that isn't a bool is no choice.
    assert!(!decide_on(&json!({
        "telemetry": {"cloud_sync_enabled": "true"},
        "onboardingComplete": true
    })));
    // The old switch's `true` was never a choice: that switch was never
    // read and defaulted to on...
    assert!(!decide_on(
        &json!({"onboardingComplete": true, "telemetryEnabled": true})
    ));
    // ...but its `false` is an opt-out.
    assert!(!decide_on(
        &json!({"onboardingComplete": true, "telemetryEnabled": false})
    ));
}

#[test]
fn a_saved_opt_in_opens_sync_whether_or_not_onboarding_is_finished() {
    assert!(decide_on(
        &json!({"telemetry": {"cloud_sync_enabled": true}})
    ));
    assert!(decide_on(&json!({
        "telemetry": {"cloud_sync_enabled": true},
        "onboardingComplete": false
    })));
    assert!(decide_on(&json!({
        "telemetry": {"cloud_sync_enabled": true},
        "onboardingComplete": true
    })));
    // A saved choice wins over the old switch.
    assert!(decide_on(&json!({
        "telemetry": {"cloud_sync_enabled": true},
        "telemetryEnabled": false
    })));
}

#[test]
fn a_saved_opt_out_keeps_sync_off_whether_or_not_onboarding_is_finished() {
    assert!(!decide_on(&json!({
        "telemetry": {"cloud_sync_enabled": false},
        "onboardingComplete": true
    })));
    assert!(!decide_on(
        &json!({"telemetry": {"cloud_sync_enabled": false}})
    ));
}

#[test]
fn the_saved_choice_is_the_switch_or_an_old_opt_out() {
    let none: [Value; 6] = [
        json!({}),
        json!({"onboardingComplete": true}),
        json!({"telemetry": {"cloud_sync_enabled": null}}),
        json!({"telemetry": {"cloud_sync_enabled": "false"}}),
        json!({"telemetry": "off"}),
        json!({"telemetryEnabled": true}),
    ];
    for cfg in none {
        assert_eq!(cloud_choice_from(&cfg), None, "{cfg}");
    }
    assert_eq!(
        cloud_choice_from(&json!({"telemetry": {"cloud_sync_enabled": true}})),
        Some(true)
    );
    assert_eq!(
        cloud_choice_from(&json!({"telemetry": {"cloud_sync_enabled": false}})),
        Some(false)
    );
    assert_eq!(
        cloud_choice_from(&json!({"telemetryEnabled": false})),
        Some(false)
    );
    assert_eq!(
        cloud_choice_from(&json!({
            "telemetry": {"cloud_sync_enabled": true},
            "telemetryEnabled": false
        })),
        Some(true)
    );
}

#[test]
fn the_saved_choice_of_a_broken_config_is_off_and_reading_it_saves_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let original = br#"{"telemetry": {"cloud_sync_enabled": true}"#;
    std::fs::write(tmp.path().join(CONFIG_FILE), original).unwrap();
    assert_eq!(saved_cloud_choice(tmp.path()), Some(false));
    assert_eq!(
        live_bytes(tmp.path()).as_deref(),
        Some(&original[..]),
        "nothing saved"
    );

    let unreadable = tempfile::tempdir().unwrap();
    std::fs::create_dir(unreadable.path().join(CONFIG_FILE)).unwrap();
    assert_eq!(saved_cloud_choice(unreadable.path()), Some(false));
}

#[test]
fn the_saved_choice_of_a_missing_or_readable_config_is_what_it_holds() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(saved_cloud_choice(tmp.path()), None);
    assert!(!tmp.path().join(CONFIG_FILE).exists(), "nothing saved");

    save_config_to(tmp.path(), &json!({"onboardingComplete": true})).unwrap();
    assert_eq!(saved_cloud_choice(tmp.path()), None);
    save_config_to(
        tmp.path(),
        &json!({"telemetry": {"cloud_sync_enabled": true}}),
    )
    .unwrap();
    assert_eq!(saved_cloud_choice(tmp.path()), Some(true));
    save_config_to(
        tmp.path(),
        &json!({"telemetry": {"cloud_sync_enabled": false}}),
    )
    .unwrap();
    assert_eq!(saved_cloud_choice(tmp.path()), Some(false));
    save_config_to(tmp.path(), &json!({"telemetryEnabled": false})).unwrap();
    assert_eq!(saved_cloud_choice(tmp.path()), Some(false));
}

#[test]
fn routing_section_round_trip() {
    let mut cfg = json!({});
    let mut r = RoutingConfig {
        enabled: true,
        active_decision_router: "notdiamond".into(),
        active_proxy_gateway: "weave".into(),
        ..Default::default()
    };
    r.connected_routers.insert(
        "notdiamond".into(),
        ConnectedRouter {
            connected: true,
            metadata: json!({ "workspace_id": "ws_1" }),
        },
    );
    routing_set(&mut cfg, &r);

    let back = routing_from(&cfg);
    assert!(back.enabled);
    assert_eq!(back.active_decision_router, "notdiamond");
    assert_eq!(back.active_proxy_gateway, "weave");
    assert!(back.connected_routers.contains_key("notdiamond"));
    assert_eq!(
        back.connected_routers["notdiamond"].metadata,
        json!({ "workspace_id": "ws_1" })
    );
}

#[test]
fn routing_section_defaults_when_missing() {
    let cfg = json!({ "theme": "dark" });
    let r = routing_from(&cfg);
    assert!(!r.enabled);
    assert_eq!(r.active_decision_router, "builtin");
    assert_eq!(r.active_proxy_gateway, "none-proxy");
    assert!(r.connected_routers.is_empty());
}

#[test]
fn routing_section_defaults_when_corrupt() {
    let cfg = json!({ "routing": "not an object" });
    let r = routing_from(&cfg);
    assert!(!r.enabled);
    assert_eq!(r.active_decision_router, "builtin");
}

#[test]
fn providers_section_round_trip() {
    let mut cfg = json!({});
    let mut p = ProvidersConfig {
        ollama_base_url: Some("http://192.168.1.50:11434".into()),
        enabled_agents: vec!["claude-code".into(), "kimi-code".into()],
        ..Default::default()
    };
    p.connected.insert("openai".into(), true);
    p.connected.insert("perplexity".into(), true);
    p.enabled_models
        .insert("openai".into(), vec!["o3".into(), "gpt-4o".into()]);

    providers_set(&mut cfg, &p);
    let back = providers_from(&cfg);
    assert_eq!(
        back.ollama_base_url.as_deref(),
        Some("http://192.168.1.50:11434")
    );
    assert_eq!(back.enabled_agents, vec!["claude-code", "kimi-code"]);
    assert_eq!(back.connected.get("openai"), Some(&true));
    assert_eq!(back.connected.get("perplexity"), Some(&true));
    assert_eq!(
        back.enabled_models.get("openai").map(Vec::as_slice),
        Some(["o3".to_string(), "gpt-4o".to_string()].as_slice())
    );
}

#[test]
fn providers_section_defaults_when_missing() {
    let cfg = json!({ "theme": "dark" });
    let p = providers_from(&cfg);
    assert!(p.connected.is_empty());
    assert!(p.enabled_models.is_empty());
    assert!(p.ollama_base_url.is_none());
    assert!(p.enabled_agents.is_empty());
}

#[test]
fn providers_config_round_trips_cloud_base_url() {
    let json =
        serde_json::json!({ "providers": { "ollama_cloud_base_url": "https://ollama.com" } });
    let p = providers_from(&json);
    assert_eq!(
        p.ollama_cloud_base_url.as_deref(),
        Some("https://ollama.com")
    );
    let def = ProvidersConfig::default();
    assert!(def.ollama_cloud_base_url.is_none());
}

#[test]
fn providers_section_defaults_when_corrupt() {
    let cfg = json!({ "providers": "not an object" });
    let p = providers_from(&cfg);
    assert!(p.connected.is_empty());
    assert!(p.enabled_models.is_empty());
}

#[test]
fn telemetry_section_round_trip() {
    let mut cfg = json!({});
    let t = TelemetryConfig {
        posthog_enabled: true,
        posthog_enabled_at: Some(1_700_000_000_000),
        ..Default::default()
    };
    telemetry_set(&mut cfg, &t);
    let back = telemetry_from(&cfg);
    assert!(back.posthog_enabled);
    assert_eq!(back.posthog_enabled_at, Some(1_700_000_000_000));
}

#[test]
fn telemetry_section_defaults_when_missing() {
    let cfg = json!({ "theme": "dark" });
    let t = telemetry_from(&cfg);
    assert!(!t.posthog_enabled);
    assert!(t.posthog_enabled_at.is_none());
}

#[test]
fn telemetry_section_defaults_when_corrupt() {
    let cfg = json!({ "telemetry": "not an object" });
    let t = telemetry_from(&cfg);
    assert!(!t.posthog_enabled);
}

#[test]
fn telemetry_and_other_sections_coexist() {
    // The three top-level sections (routing, providers, telemetry)
    // must round-trip independently from the same Value.
    let mut cfg = json!({});
    let r = RoutingConfig {
        enabled: true,
        ..Default::default()
    };
    routing_set(&mut cfg, &r);
    let p = ProvidersConfig {
        enabled_agents: vec!["claude-code".into()],
        ..Default::default()
    };
    providers_set(&mut cfg, &p);
    let t = TelemetryConfig {
        posthog_enabled: true,
        posthog_enabled_at: Some(42),
        ..Default::default()
    };
    telemetry_set(&mut cfg, &t);

    assert!(routing_from(&cfg).enabled);
    assert_eq!(
        providers_from(&cfg).enabled_agents,
        vec!["claude-code".to_string()]
    );
    assert!(telemetry_from(&cfg).posthog_enabled);
    assert_eq!(telemetry_from(&cfg).posthog_enabled_at, Some(42));
}

#[test]
fn cloud_sync_falls_back_to_the_default_when_unset_or_not_a_bool() {
    assert_eq!(cloud_sync_from(&json!({})), CLOUD_SYNC_DEFAULT);
    assert_eq!(cloud_sync_from(&Value::Null), CLOUD_SYNC_DEFAULT);
    assert_eq!(cloud_sync_from(&json!("on")), CLOUD_SYNC_DEFAULT);
    assert_eq!(
        cloud_sync_from(&json!({"telemetry": {"cloud_sync_enabled": null}})),
        CLOUD_SYNC_DEFAULT
    );
    assert_eq!(
        cloud_sync_from(&json!({"telemetry": {"cloud_sync_enabled": "true"}})),
        CLOUD_SYNC_DEFAULT
    );
}

#[test]
fn sync_is_on_unless_the_user_turned_it_off() {
    assert!(cloud_sync_from(&json!({})), "on for a user who never chose");
    assert!(
        !cloud_sync_from(&json!({"telemetry": {"cloud_sync_enabled": false}})),
        "an explicit opt-out"
    );
    assert!(
        !cloud_sync_from(&json!({"telemetryEnabled": false})),
        "an opt-out from the old switch"
    );
}

#[test]
fn cloud_sync_honours_the_saved_choice() {
    assert!(cloud_sync_from(
        &json!({"telemetry": {"cloud_sync_enabled": true}})
    ));
    assert!(!cloud_sync_from(
        &json!({"telemetry": {"cloud_sync_enabled": false}})
    ));
}

#[test]
fn cloud_sync_honours_an_old_explicit_opt_out() {
    assert!(!cloud_sync_from(&json!({"telemetryEnabled": false})));
    // The old switch was never read and defaulted to on, so `true`
    // there is not a choice the user made.
    assert_eq!(
        cloud_sync_from(&json!({"telemetryEnabled": true})),
        CLOUD_SYNC_DEFAULT
    );
}

#[test]
fn saved_cloud_sync_choice_wins_over_the_old_flag() {
    assert!(cloud_sync_from(&json!({
        "telemetry": {"cloud_sync_enabled": true},
        "telemetryEnabled": false
    })));
}

#[test]
fn telemetry_set_merges_into_the_saved_section() {
    let mut cfg = json!({
        "theme": "dark",
        "telemetry": {"future_flag": 1, "posthog_enabled_at": 42}
    });
    let t = TelemetryConfig {
        posthog_enabled: true,
        ..Default::default()
    };
    telemetry_set(&mut cfg, &t);
    // Unknown keys stay; `None` fields neither write `null` nor remove
    // a saved value.
    assert_eq!(
        cfg,
        json!({
            "theme": "dark",
            "telemetry": {"future_flag": 1, "posthog_enabled_at": 42, "posthog_enabled": true}
        })
    );
}

#[test]
fn posthog_toggle_keeps_the_cloud_sync_choice() {
    // persist_posthog_choice reads the telemetry section into
    // TelemetryConfig and merges the struct back.
    let mut cfg = json!({
        "telemetry": {"cloud_sync_enabled": true, "cloud_sync_enabled_at": 42}
    });
    let mut t = telemetry_from(&cfg);
    t.posthog_enabled = true;
    telemetry_set(&mut cfg, &t);
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled"], json!(true));
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled_at"], json!(42));
}

#[test]
fn persisting_the_cloud_choice_writes_the_key() {
    let tmp = tempfile::tempdir().unwrap();
    // Sync is on by default, so an opt-in needs an earlier opt-out.
    save_config_to(
        tmp.path(),
        &json!({"theme": "dark", "telemetry": {"cloud_sync_enabled": false}}),
    )
    .unwrap();

    persist_cloud_choice(tmp.path(), true).unwrap();
    let cfg = load_config_from(tmp.path());
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled"], json!(true));
    assert!(
        cfg["telemetry"]["cloud_sync_enabled_at"].is_i64(),
        "first opt-in stamped: {cfg}"
    );
    assert_eq!(cfg["theme"], json!("dark"), "other settings kept");
    let first_opt_in = cfg["telemetry"]["cloud_sync_enabled_at"].clone();

    persist_cloud_choice(tmp.path(), false).unwrap();
    let cfg = load_config_from(tmp.path());
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled"], json!(false));
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled_at"], first_opt_in);

    // Opting in again keeps the first opt-in time.
    persist_cloud_choice(tmp.path(), true).unwrap();
    let cfg = load_config_from(tmp.path());
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled"], json!(true));
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled_at"], first_opt_in);
}

#[test]
fn keeping_sync_on_saves_the_choice_without_an_opt_in_time() {
    // The dashboard question's "Keep it on" saves an explicit choice.
    // The saved setting was already on (the default), so it isn't an
    // opt-in, even though the gate opens only then: only turning a saved
    // opt-out back on is stamped.
    let tmp = tempfile::tempdir().unwrap();
    save_config_to(tmp.path(), &json!({"theme": "dark"})).unwrap();

    persist_cloud_choice(tmp.path(), true).unwrap();
    let cfg = load_config_from(tmp.path());
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled"], json!(true));
    assert_eq!(cfg["telemetry"].get("cloud_sync_enabled_at"), None, "{cfg}");
    assert_eq!(cfg["theme"], json!("dark"), "other settings kept");
}

#[test]
fn persisting_the_cloud_choice_reports_a_failed_save() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a-file");
    std::fs::write(&file, "not a folder").unwrap();
    // The settings folder would have to live under a regular file.
    let err = persist_cloud_choice(&file.join("settings"), false).unwrap_err();
    assert!(
        err.starts_with("Couldn't save the cloud sync setting: "),
        "{err}"
    );
}

#[test]
fn persisting_the_posthog_choice_writes_the_key() {
    let tmp = tempfile::tempdir().unwrap();
    save_config_to(
        tmp.path(),
        &json!({"theme": "dark", "telemetry": {"cloud_sync_enabled": false}}),
    )
    .unwrap();

    persist_posthog_choice(tmp.path(), true).unwrap();
    let cfg = load_config_from(tmp.path());
    assert_eq!(cfg["telemetry"]["posthog_enabled"], json!(true));
    assert!(
        cfg["telemetry"]["posthog_enabled_at"].is_i64(),
        "first opt-in stamped: {cfg}"
    );
    assert_eq!(
        cfg["telemetry"]["cloud_sync_enabled"],
        json!(false),
        "cloud choice kept"
    );
    assert_eq!(cfg["theme"], json!("dark"), "other settings kept");
    let first_opt_in = cfg["telemetry"]["posthog_enabled_at"].clone();

    persist_posthog_choice(tmp.path(), false).unwrap();
    let mut cfg = load_config_from(tmp.path());
    assert_eq!(cfg["telemetry"]["posthog_enabled"], json!(false));
    assert_eq!(cfg["telemetry"]["posthog_enabled_at"], first_opt_in);
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled"], json!(false));

    // Opting in again keeps the first opt-in time. A stamp no clock
    // would write shows a fresh one even within the same millisecond.
    cfg["telemetry"]["posthog_enabled_at"] = json!(42);
    save_config_to(tmp.path(), &cfg).unwrap();
    persist_posthog_choice(tmp.path(), true).unwrap();
    let cfg = load_config_from(tmp.path());
    assert_eq!(cfg["telemetry"]["posthog_enabled"], json!(true));
    assert_eq!(cfg["telemetry"]["posthog_enabled_at"], json!(42));
    assert_eq!(cfg["telemetry"]["cloud_sync_enabled"], json!(false));
}

#[test]
fn a_malformed_telemetry_field_does_not_cost_the_cloud_choice() {
    let tmp = tempfile::tempdir().unwrap();
    save_config_to(
        tmp.path(),
        &json!({"telemetry": {"posthog_enabled": "yes", "cloud_sync_enabled": false}}),
    )
    .unwrap();

    persist_posthog_choice(tmp.path(), true).unwrap();
    let cfg = load_config_from(tmp.path());
    assert_eq!(
        cfg["telemetry"]["cloud_sync_enabled"],
        json!(false),
        "{cfg}"
    );
    assert_eq!(cfg["telemetry"]["posthog_enabled"], json!(true), "{cfg}");
}

#[test]
fn persisting_the_posthog_choice_reports_a_failed_save() {
    let tmp = tempfile::tempdir().unwrap();
    // A folder where the config file belongs can't be replaced by one.
    std::fs::create_dir(tmp.path().join(CONFIG_FILE)).unwrap();
    let err = persist_posthog_choice(tmp.path(), false).unwrap_err();
    assert!(
        err.starts_with("Couldn't save the product analytics setting: "),
        "{err}"
    );
}

#[test]
fn providers_round_trip_cloudflare_account_id() {
    let mut cfg = json!({});
    let p = ProvidersConfig {
        cloudflare_account_id: Some("acc_123".into()),
        ..ProvidersConfig::default()
    };
    providers_set(&mut cfg, &p);
    let back = providers_from(&cfg);
    assert_eq!(back.cloudflare_account_id.as_deref(), Some("acc_123"));
}

#[test]
fn providers_default_cloudflare_account_id_is_none() {
    assert!(ProvidersConfig::default().cloudflare_account_id.is_none());
}

#[test]
fn attribution_defaults_on() {
    assert!(git_attribution_from(&json!({})));
}

#[test]
fn attribution_respects_false() {
    assert!(!git_attribution_from(&json!({"gitAttribution": false})));
}

#[test]
fn attribution_ignores_non_boolean_values() {
    assert!(git_attribution_from(&json!({"gitAttribution": "false"})));
    assert!(git_attribution_from(&json!({"gitAttribution": 0})));
    assert!(git_attribution_from(&json!({"gitAttribution": null})));
}

#[test]
fn attribution_opt_out_survives_save_and_reload() {
    let tmp = tempfile::tempdir().unwrap();
    save_config_to(
        tmp.path(),
        &json!({"theme": "dark", "gitAttribution": false}),
    )
    .unwrap();
    assert!(!git_attribution_from(&load_config_from(tmp.path())));
}

#[test]
fn providers_and_routing_coexist_in_same_config() {
    // Sanity check that the two sections don't clobber each other —
    // both round-trip cleanly out of the same Value.
    let mut cfg = json!({});
    let mut r = RoutingConfig {
        enabled: true,
        ..Default::default()
    };
    r.connected_routers.insert(
        "weave".into(),
        ConnectedRouter {
            connected: true,
            metadata: json!({}),
        },
    );
    routing_set(&mut cfg, &r);
    let mut p = ProvidersConfig::default();
    p.connected.insert("openai".into(), true);
    providers_set(&mut cfg, &p);

    let r_back = routing_from(&cfg);
    let p_back = providers_from(&cfg);
    assert!(r_back.enabled);
    assert_eq!(
        r_back.connected_routers.get("weave").map(|c| c.connected),
        Some(true)
    );
    assert_eq!(p_back.connected.get("openai"), Some(&true));
}
