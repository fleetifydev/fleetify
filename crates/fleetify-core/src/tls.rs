//! HTTP clients for servers outside this machine, trusting what the
//! operating system trusts.
//!
//! A client built straight from reqwest trusts only the public roots compiled
//! into the binary. Companies install their own CA on the machines they
//! manage, for internal servers and for gateways that inspect TLS, and such a
//! client fails on their networks with "invalid peer certificate:
//! UnknownIssuer". The clients here trust the bundled roots and the system's
//! store.
//!
//! Reading the system's store takes hundreds of milliseconds on macOS, where
//! it goes through the keychain, so it's read once per process and every
//! client shares the result. [`preload_in_background`] reads it at startup so
//! the first request doesn't wait. A CA installed while the app runs is
//! trusted after a restart.
//!
//! Clients for the app's own services come from [`crate::loopback`] instead:
//! they speak plain HTTP and never use a proxy.

use std::sync::{Arc, OnceLock};

/// The TLS settings every outbound client shares: the bundled public roots
/// and the system's store, read on first use.
pub fn client_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("ring supports the default protocol versions")
                .with_root_certificates(trusted_roots())
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

/// The bundled public roots, then whatever the system's store holds. A store
/// that can't be read leaves the bundled roots, so it's never worse than
/// trusting them alone.
fn trusted_roots() -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let system = rustls_native_certs::load_native_certs();
    for error in &system.errors {
        tracing::warn!(%error, "couldn't read part of the system's certificate store");
    }
    let (added, ignored) = roots.add_parsable_certificates(system.certs);
    tracing::debug!(added, ignored, "read the system's certificate store");
    roots
}

/// Reads the system's store on a background thread, so the first request
/// doesn't wait for it. Clients built meanwhile wait for the same read.
pub fn preload_in_background() {
    let spawned = std::thread::Builder::new()
        .name("tls-roots".into())
        .spawn(|| {
            client_config();
        });
    if let Err(error) = spawned {
        // Nothing is lost: the first client reads the store itself.
        tracing::debug!(%error, "couldn't start the thread that reads the system's certificate store");
    }
}

/// A reqwest client builder for servers outside this machine, in place of
/// `reqwest::Client::builder()`.
///
/// Its TLS settings are fixed, so the builder's own TLS options have no
/// effect on it: `add_root_certificate`, `tls_built_in_root_certs`,
/// `danger_accept_invalid_certs`, `min_tls_version`, `max_tls_version`,
/// `tls_sni` and `identity`. Its connections offer no ALPN protocol, which
/// suits HTTP/1.1, the only version reqwest is built with here.
pub fn http_client_builder() -> reqwest::ClientBuilder {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a client for servers outside this machine starts from reqwest's own builder"
    )]
    let builder = reqwest::Client::builder();
    builder.use_preconfigured_tls(rustls::ClientConfig::clone(&client_config()))
}

/// A reqwest client for servers outside this machine, in place of
/// `reqwest::Client::new()`.
///
/// # Panics
///
/// Like `reqwest::Client::new()`, only if the client can't be built at all.
pub fn http_client() -> reqwest::Client {
    http_client_builder()
        .build()
        .expect("a client with prebuilt TLS settings builds")
}

/// The redirect policy for clients that carry credentials: a redirect is
/// followed only to the origin (scheme, host and port) the request was sent
/// to, at most 10 times, and otherwise handed back as the response.
///
/// reqwest drops `Authorization`, `Cookie`, `Proxy-Authorization` and
/// `WWW-Authenticate` on a redirect to another host, but no other header: a
/// provider's `x-api-key`, a router's key header or a header the user set on
/// an MCP server would follow the redirect wherever it pointed, and so would
/// a body resent on a 307 or 308.
pub fn same_origin_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 10 {
            return attempt.error("too many redirects");
        }
        let same_origin = attempt
            .previous()
            .first()
            .is_some_and(|first| first.origin() == attempt.url().origin());
        if same_origin {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

/// [`http_client_builder`] for a client that carries credentials: it follows
/// redirects only within the origin it was sent to ([`same_origin_redirects`]).
pub fn credential_client_builder() -> reqwest::ClientBuilder {
    http_client_builder().redirect(same_origin_redirects())
}

/// [`http_client`] for requests that carry credentials
/// ([`credential_client_builder`]).
///
/// # Panics
///
/// Like `reqwest::Client::new()`, only if the client can't be built at all.
pub fn credential_client() -> reqwest::Client {
    credential_client_builder()
        .build()
        .expect("a client with prebuilt TLS settings builds")
}

/// A client builder for a service the user points the app at, such as an
/// Ollama server: [`crate::loopback::http_client_builder`] when `base` is on
/// this machine ([`crate::loopback::is_loopback_url`]), so what goes to it
/// never crosses a proxy, and [`credential_client_builder`] otherwise. Either
/// follows redirects only within the origin a request went to.
pub fn client_builder_for(base: &str) -> reqwest::ClientBuilder {
    if crate::loopback::is_loopback_url(base) {
        crate::loopback::http_client_builder().redirect(same_origin_redirects())
    } else {
        credential_client_builder()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A plain-HTTP server that answers every request with `answer(path)`,
    /// a full response head and body, and counts the requests it got.
    async fn server(
        answer: impl Fn(&str) -> String + Send + Sync + 'static,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                count.fetch_add(1, Ordering::SeqCst);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let _ = socket.write_all(answer(&path).as_bytes()).await;
            }
        });
        (origin, hits)
    }

    fn redirect_to(location: &str) -> String {
        format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    #[tokio::test]
    async fn a_client_for_a_local_service_follows_no_redirect_to_another_origin() {
        let (elsewhere, elsewhere_hits) =
            server(|_| "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into())
                .await;
        let target = format!("{elsewhere}/landed-elsewhere");
        let (origin, _) = server(move |_| redirect_to(&target)).await;
        assert!(crate::loopback::is_loopback_url(&origin));
        let resp = client_builder_for(&origin)
            .build()
            .unwrap()
            .get(format!("{origin}/api/tags"))
            .header("authorization", "Bearer k")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 307);
        assert_eq!(elsewhere_hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_credential_client_follows_no_redirect_to_another_origin() {
        let (elsewhere, elsewhere_hits) =
            server(|_| "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into())
                .await;
        let target = format!("{elsewhere}/landed-elsewhere");
        let (origin, _) = server(move |path| match path {
            "/same" => redirect_to("/landed"),
            "/landed" => {
                "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nlanded".into()
            }
            _ => redirect_to(&target),
        })
        .await;

        let client = credential_client();
        let resp = client
            .get(format!("{origin}/cross"))
            .header("x-api-key", "secret")
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            307,
            "the redirect comes back as the response"
        );
        assert_eq!(
            elsewhere_hits.load(Ordering::SeqCst),
            0,
            "the key went to another origin"
        );

        let resp = client
            .get(format!("{origin}/same"))
            .header("x-api-key", "secret")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.text().await.unwrap(), "landed");
    }

    #[test]
    fn the_system_store_is_read_once_per_process() {
        assert!(Arc::ptr_eq(&client_config(), &client_config()));
    }

    #[test]
    fn the_bundled_roots_are_always_trusted() {
        assert!(trusted_roots().len() >= webpki_roots::TLS_SERVER_ROOTS.len());
    }
}
