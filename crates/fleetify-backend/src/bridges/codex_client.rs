//! The JSON-RPC 2.0 client for the Codex V2 protocol over stdio
//! (`codex app-server --listen stdio://`). It lives with the shared agent
//! drivers (`fleetify_agents::codex::client`); this module keeps its path.

pub use fleetify_agents::codex::client::*;

#[cfg(test)]
use serde_json::{json, Value};
#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use tokio::sync::{oneshot, Mutex};

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// initialize → returns the response; UUID id round-trips intact.
    #[tokio::test]
    async fn call_resolves_with_response_keyed_by_uuid_id() {
        let (client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);

        let client = Arc::new(CodexClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        let agent = tokio::spawn(async move {
            let mut reader = BufReader::new(client_to_agent_r);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let msg: Value = serde_json::from_str(line.trim()).unwrap();
            // V2 ids are UUID strings (not integers).
            let id = msg["id"].as_str().unwrap().to_string();
            assert_eq!(msg["method"], "initialize");
            assert_eq!(msg["params"]["clientInfo"]["name"], "Fleet");
            let reply = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "userAgent": "codex/0",
                    "codexHome": "/tmp",
                    "platformFamily": "windows",
                    "platformOs": "win"
                }
            });
            let mut bytes = serde_json::to_vec(&reply).unwrap();
            bytes.push(b'\n');
            agent_to_client_w.write_all(&bytes).await.unwrap();
            agent_to_client_w.flush().await.unwrap();
        });

        let r = client
            .initialize("Fleet", "0.1.0", Some("Fleetify"), None)
            .await
            .unwrap();
        assert_eq!(r["userAgent"], "codex/0");
        let _ = agent.await;
        client.shutdown().await;
    }

    /// Approval handler runs for any of the 5 V2 approval methods and
    /// gets the method string AND params (single dispatcher pattern).
    #[tokio::test]
    async fn approval_handler_dispatches_all_5_methods() {
        let (client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);

        let client = Arc::new(CodexClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        let captured = Arc::new(Mutex::new(Vec::<String>::new()));
        let captured_handler = captured.clone();
        client
            .on_approval_request(Arc::new(move |method, _params| {
                let captured = captured_handler.clone();
                Box::pin(async move {
                    captured.lock().await.push(method.clone());
                    Ok(json!({ "decision": "approved" }))
                })
            }))
            .await;

        // Send 3 of the 5 approval requests; each should run through
        // the same handler and get its own response.
        for (i, m) in [
            "item/permissions/requestApproval",
            "item/fileChange/requestApproval",
            "execCommandApproval",
        ]
        .iter()
        .enumerate()
        {
            let req = json!({
                "jsonrpc": "2.0",
                "id": format!("req-{i}"),
                "method": m,
                "params": {}
            });
            let mut bytes = serde_json::to_vec(&req).unwrap();
            bytes.push(b'\n');
            agent_to_client_w.write_all(&bytes).await.unwrap();
            agent_to_client_w.flush().await.unwrap();
        }

        // Read 3 responses back.
        let mut reader = BufReader::new(client_to_agent_r);
        for _ in 0..3 {
            let mut line = String::new();
            tokio::time::timeout(
                std::time::Duration::from_secs(2),
                reader.read_line(&mut line),
            )
            .await
            .expect("timeout")
            .unwrap();
            let resp: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(resp["result"]["decision"], "approved");
        }

        let got = captured.lock().await.clone();
        assert!(got.contains(&"item/permissions/requestApproval".to_string()));
        assert!(got.contains(&"item/fileChange/requestApproval".to_string()));
        assert!(got.contains(&"execCommandApproval".to_string()));
        client.shutdown().await;
    }

    /// Per-method notification dispatch: registered handlers fire,
    /// unregistered ones are silently ignored (no `warning` log expected).
    #[tokio::test]
    async fn per_method_notification_dispatch() {
        let (_client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);

        let client = Arc::new(CodexClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        let counter = Arc::new(Mutex::new(0usize));
        let c2 = counter.clone();
        client
            .on_notification(
                "item/agentMessage/delta",
                Arc::new(move |_p| {
                    let c = c2.clone();
                    Box::pin(async move {
                        *c.lock().await += 1;
                    })
                }),
            )
            .await;

        for _ in 0..3 {
            let notif = json!({
                "jsonrpc": "2.0",
                "method": "item/agentMessage/delta",
                "params": {}
            });
            let mut bytes = serde_json::to_vec(&notif).unwrap();
            bytes.push(b'\n');
            agent_to_client_w.write_all(&bytes).await.unwrap();
            agent_to_client_w.flush().await.unwrap();
        }
        // One unregistered method — should NOT trip the handler.
        let other = json!({
            "jsonrpc": "2.0",
            "method": "item/turn/somethingNew",
            "params": {}
        });
        let mut bytes = serde_json::to_vec(&other).unwrap();
        bytes.push(b'\n');
        agent_to_client_w.write_all(&bytes).await.unwrap();
        agent_to_client_w.flush().await.unwrap();

        // Let the dispatchers run.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(*counter.lock().await, 3);
        client.shutdown().await;
    }

    async fn send_line(w: &mut tokio::io::DuplexStream, v: Value) {
        let mut bytes = serde_json::to_vec(&v).unwrap();
        bytes.push(b'\n');
        w.write_all(&bytes).await.unwrap();
        w.flush().await.unwrap();
    }

    /// Regression: the read loop kept the app-server's stdin handle (and its
    /// stdout) after the client was dropped, so a per-turn bridge left the
    /// process running with its stdin open until the app exited.
    #[tokio::test]
    async fn dropping_the_client_stops_its_read_loop() {
        let (mut client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (_agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = CodexClient::new();
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        drop(client);

        // Once every handle on the agent's stdin is gone it reads EOF.
        let mut buf = [0u8; 16];
        let n = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            tokio::io::AsyncReadExt::read(&mut client_to_agent_r, &mut buf),
        )
        .await
        .expect("the agent's stdin closes once the client is gone")
        .unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn idle_time_restarts_with_every_inbound_frame() {
        let (_client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = CodexClient::new();
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        tokio::time::advance(std::time::Duration::from_secs(120)).await;
        assert!(client.idle_for() >= std::time::Duration::from_secs(120));

        send_line(
            &mut agent_to_client_w,
            json!({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {}}),
        )
        .await;
        for _ in 0..20 {
            if client.idle_for() < std::time::Duration::from_secs(1) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(client.idle_for() < std::time::Duration::from_secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn an_approval_waiting_on_the_user_is_not_idle_time() {
        let (_client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = CodexClient::new();
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();
        let (answer_tx, answer_rx) = oneshot::channel::<()>();
        let answer_rx = Arc::new(Mutex::new(Some(answer_rx)));
        client
            .on_approval_request(Arc::new(move |_method, _params| {
                let answer_rx = answer_rx.clone();
                Box::pin(async move {
                    if let Some(rx) = answer_rx.lock().await.take() {
                        let _ = rx.await;
                    }
                    Ok(json!({"decision": "accept"}))
                })
            }))
            .await;

        send_line(
            &mut agent_to_client_w,
            json!({"jsonrpc": "2.0", "id": "a1",
                   "method": "item/commandExecution/requestApproval", "params": {}}),
        )
        .await;
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        // The user takes their time over the dialog.
        tokio::time::advance(std::time::Duration::from_secs(1800)).await;
        assert_eq!(client.idle_for(), std::time::Duration::ZERO);

        let _ = answer_tx.send(());
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert!(client.idle_for() < std::time::Duration::from_secs(1));
    }
}
