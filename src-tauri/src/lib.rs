//! Tauri v2 shell. `shell/` holds the desktop side of the app: sign-in, the
//! Tauri commands the renderer calls, git and GitHub, the PTYs, voice,
//! updates and the window. `setup` starts the embedded backend and the main
//! window.

// Every `unsafe` block says why it is sound.
#![warn(clippy::undocumented_unsafe_blocks)]

mod shell;

// The app's commands, by name: its ACL manifest. build.rs compiles this file
// in for tauri-build; the crate itself only needs it for tests.
#[cfg(test)]
mod app_commands;

use std::net::SocketAddr;

use tauri::webview::WebviewWindowBuilder;
#[cfg(target_os = "macos")]
use tauri::TitleBarStyle;
use tauri::{Manager, WebviewUrl};

/// Boot script that defines `window.electronAPI` / `window.fleetify`.
const PRELOAD: &str = include_str!("preload.js");

/// The main window's size on a first launch: the onboarding size, which
/// `ONBOARDING_SIZE` in ui/src/App.tsx matches. Later launches open at the last
/// size the window had (shell::window_size::startup_window_size).
const STARTUP_SIZE: (f64, f64) = (760.0, 740.0);

/// Parse `VITE_PORT` with a 3000 fallback, as `ui/vite.config.ts` does. Debug
/// builds load the app from the Vite dev server on this port (see
/// `shell::startup_window::app_origin`).
fn vite_port() -> u16 {
    match std::env::var("VITE_PORT") {
        Ok(s) => s.parse().unwrap_or_else(|_| {
            tracing::warn!(value = %s, "VITE_PORT is not a valid port; falling back to 3000");
            3000
        }),
        Err(_) => 3000,
    }
}

/// The mobile entry point, which Tauri's mobile targets call without
/// arguments: the app with the basic intelligence.
#[cfg(mobile)]
#[tauri::mobile_entry_point]
fn mobile_main() {
    run(std::sync::Arc::new(
        fleetify_backend::intelligence::BasicIntelligence,
    ));
}

/// What the embedded backend runs with, which the binary that starts the app
/// picks ([`run_with`]).
pub struct AppParts {
    /// Fleet's logic (`fleetify_backend::ServeOptions::intelligence`).
    pub intelligence: std::sync::Arc<dyn fleetify_backend::intelligence::FleetIntelligence>,
    /// The other places whose sessions the app shows read-only
    /// (`fleetify_backend::ServeOptions::session_backends`).
    pub session_backends:
        Vec<std::sync::Arc<dyn fleetify_backend::session_backends::SessionBackend>>,
}

/// Starts the app. `intelligence` is the Fleet logic the embedded backend
/// runs with (`fleetify_backend::ServeOptions::intelligence`); the binary
/// that calls this picks it. No session backends: [`run_with`] takes them.
pub fn run(intelligence: std::sync::Arc<dyn fleetify_backend::intelligence::FleetIntelligence>) {
    run_with(AppParts {
        intelligence,
        session_backends: Vec::new(),
    });
}

/// Starts the app with `parts`.
pub fn run_with(parts: AppParts) {
    let AppParts {
        intelligence,
        session_backends,
    } = parts;
    // WebKitGTK sends even the app's own page loads through the proxy in
    // `http_proxy`/`HTTP_PROXY`, so the loopback hosts join `NO_PROXY` (read
    // first by hyper-util) and `no_proxy` (read first by curl).
    // Runs first: WebKit's network process copies the environment when the first webview starts.
    #[cfg(target_os = "linux")]
    {
        let no_proxy = fleetify_core::loopback::no_proxy_with_loopback(
            std::env::var("NO_PROXY").ok().as_deref(),
            std::env::var("no_proxy").ok().as_deref(),
        );
        std::env::set_var("NO_PROXY", &no_proxy);
        std::env::set_var("no_proxy", &no_proxy);
    }

    // The updater plugin sets SSL_CERT_FILE and SSL_CERT_DIR to Debian's
    // paths when they are unset, and the processes the app starts inherit
    // them. This sets them to this system's paths first. Before the Tauri
    // builder: while this thread is the only one, setting a variable is sound.
    #[cfg(target_os = "linux")]
    shell::updater::set_system_cert_env();

    // Tracing init moved into `setup()` so the file appender can use
    // Tauri's resolved `app_log_dir()` (Windows: %LOCALAPPDATA%, macOS:
    // ~/Library/Logs, Linux: ~/.local/state). The WorkerGuard returned
    // by `logging::init` is `app.manage()`-d to keep the non-blocking
    // writer's flush thread alive for the process lifetime.

    // GNOME and other native-Wayland sessions forbid a client from
    // positioning its own toplevel — set_position()/center() are silently
    // ignored by the compositor. That left the post-onboarding resize
    // (760×740 → 1500×960) anchored to its old top-left, stranding the grown
    // window in the bottom-right corner with no way to recenter. Run under
    // Xwayland on Linux, where window positioning works so the recenter in
    // `window_set_size` takes effect. Must be set before GTK initialises
    // (i.e. before the Tauri builder). Respects an explicit override, so
    // `GDK_BACKEND=wayland npm run …` still opts back into native Wayland.
    #[cfg(target_os = "linux")]
    if std::env::var("GDK_BACKEND")
        .map(|v| v.is_empty())
        .unwrap_or(true)
    {
        std::env::set_var("GDK_BACKEND", "x11");
    }

    // Cap the WebView2 disk cache so the per-user data folder (HTTP cache,
    // cookies, Code Cache, …) can't grow unbounded — measured ~480 MB in the
    // wild, ~50× the 9.5 MB installer and far bigger than the ~27 MB program.
    // The packaged app otherwise passes NO browser args (only the `prod` dev
    // script injects any), so the cache had no ceiling. Append rather than
    // replace so an existing override (e.g. remote-debugging) survives.
    #[cfg(target_os = "windows")]
    {
        const CACHE_CAP: &str = "--disk-cache-size=157286400"; // 150 MB
        let existing = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
        if !existing.contains("--disk-cache-size") {
            let combined = if existing.trim().is_empty() {
                CACHE_CAP.to_string()
            } else {
                format!("{existing} {CACHE_CAP}")
            };
            std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", combined);
        }
    }

    // Opening Fleetify while it runs brings the running window to the front
    // (shell::lifecycle::open_main_window), even one a close hid, and the
    // new process exits before it opens a window or binds the backend's
    // port. Registered before the other plugins: they set up in that order
    // while the app is built, before setup() runs. Release builds only:
    // debug builds share the bundle identifier the plugin keys on, and
    // `dev:tauri:wt` runs beside `dev:tauri` by design. A cfg!() branch, not
    // #[cfg], so debug builds still type-check the release arm.
    let builder = tauri::Builder::default();
    let builder = if cfg!(debug_assertions) || !single_instance_can_start() {
        builder
    } else {
        builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            shell::lifecycle::open_main_window(app)
        }))
    };
    let builder = builder.plugin(tauri_plugin_dialog::init());
    // In-app updates. The shell drives the plugin (shell::updater) through
    // its own commands; no capability grants the plugin's.
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    // macOS 13–15 (Ventura–Sequoia): WKWebView caps requestAnimationFrame
    // and the renderer's page-update tick at ~60 Hz regardless of the
    // display's actual refresh rate, so ProMotion MacBooks and 144/240 Hz
    // externals see the same chop a 60 Hz panel does. The plugin flips
    // WebKit's private `PreferPageRenderingUpdatesNear60FPSEnabled` feature
    // flag at webview-ready time. macOS 26+ already runs at native refresh
    // rate upstream — the plugin detects this and no-ops. Not compiled in
    // on Windows / Linux (target-gated in Cargo.toml).
    #[cfg(target_os = "macos")]
    let builder = builder.plugin(tauri_plugin_macos_fps::init());

    builder
        .invoke_handler(tauri::generate_handler![
            shell::ipc::auth::auth_sign_in,
            shell::ipc::auth::auth_sign_out,
            shell::ipc::auth::auth_userinfo,
            shell::ipc::auth::auth_get_access_token,
            shell::ipc::auth::auth_get_state,
            shell::ipc::auth::backend_api_token,
            shell::ipc::settings::config_get,
            shell::ipc::settings::config_set,
            shell::ipc::settings::telemetry_get_config,
            shell::ipc::settings::telemetry_set_posthog_enabled,
            shell::ipc::settings::telemetry_set_cloud_enabled,
            shell::ipc::system::shell_open_external,
            shell::ipc::system::shell_show_item_in_folder,
            shell::ipc::system::shell_open_path,
            shell::ipc::system::detect_editors,
            shell::ipc::system::open_in_editor,
            shell::ipc::system::clipboard_write,
            shell::browser_embed::browser_embed_create,
            shell::browser_embed::browser_embed_navigate,
            shell::browser_embed::browser_embed_set_bounds,
            shell::browser_embed::browser_embed_set_select,
            shell::browser_embed::browser_embed_nav,
            shell::browser_embed::browser_embed_devtools,
            shell::browser_embed::browser_embed_clear_data,
            shell::browser_embed::browser_embed_snapshot,
            shell::browser_embed::browser_save_png,
            shell::browser_embed::browser_embed_close,
            shell::browser_embed::browser_url_app_ports,
            shell::ipc::window::window_start_dragging,
            shell::ipc::window::window_minimize,
            shell::ipc::window::window_maximize,
            shell::ipc::window::window_close,
            shell::ipc::window::window_request_attention,
            shell::ipc::window::window_set_size,
            shell::ipc::window::window_set_taskbar_icon,
            shell::ipc::window::window_can_keep_running,
            shell::ipc::window::window_set_appearance,
            shell::wallpaper::wallpaper_tint,
            shell::ipc::fs::fs_get_project_root,
            shell::ipc::fs::fs_scaffold_plugin,
            shell::ipc::system::dialog_open_folder,
            shell::ipc::system::dialog_open_file,
            shell::ipc::git::git_get_context,
            shell::ipc::git::git_working_diff,
            shell::ipc::git::git_has_gh_cli,
            shell::ipc::git::git_has_git,
            shell::ipc::git::git_list_branches,
            shell::ipc::git::git_set_base_branch,
            shell::ipc::git::git_checkout,
            shell::ipc::git::git_commit,
            shell::ipc::git::git_snapshot,
            shell::ipc::git::git_push,
            shell::ipc::pty::pty_spawn,
            shell::ipc::pty::pty_write,
            shell::ipc::pty::pty_resize,
            shell::ipc::pty::pty_kill,
            shell::ipc::pty::pty_buffer,
            shell::ipc::remote::remote_open_terminal,
            shell::ipc::git::git_ensure_repo,
            shell::ipc::git::git_pull_latest,
            shell::ipc::git::git_diff_summary,
            shell::ipc::git::git_open_pr,
            shell::ipc::git::git_create_pr,
            shell::ipc::git::git_get_pr_status,
            shell::ipc::git::git_list_prs,
            shell::ipc::git::git_merge_pr,
            shell::ipc::git::git_rerun_check_job,
            shell::ipc::git::git_rerun_failed_checks,
            shell::ipc::git::git_delete_remote_branch,
            shell::ipc::git::git_pr_ready,
            shell::ipc::git::git_sync_main,
            shell::ipc::git::git_fetch_base,
            shell::ipc::git::git_carve_next_round,
            shell::ipc::git::git_preflight_check,
            shell::ipc::github::shell_check_github_auth,
            shell::ipc::github::gh_auth_login_launch,
            shell::ipc::github::gh_auth_login_capture,
            shell::ipc::github::gh_auth_login_cancel,
            shell::ipc::installers::shell_install_provider,
            shell::ipc::installers::shell_check_python_runtime,
            shell::ipc::installers::shell_install_ollama,
            shell::ipc::git::git_watch_head,
            shell::ipc::git::git_unwatch_head,
            shell::ipc::account::account_devices_list,
            shell::ipc::account::account_device_rename,
            shell::ipc::account::account_device_hide,
            shell::ipc::account::account_device_sign_out,
            shell::ipc::account::account_session_sign_out,
            shell::ipc::account::account_sign_out_all,
            shell::ipc::github::github_get_link,
            shell::ipc::github::github_begin_oauth,
            shell::ipc::github::github_cancel_oauth,
            shell::ipc::github::github_refresh_link,
            shell::ipc::github::github_disconnect,
            shell::ipc::github::github_open_installation,
            shell::ipc::github::github_list_repos,
            shell::ipc::github::github_list_installations,
            shell::ipc::voice::voice_list_devices,
            shell::ipc::voice::voice_start_recording,
            shell::ipc::voice::voice_stop_recording,
            shell::ipc::voice::voice_transcribe,
            shell::ipc::voice::voice_set_byok_key,
            shell::ipc::voice::voice_has_byok_key,
            shell::ipc::voice::voice_list_models,
            shell::ipc::voice::voice_download_model,
            shell::ipc::voice::voice_cancel_download,
            shell::ipc::routers::routers_list_routers,
            shell::ipc::routers::routers_connect,
            shell::ipc::routers::routers_disconnect,
            shell::ipc::routers::routers_set_active,
            shell::ipc::routers::routers_set_master_toggle,
            shell::ipc::routers::routers_test_router,
            shell::ipc::routers::routers_get_key_preview,
            shell::ipc::providers::providers_list_catalog,
            shell::ipc::providers::providers_set_key,
            shell::ipc::providers::providers_get_key_preview,
            shell::ipc::providers::providers_delete_key,
            shell::ipc::providers::providers_set_enabled,
            shell::ipc::providers::providers_set_default,
            shell::ipc::providers::providers_set_connected_bulk,
            shell::ipc::providers::providers_test_connection,
            shell::ipc::ollama::providers_ollama_probe,
            shell::ipc::ollama::providers_ollama_ps,
            shell::ipc::ollama::providers_ollama_pull,
            shell::ipc::ollama::providers_ollama_pull_cancel,
            shell::ipc::ollama::providers_ollama_delete,
            shell::ipc::providers::providers_set_enabled_models,
            shell::ipc::ollama::providers_set_ollama_base_url,
            shell::ipc::ollama::providers_set_ollama_cloud_base_url,
            shell::ipc::providers::providers_set_cloudflare_account_id,
            shell::ipc::providers::providers_set_account_key,
            shell::ipc::providers::providers_get_account_key_preview,
            shell::ipc::providers::providers_delete_account_key,
            shell::ipc::providers::agent_login_default,
            shell::ipc::providers::agent_login_submit,
            shell::ipc::providers::agent_add_provider_key,
            shell::ipc::git_ai::git_generate_commit_message,
            shell::ipc::git_ai::git_generate_pr_summary,
            shell::ipc::git_ai::git_review_diff,
            shell::ipc::git_ai::git_diagnose_failure,
            shell::ipc::git_ai::git_apply_recovery,
            shell::ipc::git_ai::git_apply_preflight_fix,
            shell::ipc::diagnostics::app_log,
            shell::ipc::diagnostics::logs_export,
            shell::ipc::diagnostics::logs_open_folder,
            shell::ipc::diagnostics::feedback_send,
            shell::updater::updater_status,
            shell::updater::updater_check,
            shell::updater::updater_restart,
        ])
        .manage(shell::voice::VoiceCaptureState(std::sync::Arc::new(
            tokio::sync::Mutex::new(None),
        )))
        .manage(shell::voice::DownloadCancelState(std::sync::Arc::new(
            std::sync::atomic::AtomicBool::new(false),
        )))
        // The page the main window starts on, until the app answers (see
        // shell::startup_window).
        .register_uri_scheme_protocol(
            shell::startup_window::PLACEHOLDER_SCHEME,
            |ctx, _request| shell::startup_window::placeholder_response(ctx.webview_label()),
        )
        .setup(|app| {
            // X errors are FATAL in GDK by default: one async BadWindow (e.g.
            // a GDK XTranslateCoordinates racing a webview teardown, or the
            // WebKit inspector probing a just-destroyed window) kills the
            // whole app. Log-and-continue instead — these are races on
            // already-dead X resources, not corrupt state.
            #[cfg(target_os = "linux")]
            {
                /// Xlib calls this with the display and the error. It must not
                /// unwind into C: `eprintln!` panics when stderr is closed, and
                /// a panic out of an `extern "C"` function aborts the app, so
                /// it writes with `writeln!` and drops the result.
                unsafe extern "C" fn fleet_x_error_handler(
                    _dpy: *mut x11_dl::xlib::Display,
                    ev: *mut x11_dl::xlib::XErrorEvent,
                ) -> std::os::raw::c_int {
                    if !ev.is_null() {
                        // SAFETY: Xlib passes a pointer to the XErrorEvent it
                        // reports, valid for this call; it was checked for
                        // null, and it's only read.
                        let e = unsafe { &*ev };
                        use std::io::Write as _;
                        let _ = writeln!(
                            std::io::stderr(),
                            "[X-ERROR] code={} request={} minor={} resource={:#x} (suppressed)",
                            e.error_code,
                            e.request_code,
                            e.minor_code,
                            e.resourceid
                        );
                    }
                    0
                }
                if let Ok(xl) = x11_dl::xlib::Xlib::open() {
                    // SAFETY: XSetErrorHandler takes a function with the C
                    // signature Xlib calls, which fleet_x_error_handler has;
                    // the function lives for the whole process. `xl` is
                    // dropped after the call, but the handler is a plain
                    // function in this binary, not in the loaded library.
                    unsafe { (xl.XSetErrorHandler)(Some(fleet_x_error_handler)) };
                }
            }
            // Cold-start stopwatch: wall-clock from setup() entry, logged at
            // the first window reveal so the boot path stops being untimed
            // (measure-first). Cheap — just an Instant.
            let boot_start = std::time::Instant::now();
            // Bring tracing online FIRST so any setup-phase warnings
            // (auth handle, embedded backend boot, webview build) land
            // in the log file. The returned WorkerGuard is parked on
            // the app's state container so the non-blocking writer's
            // flush thread lives as long as the process.
            if let Some(guard) = shell::logging::init(|| app.path().app_log_dir().ok()) {
                app.manage(guard);
            }
            // The single-instance check ran before the log was up: say here
            // why a second launch won't find this one.
            if !cfg!(debug_assertions) && !single_instance_can_start() {
                tracing::warn!(
                    "single instance is off: the D-Bus session bus address can't be read, \
                     so opening Fleetify again won't focus this window"
                );
            }

            // The desktop services (sign-in and the rest of fleetify-desktop)
            // get the app's event bus and runtime here: sign-in emits
            // `fleet:auth-event` through it.
            shell::desktop_host::install(app.handle());

            // Decide Fleetify cloud sync for this launch before anything
            // else reads or writes fleet.config.json: ahead of the key
            // migration below, and of the renderer (no command runs until
            // setup returns). A file that is there but can't be read or
            // parsed keeps sync off and gets an explicit opt-out saved, so
            // no later save can drop the user's earlier choice. The early
            // open and the final restore below both follow this decision.
            // Before it, the sweep removes temp files that earlier runs'
            // unfinished saves left behind.
            let cloud_open_at_launch = app
                .path()
                .app_data_dir()
                .map(|dir| {
                    shell::config::sweep_stale_temp_files(&dir);
                    shell::config::startup_cloud_decision(&dir)
                })
                .unwrap_or(false);

            // One-shot lift of any plaintext `cfg.apiKeys` entries into
            // the OS keychain. Idempotent — empty / already-migrated
            // configs are a no-op. Runs on the async runtime so a slow
            // / unavailable keychain backend (e.g. Linux without
            // secret-service) doesn't block the rest of setup().
            let app_for_migration = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let dir = app_for_migration.path().app_data_dir().ok();
                if shell::migration::migrate_api_keys_to_keychain(dir.as_deref()).await {
                    // Hydrate the backend key cache so the freshly-migrated
                    // keys are usable on the very next chat turn, not after
                    // the next restart. Race-tolerant:
                    // providers_setup::reload_backend sends nothing until the
                    // app's backend has reported its bind. When this runs
                    // first, the boot warm-up after the bind reads the
                    // keychain, migrated keys included; the next reload
                    // trigger catches anything later.
                    shell::providers_setup::reload_backend(&app_for_migration).await;
                }
            });

            // The ports, parsed once: the main window loads the app from
            // one of them (shell::startup_window::app_origin), and the
            // embedded backend binds `backend` below. FLEETIFY_BACKEND_PORT
            // is read here only; everything else gets that port from
            // shell::backend_ready.
            let release = !cfg!(debug_assertions);
            let backend = shell::backend_ready::port_from_env(
                std::env::var("FLEETIFY_BACKEND_PORT").ok().as_deref(),
            );
            let vite = vite_port();

            // The backend's start: the main window loads the app only after
            // its bind and says so when it can't start (see
            // shell::startup_window::load_app_when_ready), and the shell
            // sends it keys or the internal secret only once it is bound
            // (shell::backend_ready::bound_port).
            let (backend_start_tx, backend_start_rx) =
                tokio::sync::watch::channel(shell::backend_ready::BackendStart::Pending);
            shell::backend_ready::track(backend, backend_start_rx.clone());

            // This run's backend API token. The backend task below starts
            // the backend with it, and the renderer asks for it with the
            // `backend_api_token` command, which can answer as soon as the
            // window exists.
            let api_token = fleetify_backend::access::ApiToken::generate();
            app.manage(api_token.clone());

            // In-app updates (shell::updater): a release build checks 10 s
            // after launch and every 6 h while automatic updates are on,
            // downloads in the background, and installs on Restart to update.
            // Debug builds never check.
            app.manage(shell::updater::UpdaterState::new(!cfg!(debug_assertions)));
            shell::updater::spawn_auto_updates(app.handle().clone());

            // IPC from the app's origin. capabilities/default.json covers
            // only local origins (devUrl in dev mode). The origin the window
            // loads the app from gets the same permissions here, for that
            // origin alone and the main webview: always in release (the
            // embedded backend on http://127.0.0.1:<port>), and in debug only
            // when Vite isn't the local devUrl. No other remote origin can
            // call anything. Added before the window is built. A release
            // build has no other grant, so a failed one stops the start: the
            // backend task below reports it instead of starting the backend,
            // and the window shows the error dialog, then the app quits.
            let local_app_url =
                shell::startup_window::local_app_url(app.config(), tauri::is_dev());
            let grant = match shell::startup_window::runtime_remote_origin(
                release,
                backend,
                vite,
                local_app_url.as_ref(),
            ) {
                Some(origin) => {
                    let grant = shell::startup_window::grant_app_origin(app, &origin);
                    match &grant {
                        Ok(()) => tracing::info!(%origin, "IPC allowed from the app origin"),
                        Err(e) => tracing::error!(
                            %origin,
                            "allowing IPC from the app origin failed, so the app can't call its own commands: {e}"
                        ),
                    }
                    grant
                }
                None => Ok(()),
            };

            // No splash — by explicit user preference. The main
            // window is built `.visible(false)` on a local placeholder
            // page and stays hidden until the app's URL (Vite in debug,
            // the embedded backend in release) answers and the app page
            // has loaded in it. It never loads that URL before then: the
            // engine doesn't retry a first navigation that failed, so a
            // slow backend bind used to leave its error page on screen.
            // A start slower than 15s shows the window with the
            // placeholder ("Starting Fleetify…") until the app loads.
            // Once the app has loaded, the window can't navigate back to
            // the placeholder (guard_main_navigation; it denies nothing
            // else). See shell::startup_window. Direct WebviewWindow handle
            // clone (no get_webview_window lookup) avoids the AppHandle
            // race the earlier version hit on Windows.
            let app_url: tauri::Url = shell::startup_window::app_origin(release, backend, vite)
                .parse()
                .expect("valid webview url");
            let app_page_loaded = std::sync::Arc::new(tokio::sync::Notify::new());
            let (open_width, open_height) = shell::window_size::startup_window_size(STARTUP_SIZE);
            let builder = WebviewWindowBuilder::new(
                app,
                shell::startup_window::MAIN_WINDOW,
                WebviewUrl::CustomProtocol(
                    shell::startup_window::PLACEHOLDER_URL
                        .parse()
                        .expect("valid placeholder url"),
                ),
            )
            .on_page_load(shell::startup_window::signal_app_page_loaded(
                app_url.clone(),
                app_page_loaded.clone(),
            ))
            .on_navigation(shell::startup_window::guard_main_navigation(app_url.clone()))
            .title("Fleetify")
            // Open at the size of the screen the app will show: the last
            // size the window had (window_set_size keeps it), so a launch
            // into the main shell opens at MAIN size (1500×960) and the
            // splash leaves it alone, with no small-to-large jump. A first
            // launch opens at the ONBOARDING size (760×740), so new users
            // (splash → welcome → onboarding-chat) never see a large frame
            // that then shrinks. Both sizes are kept in sync with
            // ONBOARDING_SIZE / MAIN_SIZE in ui/src/App.tsx.
            .inner_size(open_width, open_height)
            .visible(false)
            // Required for HTML5 drag-and-drop on Windows/WebView2. With Tauri's
            // OS-level drag-drop handler ENABLED (the default) WebView2 intercepts
            // every drag over the webview and silently breaks in-page HTML5 DnD —
            // the sidebar's session reorder / drag-to-pin and the composer's file
            // drop both rely on HTML5 DnD (e.dataTransfer), NOT Tauri's native
            // onDragDropEvent. Nothing in the app consumes the native event, so
            // turning the handler off is safe and restores DnD. (No-op on macOS.)
            .disable_drag_drop_handler()
            .initialization_script(PRELOAD);

            // Open in the middle of the main display. Without a position Tauri
            // falls back to the OS WM's default placement (Windows lands
            // somewhere top-left-ish). Not `.center()`: on macOS that is
            // -[NSWindow center], which sits the window above the middle on
            // purpose. The renderer recenters the same way on every screen
            // change (window_set_size), so the first frame doesn't jump.
            let builder = match app.handle().primary_monitor() {
                Ok(Some(monitor)) => {
                    let pos = shell::window_size::centered_on(&monitor, open_width, open_height);
                    builder.position(pos.x, pos.y)
                }
                _ => builder.center(),
            };

            // macOS: keep native traffic lights (close/min/max) with
            // overlay style — hides the title bar background but leaves
            // the buttons. Other platforms: remove decorations entirely
            // (renderer ships its own Windows title bar strip).
            // The window buttons are placed by shell::traffic_lights (tao's
            // traffic_light_position never takes effect under the webview).
            #[cfg(target_os = "macos")]
            let builder = builder
                .title_bar_style(TitleBarStyle::Overlay)
                .hidden_title(true)
                // A see-through window over the system's sidebar material: the
                // renderer paints its pages opaque and leaves the main shell's
                // sidebar clear (html[data-vibrancy], globals.css), so the desktop
                // shows through it blurred, as in Finder or Notes. The material
                // goes flat when the window is in the background, as theirs does.
                .transparent(true)
                .effects(
                    tauri::window::EffectsBuilder::new()
                        .effect(tauri::window::Effect::Sidebar)
                        .state(tauri::window::EffectState::FollowsWindowActiveState)
                        .build(),
                );

            #[cfg(not(target_os = "macos"))]
            let builder = builder.decorations(false);

            let main_window = builder.build()?;
            #[cfg(target_os = "macos")]
            shell::traffic_lights::reapply(&main_window.as_ref().window());

            // macOS: the zoom-in that AppKit plays when a document window
            // comes on screen, as new windows of native apps do. The window
            // first comes on screen in the startup task's reveal(), shown
            // hidden until the app has loaded.
            #[cfg(target_os = "macos")]
            if let Ok(ns_window) = main_window.ns_window() {
                // SAFETY: setup() runs on the main thread, and the pointer is
                // the NSWindow the window just built owns.
                let ns_window: &objc2_app_kit::NSWindow = unsafe { &*ns_window.cast() };
                ns_window.setAnimationBehavior(
                    objc2_app_kit::NSWindowAnimationBehavior::DocumentWindow,
                );
            }

            // The desktop picture's colour for the onboarding backdrop's light:
            // heard from the system when the user picks another (shell::wallpaper).
            shell::wallpaper::watch(app.handle());

            // macOS: set the dock icon programmatically so the transparent
            // PNG is shown as-is (floating bars) without macOS adding its
            // adaptive rounded-rect background — that background is only
            // applied to .icns bundle icons, not to runtime-set NSImages.
            #[cfg(target_os = "macos")]
            {
                let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))
                    .expect("dock icon bytes valid");
                main_window.set_icon(icon).ok();
            }

            // Windows: the notification-area icon. Once a close has hidden
            // the main window, it opens the window again and quits
            // (shell::tray, shell::lifecycle).
            #[cfg(windows)]
            shell::tray::create(app.handle());

            // Embedded backend (no child process, no health-poll).
            // Port is FLEETIFY_BACKEND_PORT (default 8765) so a second
            // instance launched via `npm run dev:tauri:wt -- <slot>`
            // can run on a sibling port without colliding.
            //
            // Compose RoutingSetup from fleet.config.json + the per-user
            // keychain BEFORE spawning serve(): the backend stays Tauri-
            // agnostic but starts with external routers (Not Diamond,
            // Weave, LiteLLM) already registered when the user had them
            // connected. Fresh installs hand over an empty setup and
            // the backend boots with builtin + DirectGateway only.
            let addr: SocketAddr = format!("127.0.0.1:{backend}").parse().unwrap();
            // The UI files it serves: in release, the ones built into the
            // binary and nothing else (shell::ui_files); in debug none, as
            // Vite serves the UI. With no UI files to serve, the backend
            // never starts: its task reports that as a failed start, so the
            // window shows the error dialog and the app quits
            // (shell::startup_window).
            let ui_files =
                shell::ui_files::served_ui(release, tauri::is_dev(), app.asset_resolver());
            let app_data_dir = app.path().app_data_dir().ok();
            let app_origin = shell::startup_window::app_origin(release, backend, vite);
            let routing_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = grant {
                    tracing::error!(
                        "the interface has no permissions, so the backend won't start: {error}"
                    );
                    let _ = backend_start_tx.send(shell::backend_ready::BackendStart::Failed(
                        shell::backend_ready::StartFailure::Permissions(error),
                    ));
                    return;
                }
                let ui = match ui_files {
                    Ok(ui) => ui,
                    Err(missing) => {
                        tracing::error!(
                            "the UI files are missing, so the backend won't start: {missing}"
                        );
                        let _ = backend_start_tx.send(shell::backend_ready::BackendStart::Failed(
                            shell::backend_ready::StartFailure::UiFilesMissing(missing),
                        ));
                        return;
                    }
                };
                // Whether a connected router started without its key, the
                // user's id not known in time or the keychain not answering
                // yet: it gets it once both do (below).
                let mut routers_unresolved = false;
                let routing_dir = app_data_dir.clone();
                let routing_setup = match app_data_dir {
                    Some(dir) => {
                        // The window loads only once the backend is bound, so
                        // don't let a slow or unreachable sign-in server hold
                        // it: ask for the user id only when a connected router
                        // needs it, and not for long. Without it the routers
                        // fall back to the built-in one until their settings
                        // are next saved.
                        let uid = if shell::routing_setup::needs_user_id(&dir) {
                            let fetched = tokio::time::timeout(
                                std::time::Duration::from_secs(5),
                                shell::auth::get_user_id(),
                            )
                            .await;
                            if fetched.is_err() {
                                tracing::warn!(
                                    "the sign-in server didn't answer in time; external routers start unresolved"
                                );
                            }
                            fetched.ok().flatten()
                        } else {
                            None
                        };
                        let setup = shell::routing_setup::build(&dir, uid.as_deref());
                        routers_unresolved =
                            setup.resolved.len() < shell::routing_setup::connected_external(&dir);
                        setup
                    }
                    None => {
                        tracing::warn!(
                            "app_data_dir unavailable; routing orchestrator boots with defaults"
                        );
                        fleetify_backend::services::routing::setup::RoutingSetup::default()
                    }
                };
                let opts = fleetify_backend::ServeOptions {
                    ui,
                    routing_setup,
                    api_token,
                    // The origin the main window loads the app from: the
                    // backend's own in release, the Vite dev server's in
                    // debug. The access guard allows it as an Origin.
                    app_origins: vec![app_origin],
                    intelligence,
                    session_backends,
                };
                match fleetify_backend::serve(addr, opts).await {
                    Ok(handle) => {
                        std::mem::forget(handle);
                        // backend_bind_ms splits the boot path: this is the
                        // setup()→backend-bound phase; cold_start_ms at the
                        // window reveal is the total. (total − bind) is the
                        // webview-build + URL-reachable wait. measure-first 2.1.
                        tracing::info!(
                            backend_bind_ms = boot_start.elapsed().as_millis() as u64,
                            "embedded backend up on {addr}"
                        );
                        let _ = backend_start_tx.send(shell::backend_ready::BackendStart::Bound);
                        // The routers that started without their keys get them
                        // once the user's id is known: they would otherwise
                        // stay on the built-in router until their settings are
                        // next saved, silently.
                        if let (true, Some(dir)) = (routers_unresolved, routing_dir) {
                            let app = routing_handle.clone();
                            tauri::async_runtime::spawn(async move {
                                for _ in 0..60 {
                                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                                    let uid = tokio::time::timeout(
                                        std::time::Duration::from_secs(5),
                                        shell::auth::get_user_id(),
                                    )
                                    .await
                                    .ok()
                                    .flatten();
                                    // Every connected router's key resolves now.
                                    let complete = uid.is_some()
                                        && shell::routing_setup::build(&dir, uid.as_deref())
                                            .resolved
                                            .len()
                                            >= shell::routing_setup::connected_external(&dir);
                                    if complete && shell::backend_ready::bound_port().is_some() {
                                        tracing::info!(
                                            "the external routers' keys resolve now: they get them"
                                        );
                                        shell::routing_setup::reload_backend(&app).await;
                                        return;
                                    }
                                }
                                tracing::warn!(
                                    "the external routers' keys didn't resolve; they stay unresolved until their settings are saved"
                                );
                            });
                        }
                    }
                    Err(e) => {
                        tracing::error!("backend failed to start: {e:#}");
                        let _ = backend_start_tx.send(shell::backend_ready::BackendStart::Failed(
                            shell::backend_ready::StartFailure::Backend(format!("{e:#}")),
                        ));
                    }
                }
            });

            // Let the backend's agent `read_page` read the OPEN panel page
            // straight from the native webview (what the user sees), instead of
            // the separate headless CDP page. The backend stays Tauri-agnostic;
            // it just calls this boxed closure.
            {
                let reader_handle = app.handle().clone();
                fleetify_backend::services::browser::set_embedded_reader(Box::new(move || {
                    let app = reader_handle.clone();
                    Box::pin(crate::shell::browser_embed::read_embedded_page(app))
                }));
                let nav_handle = app.handle().clone();
                fleetify_backend::services::browser::set_embedded_navigator(Box::new(move |url| {
                    let app = nav_handle.clone();
                    Box::pin(crate::shell::browser_embed::navigate_embedded_page(app, url))
                }));
            }

            // Boot-time providers warm-up: hydrate PROVIDER_KEYS from
            // the keychain and prime HttpHealthCache so the first chat
            // turn doesn't hit "No API key" and Settings → Models
            // opens with final pills instead of the "Testing…" flash.
            // Runs only once the embedded backend has reported its bind
            // and answers its health route; otherwise it is skipped. The
            // GitHub clone token is handed over in a task of its own once
            // the backend has bound.
            let handle = app.handle().clone();
            // GitHub's MCP servers read the app's GitHub sign-in through the
            // shell, which renews the OAuth link's token when GitHub refuses it.
            crate::shell::github_link::register_mcp_renewer(
                shell::desktop_host::TauriHost::events(handle.clone()),
            );
            let warm_up_start = backend_start_rx.clone();
            tauri::async_runtime::spawn(async move {
                // Both telemetry gates start closed in the backend. Open the
                // ones that are on right away rather than after the warm-up
                // below: `telemetry_get_config` reports the live gates, and
                // the renderer reads it as soon as it loads (it decides then
                // whether to start posthog-js). It also keeps the backend's
                // first heartbeat and early session events. The PostHog gate
                // is only a flag, so it can open before serve() has set up
                // the PostHog sink. The cloud gate follows the launch
                // decision made at the top of setup; closing it waits for
                // the restore at the end of this task. Rows older builds
                // queued depend on neither: the outbox drops them itself
                // when it opens, before anything can read them.
                if let Ok(dir) = handle.path().app_data_dir() {
                    let cfg = crate::shell::config::load_config_from(&dir);
                    if crate::shell::config::telemetry_from(&cfg).posthog_enabled {
                        fleetify_backend::services::telemetry::posthog::set_enabled(true);
                    }
                }
                if cloud_open_at_launch {
                    fleetify_backend::services::telemetry::set_cloud_enabled(true).await;
                }

                // The warm-up sends provider keys and the internal secret, so
                // it talks only to the app's own backend: it waits for the
                // bind, then for the health route. The bind wait has no time
                // limit of its own: it ends when the backend's task reports
                // its start, or ends without reporting. The health wait
                // starts right after the bind: up to 20 polls, each capped
                // at 500 ms (backend_ready's POLL_TIMEOUT) and followed by a
                // 200 ms pause, so at most 14 s, and a single poll when the
                // backend answers at once. That bound is the health wait's
                // alone: the clone-token push runs in its own task. A
                // backend that fails, never reports, or doesn't answer gets
                // nothing: before the bind, whatever answers on the port is
                // something else. The next reload trigger (a Settings
                // change) sends the keys.
                if crate::shell::backend_ready::wait_until_bound(warm_up_start).await {
                    // Hydrate the backend clone service with the linked
                    // GitHub token so private-repo clones authenticate from
                    // the first try. It is handed over in this process, not
                    // over HTTP, so it needs the bind but not the health
                    // route. Its own task, as reading the link can take a
                    // while (keychain, userinfo, `gh auth token`): neither
                    // the health wait nor the warm-up waits for it. Only the
                    // clone routes read the token, on the user's request.
                    tauri::async_runtime::spawn(crate::shell::github_link::push_clone_token());
                    let ready = crate::shell::backend_ready::wait_for_backend(
                        &crate::shell::backend_ready::health_url(&backend.to_string()),
                        20,
                        std::time::Duration::from_millis(200),
                    )
                    .await;
                    if ready {
                        crate::shell::providers_setup::warm_providers_at_boot(&handle).await;
                    } else {
                        tracing::warn!(
                            "backend health check timed out; skipping the provider warm-up"
                        );
                    }
                } else {
                    tracing::warn!("the embedded backend didn't start; skipping the provider warm-up");
                }

                // Finish the Fleetify cloud sync restore: close the gate if
                // the launch decision kept sync off, or if no saved choice
                // says on now (a file that can't be read or parsed counts as
                // off). Closing also purges what is still queued, if the
                // backend has opened its outbox by now. Nothing orders this
                // after that, so rows older builds queued are dropped by the
                // outbox itself. It never opens the gate, and it does
                // nothing if the user set it since launch (Settings, or the
                // dashboard question): reapplying the saved choice here
                // would undo a switch whose save failed. (The PostHog gate
                // was restored at the top of this task, for the same
                // reason.)
                let saved_on = cloud_open_at_launch
                    && handle
                        .path()
                        .app_data_dir()
                        .is_ok_and(|dir| {
                            crate::shell::config::saved_cloud_choice(&dir) == Some(true)
                        });
                crate::shell::telemetry::finish_cloud_sync_restore(saved_on).await;
            });

            // Prime the integrations cache in parallel — only needs the
            // `gh` binary, not the backend, so it can race ahead of the
            // backend-bind wait above. Settings → Integrations reads
            // through this cache so the GitHub tile paints with the
            // final state instead of flashing "Loading…".
            tauri::async_runtime::spawn(async {
                crate::shell::integrations_cache::prime_gh_cli().await;
            });

            // Reveal-when-ready: once the backend reports its bind, poll the
            // webview URL until it answers HTTP (any response counts, even a
            // 404 the renderer can surface), then load the app in the window
            // and show + focus it once the app page has loaded, so it
            // doesn't flash white. Past 15s the window shows the placeholder
            // and the wait goes on with no cap. A backend that can't start,
            // has no UI files to serve, or wasn't started because the
            // interface got no permissions, ends it: an error dialog, then
            // the app quits.
            tauri::async_runtime::spawn(shell::startup_window::load_app_when_ready(
                main_window,
                app_url,
                app_page_loaded,
                backend_start_rx,
                backend,
                boot_start,
            ));

            // FLEETIFY_NOAUTH=1 has only a placeholder token, nothing the
            // cloud would accept, so the telemetry client doesn't start.
            if !shell::auth::is_no_auth() {
                // Settings → Devices: report this install to the account at
                // start and every 15 minutes, whether or not dashboard sync
                // is on.
                tauri::async_runtime::spawn(shell::account_devices::run_report_loop());
                // A remote sign-out the cloud signals over the telemetry
                // socket (close 4401) takes the app to its sign-in screen
                // once the cloud also refuses a refresh.
                fleetify_backend::services::telemetry::set_signed_out_hook(std::sync::Arc::new(
                    || {
                        tauri::async_runtime::spawn(shell::account_devices::on_remote_sign_out());
                    },
                ));
                // Telemetry WS client → fleetify.dev. Bearer pulled from
                // shell::auth.get_access_token() lazily per attempt so a
                // mid-flow refresh is picked up at the next reconnect.
                // Idles (no bearer, no socket) while cloud sync is off.
                let source: fleetify_backend::services::telemetry::BearerSource =
                    std::sync::Arc::new(|| {
                        Box::pin(async {
                            shell::auth::get_access_token(false).await.and_then(|v| {
                                v.get("token").and_then(|t| t.as_str()).map(String::from)
                            })
                        })
                    });
                // The backend's own calls to fleetify.dev for the user (the
                // Google connectors' token exchange) use the same source.
                fleetify_backend::services::cloud_auth::set_bearer_source(source.clone());
                tauri::async_runtime::spawn(async move {
                    fleetify_backend::services::telemetry::run_ws_client_loop(source).await;
                });
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the main window hides it on Windows and macOS while
            // the setting is on, so Fleetify keeps running; otherwise it
            // closes, and closing it quits (shell::lifecycle).
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                shell::lifecycle::on_close_requested(window, api);
            }
            // AppKit lays the title bar out again on these; the window
            // buttons go back to their place (shell::traffic_lights).
            #[cfg(target_os = "macos")]
            if matches!(
                event,
                tauri::WindowEvent::Resized(_)
                    | tauri::WindowEvent::Focused(_)
                    | tauri::WindowEvent::ScaleFactorChanged { .. }
            ) {
                shell::traffic_lights::reapply(window);
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        // Every orderly quit ends in RunEvent::Exit, where the shutdown
        // runs: the HEAD watchers go, and the shutdown is marked clean. On
        // macOS a click on the Dock icon opens the window again
        // (shell::lifecycle::on_run_event).
        .run(shell::lifecycle::on_run_event);
}

/// Whether the single-instance plugin can be registered. On Linux it finds
/// the running copy over the D-Bus session bus, and its setup (2.4.5)
/// unwraps zbus's reading of that bus's address: a `DBUS_SESSION_BUS_ADDRESS`
/// zbus can't read, such as `disabled:`, `/dev/null`, `autolaunch:` or an
/// empty value where there is no session bus, would panic before any window
/// exists. Without a readable address no running copy can be found anyway,
/// so the app starts as the only one. An address that reads fine but leads
/// to no bus is handled by the plugin: it starts the app without single
/// instance.
///
/// The check reads the address with the app's own zbus, so that zbus must be
/// the plugin's (a test checks Cargo.lock). Remove this guard, and the zbus
/// dependency in Cargo.toml, once tauri-plugin-single-instance is 2.5.4 or
/// later: from 2.5.4 the plugin keeps the app launching when the session bus
/// is unavailable. 2.5.x needs tauri 2.12.
#[cfg(target_os = "linux")]
fn single_instance_can_start() -> bool {
    zbus::Address::session().is_ok()
}

/// Whether the single-instance plugin can be registered: always, as it
/// needs no D-Bus here.
#[cfg(not(target_os = "linux"))]
fn single_instance_can_start() -> bool {
    true
}

#[cfg(test)]
mod tests {
    /// lib.rs up to this module: the code the app runs, without the strings
    /// these tests look for. LF line endings, whatever the checkout has.
    fn app_source() -> String {
        let source = include_str!("lib.rs").replace("\r\n", "\n");
        let tests = source
            .find(&format!("#[cfg(test)]\nmod {} {{", "tests"))
            .expect("lib.rs has this test module");
        source[..tests].to_string()
    }

    #[test]
    fn a_release_build_registers_the_single_instance_plugin_before_any_other() {
        // Search strings built at run time, so this test never matches itself.
        let source = app_source();
        let builder = source
            .find(&format!("tauri::Builder::{}()", "default"))
            .expect("run() builds the app with tauri::Builder::default()");
        let after_builder = &source[builder..];
        let first_plugin = after_builder
            .find(".plugin(")
            .expect("the builder registers plugins");
        assert!(
            after_builder[first_plugin..].starts_with(&format!(
                ".plugin({}::init(",
                "tauri_plugin_single_instance"
            )),
            "the single-instance plugin must be the first plugin registered, so a \
             second launch exits before any other plugin or setup runs"
        );
        // Gated by a cfg!(debug_assertions) branch, in its release arm: debug
        // builds share the bundle identifier the plugin keys on, and
        // dev:tauri:wt runs beside dev:tauri.
        let before_plugin = &after_builder[..first_plugin];
        let gate = before_plugin
            .find(&format!("if cfg!({})", "debug_assertions"))
            .expect("the plugin is gated by a cfg!(debug_assertions) branch");
        assert!(
            before_plugin[gate..].contains("} else {"),
            "the plugin is registered in the release arm, not the debug one"
        );
    }

    #[test]
    fn the_certificate_variables_are_set_before_the_app_starts_a_thread() {
        // Setting an environment variable while another thread reads the
        // environment is a data race: run() sets these before the Tauri
        // builder, and with it the async runtime, exists.
        let source = app_source();
        let set = source
            .find(&format!("shell::updater::{}()", "set_system_cert_env"))
            .expect("run() sets the certificate variables");
        let builder = source
            .find(&format!("tauri::Builder::{}()", "default"))
            .expect("run() builds the app with tauri::Builder::default()");
        assert!(
            set < builder,
            "run() must set the certificate variables before it builds the app"
        );
    }

    #[test]
    fn the_startup_clone_token_push_runs_in_its_own_task_after_the_bind() {
        // Reading the link can take a while (keychain, userinfo, `gh auth
        // token`): neither the health wait nor the provider warm-up may wait
        // for it. Whitespace removed, so line wrapping doesn't matter.
        let source: String = app_source().split_whitespace().collect();
        let call = format!("github_link::{}()", "push_clone_token");
        assert_eq!(source.matches(&call).count(), 1, "run() pushes it once");
        let spawned = format!("tauri::async_runtime::spawn(crate::shell::{call})");
        let spawn = source
            .find(&spawned)
            .expect("the startup push is spawned as its own task, not awaited");
        let bound = source
            .find(&format!("{}(warm_up_start)", "wait_until_bound"))
            .expect("the warm-up waits for the bind");
        assert!(
            bound < spawn,
            "the push starts only once the backend has bound"
        );
    }

    #[test]
    fn the_main_window_has_the_navigation_guard() {
        // Without it, the window can go back to the startup placeholder once
        // the app has loaded, and stay there. Whitespace removed, so line
        // wrapping doesn't matter.
        let source: String = app_source().split_whitespace().collect();
        let builder = source
            .find(&format!(
                "WebviewWindowBuilder::new(app,shell::startup_window::{},",
                "MAIN_WINDOW"
            ))
            .expect("setup() builds the main window");
        let built = builder
            + source[builder..]
                .find(".build()?")
                .expect("the main window is built");
        assert!(
            source[builder..built].contains(&format!(
                ".on_navigation(shell::startup_window::{}(app_url.clone()))",
                "guard_main_navigation"
            )),
            "the main window's builder must install guard_main_navigation"
        );
    }

    #[test]
    fn a_second_launch_opens_the_main_window_as_the_tray_and_the_dock_do() {
        // shell::lifecycle::open_main_window shows a window that a close hid
        // and looks it up as a window (its own tests say why). Whitespace
        // removed, so line wrapping doesn't matter.
        let source: String = app_source().split_whitespace().collect();
        let plugin = source
            .find(&format!("{}::init(", "tauri_plugin_single_instance"))
            .expect("run() registers the single-instance plugin");
        assert!(
            source[plugin..].starts_with(&format!(
                "tauri_plugin_single_instance::init(|app,_argv,_cwd|{{shell::lifecycle::{}(app)}})",
                "open_main_window"
            )),
            "a second launch must open the main window with shell::lifecycle::open_main_window"
        );
    }

    #[test]
    fn close_requests_go_to_the_lifecycle_handler() {
        // It decides whether a close hides the main window or quits.
        let source: String = app_source().split_whitespace().collect();
        assert!(
            source.contains(&format!(
                "iflettauri::WindowEvent::CloseRequested{{api,..}}=event{{shell::lifecycle::{}(window,api);}}",
                "on_close_requested"
            )),
            "on_window_event must hand close requests to shell::lifecycle::on_close_requested"
        );
    }

    #[test]
    fn the_app_runs_with_the_lifecycle_run_event_handler() {
        // Its RunEvent::Exit arm runs the shutdown of every orderly quit, a
        // window that only hides included. Whitespace removed, so line
        // wrapping doesn't matter.
        let source: String = app_source().split_whitespace().collect();
        assert!(
            source.contains(&format!(".run(shell::lifecycle::{});", "on_run_event")),
            "run() must run the app with shell::lifecycle::on_run_event"
        );
        assert!(
            !source.contains(&format!("WindowEvent::{}", "Destroyed")),
            "the shutdown runs at RunEvent::Exit, not when a window is destroyed"
        );
    }

    /// The zbus `package` depends on in Cargo.lock (`lock`): the version its
    /// dependency entry names (`"zbus 5.19.0"`, maybe with a source after
    /// it), or, for a bare `"zbus"`, the version of the only zbus there is.
    fn zbus_dependency(lock: &str, package: &str) -> Option<String> {
        let value = |block: &str, key: &str| {
            block.lines().find_map(|line| {
                line.strip_prefix(&format!("{key} = \""))?
                    .strip_suffix('"')
                    .map(str::to_string)
            })
        };
        let blocks: Vec<&str> = lock.split("[[package]]").collect();
        let block = blocks
            .iter()
            .find(|block| value(block, "name").as_deref() == Some(package))?;
        let named = block.lines().find_map(|line| {
            let entry = line
                .trim()
                .trim_end_matches(',')
                .strip_prefix('"')?
                .strip_suffix('"')?;
            let mut words = entry.split_whitespace();
            (words.next() == Some("zbus")).then(|| words.next().map(str::to_string))
        })?;
        named.or_else(|| {
            let mut versions = blocks
                .iter()
                .filter(|block| value(block, "name").as_deref() == Some("zbus"))
                .filter_map(|block| value(block, "version"));
            match (versions.next(), versions.next()) {
                (Some(version), None) => Some(version),
                _ => None,
            }
        })
    }

    #[test]
    fn the_app_and_the_single_instance_plugin_use_the_same_zbus() {
        // single_instance_can_start reads the session bus address with the
        // app's zbus to tell whether the plugin's zbus can read it: that
        // holds only while both are the same zbus.
        let two = "[[package]]\nname = \"fleetify-app\"\ndependencies = [\n \"zbus 4.4.0\",\n]\n\n\
                   [[package]]\nname = \"tauri-plugin-single-instance\"\n\
                   dependencies = [\n \"tokio\",\n \"zbus 5.19.0 (registry+x)\",\n]\n";
        assert_eq!(
            zbus_dependency(two, "fleetify-app").as_deref(),
            Some("4.4.0")
        );
        assert_eq!(
            zbus_dependency(two, "tauri-plugin-single-instance").as_deref(),
            Some("5.19.0")
        );
        let one = "[[package]]\nname = \"zbus\"\nversion = \"5.19.0\"\n\n\
                   [[package]]\nname = \"fleetify-app\"\n\
                   dependencies = [\n \"zbus_names\",\n \"zbus\",\n]\n";
        assert_eq!(
            zbus_dependency(one, "fleetify-app").as_deref(),
            Some("5.19.0")
        );

        let lock = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.lock"),
        )
        .expect("read the workspace's Cargo.lock");
        let app = zbus_dependency(&lock, "fleetify-app");
        assert!(app.is_some(), "Cargo.lock lists fleetify-app's zbus");
        assert_eq!(
            app,
            zbus_dependency(&lock, "tauri-plugin-single-instance"),
            "fleetify-app and tauri-plugin-single-instance must use the same zbus"
        );
    }

    /// The test below, by the name the test harness gives it.
    #[cfg(target_os = "linux")]
    const SESSION_BUS_TEST: &str =
        "tests::single_instance_is_off_when_zbus_cant_read_the_session_bus_address";

    /// Runs in child processes of this test binary, one per session bus
    /// address, so no test changes this process's environment.
    #[cfg(target_os = "linux")]
    #[test]
    fn single_instance_is_off_when_zbus_cant_read_the_session_bus_address() {
        const EXPECTED: &str = "FLEETIFY_TEST_SINGLE_INSTANCE";
        if let Ok(expected) = std::env::var(EXPECTED) {
            // In a child: this process's environment is the case.
            assert_eq!(super::single_instance_can_start(), expected == "on");
            return;
        }
        // No bus socket in it: what zbus falls back to without an address.
        let runtime_dir = tempfile::tempdir().unwrap();
        let cases = [
            // Set when there is no session bus. zbus can't read them, and
            // the plugin's Linux setup panics on what it can't read.
            (Some("disabled:"), "off"),
            (Some("/dev/null"), "off"),
            (Some("autolaunch:"), "off"),
            (Some(""), "off"),
            // Read fine, though no bus answers there: the plugin then starts
            // the app without single instance by itself.
            (Some("unix:path=/nonexistent/fleetify-test/bus"), "on"),
            (None, "on"),
        ];
        for (address, expected) in cases {
            let mut child = fleetify_core::process::command(std::env::current_exe().unwrap());
            child
                .args(["--exact", SESSION_BUS_TEST, "--test-threads=1"])
                .env(EXPECTED, expected)
                .env("XDG_RUNTIME_DIR", runtime_dir.path());
            match address {
                Some(address) => child.env("DBUS_SESSION_BUS_ADDRESS", address),
                None => child.env_remove("DBUS_SESSION_BUS_ADDRESS"),
            };
            let output = child.output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "address {address:?}: single instance should be {expected}\n{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    /// The plugin's Linux setup also unwraps the D-Bus name and object path
    /// it builds from the bundle identifier (`com.fleetify.app`).
    #[cfg(target_os = "linux")]
    #[test]
    fn the_single_instance_dbus_name_built_from_the_identifier_is_valid() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let identifier = config["identifier"].as_str().unwrap();
        // As the plugin builds them (platform_impl/linux.rs).
        let name = format!("{identifier}.SingleInstance");
        let path = format!("/{}", name.replace('.', "/").replace('-', "_"));
        assert!(
            zbus::names::WellKnownName::try_from(name.as_str()).is_ok(),
            "{name}"
        );
        assert!(
            zbus::zvariant::ObjectPath::try_from(path.as_str()).is_ok(),
            "{path}"
        );
    }
}
