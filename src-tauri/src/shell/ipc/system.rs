//! Links, files and folders opened in the OS, editors, the clipboard and the
//! file dialogs.

use crate::shell::system;
#[cfg(test)]
use crate::shell::system::{editor_bin, editor_target, LINK_REFUSED, PATH_REFUSED};

#[tauri::command]
pub async fn shell_open_external(url: String) -> serde_json::Value {
    system::open_external(url).await
}

#[tauri::command]
pub async fn shell_open_path(path: String) -> serde_json::Value {
    system::open_path(path).await
}

#[tauri::command]
pub async fn shell_show_item_in_folder(path: String) -> serde_json::Value {
    system::show_item_in_folder(path).await
}

#[tauri::command]
pub async fn detect_editors() -> serde_json::Value {
    system::detect_editors().await
}

#[tauri::command]
pub async fn open_in_editor(editor_id: String, path: String) -> serde_json::Value {
    system::open_in_editor(editor_id, path).await
}

#[tauri::command]
pub async fn clipboard_write(text: String) -> serde_json::Value {
    system::clipboard_write(text).await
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
