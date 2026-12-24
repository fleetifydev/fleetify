//! The desktop side of the app: sign-in, the Tauri commands the renderer
//! calls (`ipc`), and the helpers behind them.

pub mod backend_ready;
pub mod browser_embed;
#[cfg(test)]
mod bundle_config;
pub mod desktop_host;
pub mod ipc;
pub mod lifecycle;
pub mod providers_setup;
pub mod routing_setup;
pub mod startup_window;
pub mod telemetry;
pub mod traffic_lights;
pub mod tray;
pub mod ui_files;
pub mod updater;
pub mod wallpaper;
pub mod window_size;

/// The services that live in `fleetify-desktop`, which the native apps share,
/// under the paths the shell has always used.
pub use fleetify_desktop::{
    account_devices, auth, config, diagnostics, feedback, gh_login, git, git_ai, git_host,
    github_link, head_watcher, installers, integrations_cache, logging, migration, ollama,
    plugin_scaffold, providers, providers_link, pty, routers, routers_link, system, voice,
};

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    /// Every file under `dir`, however deep.
    fn files_under(dir: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).expect("read a source directory") {
                let path = entry.expect("read a directory entry").path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files
    }

    // The renderer gets the access token over IPC and the telemetry client
    // gets it in-process, so the app serves it on no port of its own. The
    // needles are put together at run time: the walk reads this file too,
    // and must not find them in it.
    #[test]
    fn no_local_token_server() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let needles = [["87", "70"].concat(), ["bearer", "::"].concat()];
        let files = files_under(&src);
        assert!(
            files.iter().any(|f| f.ends_with(file!())),
            "the walk of {} never reached {}",
            src.display(),
            file!()
        );
        let mut hits = Vec::new();
        for file in &files {
            let bytes = std::fs::read(file).expect("read a source file");
            let text = String::from_utf8_lossy(&bytes);
            for needle in &needles {
                if text.contains(needle.as_str()) {
                    hits.push(format!("{} contains {needle:?}", file.display()));
                }
            }
        }
        assert!(hits.is_empty(), "{hits:#?}");
    }

    // get_webview_window finds a window only while every webview in it has
    // the window's label. The main window has none of that kind while the
    // Browser panel's child webview is attached, so the app looks a window
    // up with get_window and a webview with get_webview. The needle is put
    // together at run time, so the walk doesn't find it in this file.
    #[test]
    fn no_lookup_needs_a_window_with_a_single_webview() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let needle = format!("{}(", ["get", "webview", "window"].join("_"));
        let files = files_under(&src);
        assert!(
            files.iter().any(|f| f.ends_with(file!())),
            "the walk of {} never reached {}",
            src.display(),
            file!()
        );
        let hits: Vec<String> = files
            .iter()
            .filter(|file| file.is_file())
            .filter(|file| {
                let bytes = std::fs::read(file).expect("read a source file");
                String::from_utf8_lossy(&bytes).contains(&needle)
            })
            .map(|file| file.display().to_string())
            .collect();
        assert!(hits.is_empty(), "{hits:#?} call {needle}");
    }
}
