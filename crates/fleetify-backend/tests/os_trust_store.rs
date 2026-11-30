//! Fleetify must trust the certificates the operating system trusts, not only
//! the public roots compiled into the binary.
//!
//! Companies install their own CA on the machines they manage: for internal
//! servers, and for gateways that inspect TLS. A client that ignores the
//! system store can't reach either, so on such a network sign-in, sync and
//! the model catalog all fail with "invalid peer certificate: UnknownIssuer".
//!
//! rustls-native-certs reads `SSL_CERT_FILE` in place of the platform store on
//! every OS, so a throwaway CA written there stands in for one an IT department
//! installed. The variable is process-wide and the store is read once per
//! process, which is why these tests live in a test binary of their own.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;

const DEADLINE: Duration = Duration::from_secs(10);

/// A CA and a server config for 127.0.0.1 that only that CA vouches for.
struct Authority {
    ca_pem: String,
    server: Arc<ServerConfig>,
}

fn authority(name: &str) -> Authority {
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    ca_params.distinguished_name.push(DnType::CommonName, name);
    let ca = CertifiedIssuer::self_signed(ca_params, KeyPair::generate().expect("CA key"))
        .expect("CA certificate");

    let leaf_key = KeyPair::generate().expect("server key");
    let mut leaf_params =
        CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("server params");
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf = leaf_params
        .signed_by(&leaf_key, &*ca)
        .expect("server certificate");

    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let server = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![leaf.der().clone()], key)
        .expect("server config");

    Authority {
        ca_pem: ca.pem(),
        server: Arc::new(server),
    }
}

/// The company's CA, installed as the system store. Runs once per process,
/// before any test builds a client.
fn company_ca() -> &'static Authority {
    static INSTALLED: OnceLock<(tempfile::TempDir, Authority)> = OnceLock::new();
    let (_, ca) = INSTALLED.get_or_init(|| {
        let ca = authority("Fleetify test company CA");
        let dir = tempfile::tempdir().expect("temp dir");
        let ca_file = dir.path().join("company-ca.pem");
        std::fs::write(&ca_file, &ca.ca_pem).expect("write CA file");
        std::env::set_var("SSL_CERT_FILE", &ca_file);
        (dir, ca)
    });
    ca
}

/// Answers one HTTPS request with `200 ok`.
async fn serve_https_once(config: Arc<ServerConfig>) -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        // A client that rejects the certificate ends the handshake here.
        let Ok(mut tls) = TlsAcceptor::from(config).accept(tcp).await else {
            return;
        };
        let mut request = Vec::new();
        let mut buf = [0u8; 4096];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            match tls.read(&mut buf).await {
                Ok(0) | Err(_) => return,
                Ok(n) => request.extend_from_slice(&buf[..n]),
            }
        }
        let _ = tls
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok")
            .await;
        let _ = tls.shutdown().await;
    });
    addr
}

/// Accepts one WebSocket over TLS and closes it.
async fn serve_wss_once(config: Arc<ServerConfig>) -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let Ok(tls) = TlsAcceptor::from(config).accept(tcp).await else {
            return;
        };
        if let Ok(mut ws) = tokio_tungstenite::accept_async(tls).await {
            let _ = ws.close(None).await;
        }
    });
    addr
}

/// The HTTP client every outbound call is built from: sign-in, the catalog,
/// the providers, GitHub.
#[tokio::test]
async fn http_client_trusts_a_ca_from_the_system_store() {
    let ca = company_ca();
    let addr = serve_https_once(ca.server.clone()).await;

    let client = fleetify_core::tls::http_client();
    let response = tokio::time::timeout(DEADLINE, client.get(format!("https://{addr}/")).send())
        .await
        .expect("request timed out")
        .unwrap_or_else(|e| panic!("a CA in the system store must be trusted: {e:?}"));

    assert_eq!(response.status(), 200);
    assert_eq!(response.text().await.unwrap(), "ok");
}

/// The WebSocket connection dashboard sync uses.
#[tokio::test]
async fn websocket_trusts_a_ca_from_the_system_store() {
    let ca = company_ca();
    let addr = serve_wss_once(ca.server.clone()).await;

    let (mut ws, _) = tokio::time::timeout(
        DEADLINE,
        fleetify_backend::websocket::connect(format!("wss://{addr}/")),
    )
    .await
    .expect("handshake timed out")
    .unwrap_or_else(|e| panic!("a CA in the system store must be trusted: {e:?}"));

    let _ = ws.close(None).await;
}

/// Trusting the system store must not mean trusting anything: a certificate
/// no trusted CA vouches for is still refused.
#[tokio::test]
async fn a_certificate_from_an_unknown_ca_is_still_refused() {
    company_ca();
    let stranger = authority("Unknown CA");
    let addr = serve_https_once(stranger.server.clone()).await;

    let result = tokio::time::timeout(
        DEADLINE,
        fleetify_core::tls::http_client()
            .get(format!("https://{addr}/"))
            .send(),
    )
    .await
    .expect("request timed out");

    let error = result.expect_err("a certificate from an unknown CA must be refused");
    assert!(
        format!("{error:?}").contains("UnknownIssuer"),
        "refused for the wrong reason: {error:?}"
    );
}
