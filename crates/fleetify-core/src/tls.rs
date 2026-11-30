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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_store_is_read_once_per_process() {
        assert!(Arc::ptr_eq(&client_config(), &client_config()));
    }

    #[test]
    fn the_bundled_roots_are_always_trusted() {
        assert!(trusted_roots().len() >= webpki_roots::TLS_SERVER_ROOTS.len());
    }
}
