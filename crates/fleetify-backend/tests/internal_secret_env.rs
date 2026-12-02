//! Where the internal secret and the backend URL live once `serve()` has
//! started: in this process's memory, never in its environment. A variable
//! set there is inherited by every child process the app starts (agent CLIs,
//! the terminal, `run_command` shells, git), and the fleet sidecars get both
//! values explicitly in their own environment instead. The URL the secret is
//! sent to is the port the server bound, whatever an inherited
//! `FLEETIFY_BACKEND_URL` says.
//!
//! Its own test binary: the environment it sets is process-wide.

mod common;

use common::TestServer;

#[tokio::test]
async fn serve_keeps_the_secret_and_url_out_of_the_environment() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("FLEETIFY_NOAUTH", "1");
    std::env::set_var("FLEETIFY_ISSUER", "http://127.0.0.1:1");
    std::env::set_var("FLEETIFY_AUDIENCE", "http://127.0.0.1:8765");
    std::env::set_var("FLEET_DB_URL", "sqlite::memory:");
    std::env::set_var("FLEETIFY_HOME", home.path());
    std::env::set_var("FLEETIFY_CLAUDE_BG_AUTODETECT", "0");
    std::env::remove_var("FLEETIFY_INTERNAL_SECRET");
    // Inherited from whatever started the app: never where the secret goes.
    std::env::set_var("FLEETIFY_BACKEND_URL", "http://203.0.113.7:9");

    let server = TestServer::start().await;

    assert!(
        std::env::var_os("FLEETIFY_INTERNAL_SECRET").is_none(),
        "serve() must not put the internal secret in the process environment"
    );
    assert_eq!(
        std::env::var("FLEETIFY_BACKEND_URL").as_deref(),
        Ok("http://203.0.113.7:9"),
        "serve() leaves the environment as it found it"
    );

    // The sidecars are told the bound loopback port, not the inherited URL
    // (the env every built-in sidecar's MCP config carries)…
    let env: std::collections::HashMap<&str, String> =
        fleetify_backend::services::internal_auth::sidecar_env("s1")
            .into_iter()
            .collect();
    assert_eq!(
        env["FLEETIFY_BACKEND_URL"],
        format!("http://127.0.0.1:{}", server.port())
    );
    // …and still get the secret, explicitly, in their own environment.
    let secret = env["FLEETIFY_INTERNAL_SECRET"].as_str();
    assert_eq!(secret.len(), 64, "32 random bytes, hex");

    // That secret is the one the internal routes accept: past the secret
    // check, the empty caller id is what the route answers (400), where a
    // wrong secret gets a 403.
    let accepted = server
        .client_without_token()
        .get(server.url("/api/internal/memory?caller_session_id="))
        .header("X-Fleet-Internal", secret)
        .send()
        .await
        .unwrap();
    assert_eq!(accepted.status(), 400);
    let refused = server
        .client_without_token()
        .get(server.url("/api/internal/memory?caller_session_id="))
        .header("X-Fleet-Internal", "wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 403);
}
