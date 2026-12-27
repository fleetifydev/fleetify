//! The embedded backend this process starts ([`fleetify_host::backend_ready`]),
//! under the path the shell has always used. lib.rs reads its port from
//! `FLEETIFY_BACKEND_PORT`, once.

pub use fleetify_host::backend_ready::*;

#[cfg(test)]
mod tests {
    /// Every `.rs` file under `dir`, at any depth.
    fn rust_files(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, files);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }

    #[test]
    fn only_lib_rs_reads_the_backend_port_from_the_environment() {
        // The variable's name as a string literal: env::var, var_os, env!
        // and option_env! all take it so. Built at run time so this test's
        // own source doesn't match.
        let name = format!("\"{}\"", ["FLEETIFY", "BACKEND", "PORT"].join("_"));
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        // The walk sees the whole shell, not just the top of it.
        for file in [
            src.join("lib.rs"),
            src.join("shell").join("backend_ready.rs"),
            src.join("shell").join("ipc").join("mod.rs"),
        ] {
            assert!(files.contains(&file), "{} wasn't scanned", file.display());
        }
        for file in &files {
            let source = std::fs::read_to_string(file).unwrap();
            let reads = source.matches(&name).count();
            if *file == src.join("lib.rs") {
                assert_eq!(
                    reads, 1,
                    "lib.rs reads FLEETIFY_BACKEND_PORT once, into port_from_env"
                );
            } else {
                assert_eq!(
                    reads,
                    0,
                    "{} reads the port itself: use backend_ready::bound_port()",
                    file.display()
                );
            }
        }
    }

    #[test]
    fn the_clients_of_the_apps_own_backend_never_use_a_proxy() {
        // reqwest's own builders use the proxy in HTTP_PROXY / ALL_PROXY,
        // with no exemption for loopback. Built at run time so this test's
        // own source doesn't match.
        let shared = format!("fleetify_core::loopback::{}()", "http_client_builder");
        let proxied = [
            format!("reqwest::Client::{}()", "new"),
            format!("reqwest::Client::{}()", "builder"),
            format!("Client::{}()", "default"),
        ];
        for (file, source) in [
            (
                "crates/fleetify-host/src/providers_setup.rs",
                include_str!("../../../crates/fleetify-host/src/providers_setup.rs"),
            ),
            (
                "crates/fleetify-host/src/routing_setup.rs",
                include_str!("../../../crates/fleetify-host/src/routing_setup.rs"),
            ),
            (
                "crates/fleetify-host/src/backend_ready.rs",
                include_str!("../../../crates/fleetify-host/src/backend_ready.rs"),
            ),
            ("shell/startup_window.rs", include_str!("startup_window.rs")),
            (
                "crates/memory-mcp/src/main.rs",
                include_str!("../../../crates/memory-mcp/src/main.rs"),
            ),
            (
                "crates/dispatch-mcp/src/main.rs",
                include_str!("../../../crates/dispatch-mcp/src/main.rs"),
            ),
            (
                "crates/browser-mcp/src/main.rs",
                include_str!("../../../crates/browser-mcp/src/main.rs"),
            ),
        ] {
            assert!(
                source.contains(&shared),
                "{file} doesn't build its client with {shared}"
            );
            for builder in &proxied {
                assert!(
                    !source.contains(builder.as_str()),
                    "{file} builds a client with {builder}, which sends the app's \
                     secrets through a proxy from the environment: use {shared}"
                );
            }
        }
    }
}
