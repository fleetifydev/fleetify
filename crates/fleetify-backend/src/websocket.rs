//! WebSocket connections to servers outside this machine.
//!
//! Like the HTTP clients in [`fleetify_core::tls`], they trust the bundled
//! public roots and the operating system's store, so they reach servers whose
//! certificate a company's own CA issued, and pass gateways that inspect TLS.
//! Plain `ws://` connections work the same as before.

use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Response;
use tokio_tungstenite::tungstenite::Error;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

/// Opens a WebSocket, in place of `tokio_tungstenite::connect_async`.
pub async fn connect<R>(
    request: R,
) -> Result<(WebSocketStream<MaybeTlsStream<TcpStream>>, Response), Error>
where
    R: IntoClientRequest + Unpin,
{
    let connector = Connector::Rustls(fleetify_core::tls::client_config());
    tokio_tungstenite::connect_async_tls_with_config(request, None, false, Some(connector)).await
}
