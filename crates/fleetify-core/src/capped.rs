//! Reading a remote response body with a size cap.
//!
//! `Response::json`, `text` and `bytes` read the whole body into memory,
//! however large it is. A body from a server the app doesn't control (a
//! marketplace repository, an MCP server's OAuth metadata) could be made as
//! large as its server likes. [`read_capped`] stops at a limit instead.

/// Why [`read_capped`] returned no body.
#[derive(Debug, thiserror::Error)]
pub enum CappedReadError {
    /// The body is larger than the limit: by its `Content-Length`, or by
    /// what arrived.
    #[error("the response is larger than {limit} bytes")]
    TooLarge {
        /// The limit it went over.
        limit: usize,
    },
    /// Reading the body failed.
    #[error("couldn't read the response: {0}")]
    Read(#[from] reqwest::Error),
}

/// The whole body of `resp`, if it is at most `limit` bytes. A
/// `Content-Length` over the limit is refused before anything is read; a body
/// without one is read until it goes over.
pub async fn read_capped(
    mut resp: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, CappedReadError> {
    if resp.content_length().is_some_and(|len| len > limit as u64) {
        return Err(CappedReadError::TooLarge { limit });
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if body.len() + chunk.len() > limit {
            return Err(CappedReadError::TooLarge { limit });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A server that answers one request with `response`, verbatim.
    async fn serve_once(response: Vec<u8>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = socket.read(&mut buf).await;
            let _ = socket.write_all(&response).await;
        });
        url
    }

    async fn get(url: &str) -> reqwest::Response {
        crate::loopback::http_client_builder()
            .build()
            .unwrap()
            .get(url)
            .send()
            .await
            .unwrap()
    }

    fn with_length(body: &[u8]) -> Vec<u8> {
        let mut r = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    }

    /// The same body sent chunked, with no `Content-Length`.
    fn chunked(body: &[u8]) -> Vec<u8> {
        let mut r =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
        for part in body.chunks(16) {
            r.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
            r.extend_from_slice(part);
            r.extend_from_slice(b"\r\n");
        }
        r.extend_from_slice(b"0\r\n\r\n");
        r
    }

    #[tokio::test]
    async fn a_body_within_the_limit_is_read_whole() {
        let body = vec![b'x'; 100];
        for response in [with_length(&body), chunked(&body)] {
            let url = serve_once(response).await;
            assert_eq!(read_capped(get(&url).await, 100).await.unwrap(), body);
        }
    }

    #[tokio::test]
    async fn a_body_over_the_limit_is_refused_with_or_without_a_length() {
        let body = vec![b'x'; 101];
        for response in [with_length(&body), chunked(&body)] {
            let url = serve_once(response).await;
            assert!(matches!(
                read_capped(get(&url).await, 100).await,
                Err(CappedReadError::TooLarge { limit: 100 })
            ));
        }
    }
}
