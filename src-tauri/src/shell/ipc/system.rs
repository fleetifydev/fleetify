//! Links, files and folders opened in the OS, editors, the clipboard and the
//! file dialogs.

// ── shell ─────────────────────────────────────────────────────────
/// What the renderer is told for a link `shell_open_external` won't open:
/// anything but a web or email link (see `fleetify_backend::open_external`).
const LINK_REFUSED: &str = "This link can't be opened: only web and email links are supported.";

#[tauri::command]
pub async fn shell_open_external(url: String) -> serde_json::Value {
    use fleetify_backend::open_external::{open_url, OpenError};
    match open_url(&url) {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(OpenError::Rejected(_)) => serde_json::json!({ "ok": false, "error": LINK_REFUSED }),
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
    }
}

/// What the renderer is told for a path `shell_open_path` won't open.
const PATH_REFUSED: &str = "This file can't be opened from Fleetify.";

/// Opens a local folder, or a document file, with the system's default
/// handler: Library → "Open raw file" and the "Open in" menu's "Open folder".
/// `open_external::open_ui_path` resolves the path and opens it only when it
/// is an existing folder, or a file with a document extension: on Windows,
/// ShellExecute runs executables, scripts and shortcuts. A Windows network
/// path is refused before anything looks at it.
#[tauri::command]
pub async fn shell_open_path(path: String) -> serde_json::Value {
    use fleetify_backend::open_external::{open_ui_path, OpenPathError};
    match open_ui_path(std::path::Path::new(&path)) {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(OpenPathError::Refused(_)) => serde_json::json!({ "ok": false, "error": PATH_REFUSED }),
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
    }
}

#[tauri::command]
pub async fn shell_show_item_in_folder(path: String) -> serde_json::Value {
    // Reveal the item in the OS file manager with the file *selected* —
    // matches Electron's `shell.showItemInFolder` semantics every caller
    // here was written against. The previous implementation called
    // `open::that(parent_dir)` which only opened the folder; the user
    // then had to scroll/search to find the freshly-written file (and
    // for the diagnostics zip in a tmp dir, that meant scanning hundreds
    // of unrelated entries).
    //
    // Per-OS handlers:
    //   * Windows: `explorer.exe /select,<path>` — Explorer pops with
    //     the item highlighted. Path must be canonical; UNC + spaces
    //     are handled by Command's automatic argv quoting (NOT a shell).
    //   * macOS:   `open -R <path>` — Finder reveals the item.
    //   * Linux:   `dbus-send` to `org.freedesktop.FileManager1.ShowItems`
    //     which Nautilus/Nemo/Dolphin/Caja all implement. Falls back to
    //     `xdg-open <parent>` (no selection) when the D-Bus service is
    //     unavailable — better than failing entirely on a minimal WM.
    //
    // The path is checked and resolved first (`open_external::path_to_reveal`):
    // a Windows network path is refused before anything looks at it, since
    // even checking that it exists signs in to the host, and the file manager
    // is handed the item itself in its resolved folder (a symlink, not its
    // target).
    use fleetify_backend::open_external::{path_to_reveal, PathRefused};
    let p = match path_to_reveal(std::path::Path::new(&path)) {
        Ok(resolved) => resolved,
        Err(PathRefused::Unresolvable(_)) => {
            return serde_json::json!({
                "ok": false,
                "error": format!("path does not exist: {path}")
            });
        }
        Err(_) => return serde_json::json!({ "ok": false, "error": PATH_REFUSED }),
    };
    let result = reveal_in_file_manager(&p);
    match result {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "error": e }),
    }
}

fn reveal_in_file_manager(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        // explorer.exe returns a non-zero exit code (1) even on a
        // successful /select,<path> reveal — quirky but documented.
        // Treat spawn success as the success signal; ignore status.
        let arg = format!("/select,{}", path.display());
        fleetify_core::process::command("explorer.exe")
            .arg(arg)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("explorer /select: {e}"))
    }
    #[cfg(target_os = "macos")]
    {
        fleetify_core::process::command("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("open -R: {e}"))
    }
    #[cfg(target_os = "linux")]
    {
        // FileManager1 is the freedesktop standard; every mainstream
        // Linux file manager (Nautilus / Nemo / Dolphin / Caja / Thunar
        // ≥4.18) registers it. The `array:string` payload is a list of
        // file URIs to select within their parent dirs.
        let uri = format!("file://{}", path.display());
        let dbus = fleetify_core::process::command("dbus-send")
            .args([
                "--session",
                "--print-reply",
                "--dest=org.freedesktop.FileManager1",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1.ShowItems",
                &format!("array:string:{uri}"),
                "string:",
            ])
            .status();
        match dbus {
            Ok(s) if s.success() => Ok(()),
            _ => {
                // Fall back to opening the parent dir — better than
                // erroring out on a box without a FileManager1
                // implementation (sway+thunar<4.18, headless CI, etc.).
                let parent = path.parent().unwrap_or(path);
                fleetify_backend::open_external::open_path(parent)
                    .map_err(|e| format!("dbus-send unavailable and xdg-open fallback failed: {e}"))
            }
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        fleetify_backend::open_external::open_path(path.parent().unwrap_or(path))
            .map_err(|e| e.to_string())
    }
}

// ── open in editor ────────────────────────────────────────────────
/// Editors we can launch a project folder in, in menu order.
/// (renderer id, PATH binary, display label). The renderer sends `id`
/// back to `open_in_editor`; we map it to the binary here so the wire
/// never carries a raw executable name.
const EDITOR_CANDIDATES: &[(&str, &str, &str)] = &[
    ("vscode", "code", "VS Code"),
    ("vscode-insiders", "code-insiders", "VS Code Insiders"),
    ("cursor", "cursor", "Cursor"),
    ("vs", "devenv", "Visual Studio"),
    ("sublime", "subl", "Sublime Text"),
    ("intellij", "idea", "IntelliJ IDEA"),
];

/// Map a renderer editor id to its PATH binary. Pure — unit-tested.
fn editor_bin(id: &str) -> Option<&'static str> {
    EDITOR_CANDIDATES
        .iter()
        .find(|(eid, _, _)| *eid == id)
        .map(|(_, bin, _)| *bin)
}

/// List editors installed on PATH, in menu order. `which` resolves
/// platform suffixes (e.g. `code.cmd` on Windows) so this matches what
/// `open_in_editor` will later be able to launch.
#[tauri::command]
pub async fn detect_editors() -> serde_json::Value {
    let editors: Vec<serde_json::Value> = EDITOR_CANDIDATES
        .iter()
        .filter(|(_, bin, _)| which::which(bin).is_ok())
        .map(|(id, _, label)| serde_json::json!({ "id": id, "label": label }))
        .collect();
    serde_json::json!({ "editors": editors })
}

/// The path to open in an editor, checked and resolved the way Reveal checks
/// it (`open_external::path_to_reveal`), or the message the renderer is told
/// when it is refused. It must be absolute and exist, and a Windows network
/// or device path is refused before anything looks at it, since even
/// checking that it exists signs in to the host.
fn editor_target(path: &str) -> Result<std::path::PathBuf, String> {
    use fleetify_backend::open_external::{path_to_reveal, PathRefused};
    path_to_reveal(std::path::Path::new(path)).map_err(|refused| match refused {
        PathRefused::Unresolvable(_) => format!("path does not exist: {path}"),
        _ => PATH_REFUSED.to_string(),
    })
}

/// Launch the project directory in the chosen editor. The path is checked
/// first (`editor_target`), then the resolved absolute binary is spawned
/// with the resolved path as its sole argument — same detached-spawn
/// pattern as `reveal_in_file_manager`, no shell.
#[tauri::command]
pub async fn open_in_editor(editor_id: String, path: String) -> serde_json::Value {
    let Some(bin) = editor_bin(&editor_id) else {
        return serde_json::json!({ "ok": false, "error": format!("unknown editor: {editor_id}") });
    };
    let target = match editor_target(&path) {
        Ok(target) => target,
        Err(error) => return serde_json::json!({ "ok": false, "error": error }),
    };
    let exe = match which::which(bin) {
        Ok(e) => e,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("{bin} not found: {e}") })
        }
    };
    match fleetify_core::process::command(exe).arg(&target).spawn() {
        Ok(_) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "error": format!("launch {bin}: {e}") }),
    }
}

// ── clipboard ─────────────────────────────────────────────────────
#[tauri::command]
pub async fn clipboard_write(text: String) -> serde_json::Value {
    match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
        Ok(_) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
    }
}

// ── dialog ───────────────────────────────────────────────────────
// `window.electronAPI.openFolderDialog()` → `Promise<string | null>`.
// Renderer (new-agent-dialog.tsx, session-toolbar.tsx) treats the
// awaited value as a single path string and gates on `if (p)`. An
// array would always be truthy and break the `if` check.
// `window.electronAPI.openFileDialog(opts)` → `Promise<string | null>`.
// Same single-path contract as the folder dialog. `extensions` filters the
// dialog when given (e.g. ["yml","yaml"] for compose files); a Dockerfile
// has no extension, so callers picking one pass no filter at all rather
// than an unmatchable one. `default_dir` opens the dialog in the session's
// project folder so the pick starts where the file almost certainly is.
#[tauri::command]
pub async fn dialog_open_file(
    app: tauri::AppHandle,
    default_dir: Option<String>,
    extensions: Option<Vec<String>>,
    title: Option<String>,
) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<tauri_plugin_dialog::FilePath>>();
    let mut dlg = app.dialog().file();
    if let Some(dir) = default_dir.filter(|d| !d.trim().is_empty()) {
        dlg = dlg.set_directory(dir);
    }
    if let Some(t) = title.filter(|t| !t.trim().is_empty()) {
        dlg = dlg.set_title(t);
    }
    if let Some(exts) = extensions.filter(|e| !e.is_empty()) {
        let refs: Vec<&str> = exts.iter().map(|e| e.as_str()).collect();
        dlg = dlg.add_filter("Supported files", &refs);
    }
    dlg.pick_file(move |fp| {
        let _ = tx.send(fp);
    });
    match rx.await {
        Ok(Some(fp)) => fp.into_path().ok().map(|p| p.to_string_lossy().to_string()),
        _ => None,
    }
}

#[tauri::command]
pub async fn dialog_open_folder(app: tauri::AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<tauri_plugin_dialog::FilePath>>();
    app.dialog().file().pick_folder(move |fp| {
        let _ = tx.send(fp);
    });
    match rx.await {
        Ok(Some(fp)) => fp.into_path().ok().map(|p| p.to_string_lossy().to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_path_that_isnt_a_folder_or_document_is_refused_with_a_message() {
        // Refused before anything is launched: nothing opens here.
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("setup.exe");
        std::fs::write(&exe, b"").unwrap();
        for path in [
            exe.to_string_lossy().into_owned(),
            dir.path().join("missing.md").to_string_lossy().into_owned(),
            "notes.md".to_string(),
            String::new(),
        ] {
            assert_eq!(
                shell_open_path(path.clone()).await,
                serde_json::json!({ "ok": false, "error": PATH_REFUSED }),
                "{path:?}"
            );
        }
    }

    #[tokio::test]
    async fn an_item_that_cant_be_shown_is_refused_before_the_file_manager_starts() {
        // The path is checked and resolved first: nothing is revealed here.
        // (A relative path is refused even when it exists: it would be
        // resolved against the working directory.)
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.md").to_string_lossy().into_owned();
        assert_eq!(
            shell_show_item_in_folder(missing.clone()).await,
            serde_json::json!({ "ok": false, "error": format!("path does not exist: {missing}") })
        );
        for path in ["notes.md", ""] {
            assert_eq!(
                shell_show_item_in_folder(path.to_string()).await,
                serde_json::json!({ "ok": false, "error": PATH_REFUSED }),
                "{path:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_link_that_isnt_web_or_mail_is_refused_with_a_message() {
        // Refused before anything is launched: no browser starts here.
        for url in [
            "javascript:alert(1)",
            "file:///C:/Windows/System32/calc.exe",
            "https://x%22&calc.exe&%22y.com/",
            "",
        ] {
            assert_eq!(
                shell_open_external(url.to_string()).await,
                serde_json::json!({ "ok": false, "error": LINK_REFUSED }),
                "{url:?}"
            );
        }
    }
}

#[cfg(test)]
mod editor_tests {
    use super::*;

    #[test]
    fn editor_bin_maps_known_ids_and_rejects_unknown() {
        assert_eq!(editor_bin("vscode"), Some("code"));
        assert_eq!(editor_bin("vscode-insiders"), Some("code-insiders"));
        assert_eq!(editor_bin("cursor"), Some("cursor"));
        assert_eq!(editor_bin("vs"), Some("devenv"));
        assert_eq!(editor_bin("sublime"), Some("subl"));
        assert_eq!(editor_bin("intellij"), Some("idea"));
        assert_eq!(editor_bin("bogus"), None);
    }

    #[test]
    fn open_in_editor_rejects_unknown_editor() {
        // Unknown id returns early — never reaches spawn.
        let r = tauri::async_runtime::block_on(open_in_editor("bogus".into(), ".".into()));
        assert_eq!(r["ok"], false);
    }

    #[test]
    fn open_in_editor_rejects_missing_path() {
        // Known id but nonexistent path returns early — never reaches spawn.
        let r = tauri::async_runtime::block_on(open_in_editor(
            "vscode".into(),
            "/no/such/path/zzz-fleet-test".into(),
        ));
        assert_eq!(r["ok"], false);
    }

    #[test]
    fn a_relative_or_missing_path_is_not_opened_in_an_editor() {
        // A relative path is refused even when it exists ("." does): it
        // would be resolved against the working directory.
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing").to_string_lossy().into_owned();
        for path in ["relative/dir", "."] {
            assert_eq!(
                editor_target(path),
                Err(PATH_REFUSED.to_string()),
                "{path:?}"
            );
        }
        assert_eq!(
            editor_target(&missing),
            Err(format!("path does not exist: {missing}"))
        );
    }

    #[test]
    fn an_existing_folder_opens_in_an_editor_by_its_canonical_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("proj")).unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let canonical = fleetify_core::canonicalize_no_verbatim(&dir.path().join("proj")).unwrap();
        for path in [
            dir.path().join("proj"),
            dir.path().join("sub").join("..").join("proj"),
        ] {
            assert_eq!(
                editor_target(&path.to_string_lossy()),
                Ok(canonical.clone()),
                "{path:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_network_path_is_not_opened_in_an_editor() {
        assert_eq!(
            editor_target(r"\\server\share\x"),
            Err(PATH_REFUSED.to_string())
        );
    }

    #[test]
    fn open_in_editor_checks_the_path_before_looking_for_the_editor() {
        // Refused before the editor is looked up: nothing is launched here.
        let r =
            tauri::async_runtime::block_on(open_in_editor("vscode".into(), "relative/dir".into()));
        assert_eq!(r, serde_json::json!({ "ok": false, "error": PATH_REFUSED }));
    }
}
