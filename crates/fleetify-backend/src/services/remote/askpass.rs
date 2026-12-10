//! Askpass mode. ssh runs the Fleetify binary as its `SSH_ASKPASS` program,
//! with the question as its only argument and the two variables below
//! (set by [`ssh_cmd::askpass_env`](super::ssh_cmd::askpass_env)).
//! [`run_if_requested`], first thing in `main`, posts the question to the
//! running backend and prints the answer for ssh. It runs before any UI,
//! runtime or logging starts, so it uses only std (and serde_json, which
//! keeps no state).

use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use super::prompts::PROMPT_TIMEOUT;

/// The backend endpoint the question goes to.
pub const ENV_URL: &str = "FLEETIFY_ASKPASS_URL";
/// The token that ties the question to its ssh run.
pub const ENV_TOKEN: &str = "FLEETIFY_ASKPASS_TOKEN";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// The backend holds the request until the user answers or the prompt times
/// out; past that and a margin, the backend is stuck.
const READ_TIMEOUT: Duration = Duration::from_secs(PROMPT_TIMEOUT.as_secs() + 30);
/// Most bytes read from the backend's response.
const MAX_RESPONSE_BYTES: u64 = 64 * 1024;

/// When this process is ssh's askpass program (both variables set): asks
/// the question in `argv[1]`, prints the answer and a newline, and returns
/// the exit code: 0 with an answer, 1 when the user cancelled or anything
/// failed. `None` otherwise, and the app starts as usual.
pub fn run_if_requested() -> Option<i32> {
    let url = std::env::var_os(ENV_URL)?;
    let token = std::env::var_os(ENV_TOKEN)?;
    let prompt = std::env::args_os().nth(1).unwrap_or_default();
    Some(answer_prompt(
        &url,
        &token,
        &prompt,
        &mut io::stdout().lock(),
    ))
}

/// [`run_if_requested`] once the variables are read, writing to `out`.
fn answer_prompt(url: &OsStr, token: &OsStr, prompt: &OsStr, out: &mut impl Write) -> i32 {
    let (Some(url), Some(token)) = (url.to_str(), token.to_str()) else {
        eprintln!("fleetify askpass: {ENV_URL} and {ENV_TOKEN} must be UTF-8");
        return 1;
    };
    // Errors name what failed, never the token or an answer.
    match request(url, token, &prompt.to_string_lossy()) {
        Ok(Some(answer)) => match writeln!(out, "{answer}").and_then(|()| out.flush()) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("fleetify askpass: couldn't write the answer: {e}");
                1
            }
        },
        Ok(None) => 1,
        Err(e) => {
            eprintln!("fleetify askpass: {e}");
            1
        }
    }
}

/// Posts `prompt` with `token` to the backend at `url`, which must be
/// `http://127.0.0.1:<port>/…` or `http://localhost:<port>/…`, and waits
/// for the user: `Some(answer)`, or `None` when they cancelled.
pub fn request(url: &str, token: &str, prompt: &str) -> io::Result<Option<String>> {
    let (port, path) = loopback_target(url)?;
    let body = serde_json::json!({ "token": token, "prompt": prompt }).to_string();
    // The access guard refuses a request addressed to any other host.
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    // 127.0.0.1 even for `localhost`, which can resolve to ::1 where the
    // backend doesn't listen.
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    read_answer(stream)
}

/// The port and path of `url`, if it is `http://127.0.0.1:<port>/…` or
/// `http://localhost:<port>/…` with a path that fits a request line.
fn loopback_target(url: &str) -> io::Result<(u16, &str)> {
    let refused = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the askpass URL must be http://127.0.0.1:<port>/…",
        )
    };
    let rest = url.strip_prefix("http://").ok_or_else(refused)?;
    let (authority, path) = rest.split_at(rest.find('/').ok_or_else(refused)?);
    let (host, port) = authority.rsplit_once(':').ok_or_else(refused)?;
    if host != "127.0.0.1" && host != "localhost" {
        return Err(refused());
    }
    let port = Some(port)
        .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|p| p.parse::<u16>().ok())
        .filter(|&p| p != 0)
        .ok_or_else(refused)?;
    if !path.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(refused());
    }
    Ok((port, path))
}

/// The answer in the backend's response: 200 with `{"answer": "…"}` is
/// `Some`, 204 (cancelled) is `None`, anything else an error.
fn read_answer(response: impl Read) -> io::Result<Option<String>> {
    #[derive(serde::Deserialize)]
    struct Answer {
        answer: String,
    }
    let malformed = |what: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("malformed response from Fleetify ({what})"),
        )
    };

    let mut reader = BufReader::new(response.take(MAX_RESPONSE_BYTES));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let status = line
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| malformed("status line"))?;
    match status {
        200 => {}
        204 => return Ok(None),
        other => return Err(io::Error::other(format!("Fleetify answered HTTP {other}"))),
    }

    let mut content_length = None;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(malformed("headers"));
        }
        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                let len = value.trim().parse::<u64>();
                content_length = Some(len.map_err(|_| malformed("Content-Length"))?);
            }
        }
    }
    let mut body = Vec::new();
    match content_length {
        Some(len) => {
            reader.take(len).read_to_end(&mut body)?;
            if body.len() as u64 != len {
                return Err(malformed("body cut short"));
            }
        }
        None => {
            reader.read_to_end(&mut body)?;
        }
    }
    let answer: Answer = serde_json::from_slice(&body).map_err(|_| malformed("body"))?;
    Ok(Some(answer.answer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread::{self, JoinHandle};

    const PATH: &str = "/api/internal/remote/askpass";

    /// The request a test server saw: its head (request line and headers)
    /// and its body.
    struct Seen {
        head: String,
        body: serde_json::Value,
    }

    /// Serves one request on a loopback port, answering with `response`.
    fn serve_once(response: String) -> (u16, JoinHandle<Seen>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .expect("a Content-Length header")
                .parse()
                .unwrap();
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            reader.get_mut().write_all(response.as_bytes()).unwrap();
            Seen {
                head,
                body: serde_json::from_slice(&body).unwrap(),
            }
        });
        (port, server)
    }

    fn json_response(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    const NO_CONTENT: &str = "HTTP/1.1 204 No Content\r\n\r\n";

    fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(": "))
    }

    #[test]
    fn the_askpass_client_round_trips_through_http() {
        let (port, server) = serve_once(json_response("200 OK", r#"{"answer":"s3cret"}"#));
        let url = format!("http://127.0.0.1:{port}{PATH}");
        assert_eq!(request(&url, "t", "pw: ").unwrap(), Some("s3cret".into()));
        let seen = server.join().unwrap();
        assert!(
            seen.head.starts_with(&format!("POST {PATH} HTTP/1.1\r\n")),
            "{}",
            seen.head
        );
        let host = format!("127.0.0.1:{port}");
        assert_eq!(header(&seen.head, "Host"), Some(host.as_str()));
        assert_eq!(
            seen.body,
            serde_json::json!({"token": "t", "prompt": "pw: "})
        );

        // A cancelled prompt; `localhost` is still addressed as 127.0.0.1,
        // the name the access guard and the backend's socket expect.
        let (port, server) = serve_once(NO_CONTENT.to_owned());
        let url = format!("http://localhost:{port}{PATH}");
        assert_eq!(request(&url, "t", "pw: ").unwrap(), None);
        let host = format!("127.0.0.1:{port}");
        assert_eq!(
            header(&server.join().unwrap().head, "Host"),
            Some(host.as_str())
        );
    }

    #[test]
    fn the_askpass_client_refuses_non_loopback_urls() {
        assert!(request("http://example.com:80/x", "t", "p").is_err());
        for url in [
            "https://127.0.0.1:8765/x",
            "http://127.0.0.1/x",
            "http://127.0.0.1:8765",
            "http://127.0.0.1:0/x",
            "http://127.0.0.1:+80/x",
            "http://127.0.0.2:8765/x",
            "http://evil@127.0.0.1:8765/x",
            "http://[::1]:8765/x",
            "http://127.0.0.1:8765/x y",
            "http://127.0.0.1:8765/x\r\nX-Injected: 1",
        ] {
            let err = request(url, "t", "p").expect_err(url);
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{url}: {err}");
        }
    }

    #[test]
    fn a_refusal_is_an_error_that_never_shows_the_token() {
        let token = "tok-0123456789abcdef";
        for response in [
            json_response("403 Forbidden", r#"{"error":"forbidden"}"#),
            json_response("200 OK", r#"{"nope":true}"#),
        ] {
            let (port, server) = serve_once(response);
            let url = format!("http://127.0.0.1:{port}{PATH}");
            let err = request(&url, token, "pw: ").expect_err("an error");
            assert!(!err.to_string().contains(token), "{err}");
            server.join().unwrap();
        }
    }

    #[test]
    fn askpass_mode_prints_the_answer_for_ssh_or_fails_on_cancel() {
        let (port, server) = serve_once(json_response("200 OK", r#"{"answer":"s3cret"}"#));
        let url = format!("http://127.0.0.1:{port}{PATH}");
        let mut out = Vec::new();
        let code = answer_prompt(url.as_ref(), "t".as_ref(), "pw: ".as_ref(), &mut out);
        assert_eq!(
            (code, String::from_utf8(out).unwrap()),
            (0, "s3cret\n".into())
        );
        server.join().unwrap();

        let (port, server) = serve_once(NO_CONTENT.to_owned());
        let url = format!("http://127.0.0.1:{port}{PATH}");
        let mut out = Vec::new();
        let code = answer_prompt(url.as_ref(), "t".as_ref(), "pw: ".as_ref(), &mut out);
        assert_eq!((code, out), (1, Vec::new()));
        server.join().unwrap();
    }
}
