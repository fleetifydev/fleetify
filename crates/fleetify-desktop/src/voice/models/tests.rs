use super::*;

/// A pin for `bytes`, as if they were a model file.
fn pin_for(bytes: &[u8]) -> Pin {
    Pin {
        revision: "0123456789abcdef0123456789abcdef01234567",
        sha256: Box::leak(hex(&Sha256::digest(bytes)).into_boxed_str()),
        size: bytes.len() as u64,
    }
}

#[test]
fn the_hex_of_a_digest_is_what_sha256sum_prints() {
    assert_eq!(
        hex(&Sha256::digest(b"hello")),
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
}

#[test]
fn the_verifier_accepts_exactly_the_pinned_bytes() {
    let pin = pin_for(b"model bytes");
    let mut v = Verifier::new(pin);
    v.update(b"model ").unwrap();
    v.update(b"bytes").unwrap();
    assert_eq!(v.finish(), Ok(()));
}

#[test]
fn the_verifier_refuses_other_bytes_of_the_same_size() {
    let pin = pin_for(b"model bytes");
    let mut v = Verifier::new(pin);
    v.update(b"MODEL BYTES").unwrap();
    assert!(v.finish().is_err());
}

#[test]
fn the_verifier_refuses_a_short_file() {
    let pin = pin_for(b"model bytes");
    let mut v = Verifier::new(pin);
    v.update(b"model").unwrap();
    assert!(v.finish().is_err());
}

#[test]
fn the_verifier_stops_at_the_first_byte_past_the_size() {
    let pin = pin_for(b"model bytes");
    let mut v = Verifier::new(pin);
    v.update(b"model bytes").unwrap();
    assert!(v.update(b"!").is_err());
}

#[test]
fn a_file_is_checked_by_size_and_hash() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ggml-test.bin");
    let pin = pin_for(b"model bytes");
    std::fs::write(&path, b"model bytes").unwrap();
    assert_eq!(verify_file(&path, pin), Ok(()));
    std::fs::write(&path, b"MODEL BYTES").unwrap();
    assert!(verify_file(&path, pin).is_err());
    std::fs::write(&path, b"model bytes and more").unwrap();
    assert!(verify_file(&path, pin).is_err());
}

#[test]
fn a_model_is_downloaded_from_its_pinned_commit() {
    let pin = pin_for(b"x");
    let url = url_for(&pin, "ggml-base.bin");
    assert_eq!(
            url,
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/0123456789abcdef0123456789abcdef01234567/ggml-base.bin"
        );
    assert!(!url.contains("/resolve/main/"));
}

/// A table with a pinned model whose file is `bytes`, and an unpinned one.
fn test_table(bytes: &[u8]) -> &'static [ModelDef] {
    Box::leak(Box::new([
        ModelDef {
            id: "pinned",
            name: "Pinned",
            file: "ggml-pinned.bin",
            size_mb: 0,
            pin: Some(pin_for(bytes)),
        },
        ModelDef {
            id: "unpinned",
            name: "Unpinned",
            file: "ggml-unpinned.bin",
            size_mb: 0,
            pin: None,
        },
    ]))
}

/// A model the table has no pin for is refused before any download, and
/// a file of it on disk is never handed to whisper.cpp.
#[test]
fn an_unpinned_model_is_neither_downloaded_nor_loaded() {
    let table = test_table(b"the real model");
    let dir = tempfile::tempdir().unwrap();
    let reply = download_plan(table, "unpinned").expect_err("unpinned");
    assert_eq!(reply["code"], "MODEL_UNPINNED");
    std::fs::write(dir.path().join("ggml-unpinned.bin"), b"not a checked model").unwrap();
    assert_eq!(resolve_model_path_in(dir.path(), table, "unpinned"), None);
    assert_eq!(
        download_plan(table, "nope").unwrap_err()["code"],
        "BAD_MODEL"
    );
    assert_eq!(
        download_plan(table, "pinned").unwrap().1,
        pin_for(b"the real model")
    );
}

/// A pinned model on disk is loaded only when its file checks out.
#[test]
fn a_pinned_model_is_loaded_only_when_it_checks_out() {
    let table = test_table(b"the real model");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ggml-pinned.bin");
    std::fs::write(&path, b"THE REAL MODEL").unwrap();
    assert_eq!(resolve_model_path_in(dir.path(), table, "pinned"), None);
    assert!(!path.exists(), "a file that fails its pin is removed");
    std::fs::write(&path, b"the real model").unwrap();
    assert_eq!(
        resolve_model_path_in(dir.path(), table, "pinned"),
        Some(path.clone())
    );
    // Asked for the unpinned one, the pinned one that checks out is used.
    assert_eq!(
        resolve_model_path_in(dir.path(), table, "unpinned"),
        Some(path)
    );
}

fn downloaded(list: &Value, id: &str) -> bool {
    list["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .unwrap_or_else(|| panic!("{id} isn't listed"))["downloaded"]
        == true
}

/// A model shows as downloaded only when its file checks out. One that
/// fails its pin is removed, so the picker offers to download it again.
#[test]
fn a_model_is_listed_as_downloaded_only_when_it_checks_out() {
    let table = test_table(b"the real model");
    let dir = tempfile::tempdir().unwrap();
    let pinned = dir.path().join("ggml-pinned.bin");
    assert!(!downloaded(&list_in(dir.path(), table), "pinned"));

    std::fs::write(&pinned, b"THE REAL MODEL").unwrap();
    assert!(!downloaded(&list_in(dir.path(), table), "pinned"));
    assert!(!pinned.exists(), "a file that fails its pin is removed");

    std::fs::write(&pinned, b"the real model").unwrap();
    assert!(downloaded(&list_in(dir.path(), table), "pinned"));

    // A file of a model without a pin can't be checked: not downloaded.
    std::fs::write(dir.path().join("ggml-unpinned.bin"), b"x").unwrap();
    assert!(!downloaded(&list_in(dir.path(), table), "unpinned"));
}

/// Every model in the app's table is pinned to the same commit.
#[test]
fn every_model_in_the_table_is_pinned_to_the_revision() {
    for m in MODELS {
        let pin = m.pin.unwrap_or_else(|| panic!("{} has no pin", m.id));
        assert_eq!(pin.revision, REVISION, "{}", m.id);
    }
}

/// Every pin in the table is well formed: a full commit id, a SHA-256,
/// and a size that matches the size the picker shows.
#[test]
fn every_pin_in_the_table_is_well_formed() {
    let lower_hex = |s: &str, len: usize| {
        s.len() == len
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    for m in MODELS {
        let Some(pin) = m.pin else { continue };
        assert!(
            lower_hex(pin.revision, 40),
            "{}: revision {}",
            m.id,
            pin.revision
        );
        assert!(lower_hex(pin.sha256, 64), "{}: sha256 {}", m.id, pin.sha256);
        let shown = u64::from(m.size_mb) * 1_000_000;
        assert!(
            pin.size.abs_diff(shown) <= shown / 50,
            "{}: {} bytes doesn't match the {} MB shown",
            m.id,
            pin.size,
            m.size_mb
        );
    }
}

/// Fails while any model lacks its pin (see the table).
#[test]
fn release_check_every_model_is_pinned() {
    let missing: Vec<&str> = MODELS
        .iter()
        .filter(|m| m.pin.is_none())
        .map(|m| m.id)
        .collect();
    assert!(missing.is_empty(), "models without a pin: {missing:?}");
}

/// A local server that answers one request with `body`, and the URL to
/// ask it at.
fn serve_once(body: Vec<u8>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut req = [0u8; 2048];
        let _ = sock.read(&mut req);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = sock.write_all(head.as_bytes());
        let _ = sock.write_all(&body);
    });
    format!("http://{addr}/ggml-test.bin")
}

#[tokio::test]
async fn a_download_that_checks_out_is_moved_into_place() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("ggml-test.bin");
    let pin = pin_for(b"the real model");
    let url = serve_once(b"the real model".to_vec());

    let reply = download_to(&url, &dest, pin, &AtomicBool::new(false), |_, _| {}).await;

    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(std::fs::read(&dest).unwrap(), b"the real model");
    assert!(!dest.with_extension("part").exists());
}

#[tokio::test]
async fn a_download_that_does_not_check_out_is_thrown_away() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("ggml-test.bin");
    let pin = pin_for(b"the real model");
    // Same size, other bytes.
    let url = serve_once(b"THE REAL MODEL".to_vec());

    let reply = download_to(&url, &dest, pin, &AtomicBool::new(false), |_, _| {}).await;

    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["code"], "CHECKSUM_MISMATCH", "{reply}");
    assert!(!dest.exists());
    assert!(!dest.with_extension("part").exists());
}

#[tokio::test]
async fn a_download_of_another_size_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("ggml-test.bin");
    let pin = pin_for(b"the real model");
    let url = serve_once(b"the real model, and then some".to_vec());

    let reply = download_to(&url, &dest, pin, &AtomicBool::new(false), |_, _| {}).await;

    assert_eq!(reply["code"], "CHECKSUM_MISMATCH", "{reply}");
    assert!(!dest.exists());
    assert!(!dest.with_extension("part").exists());
}

/// A file already in place that doesn't check out, from an older build
/// or a broken download, is replaced rather than reported as there.
#[tokio::test]
async fn a_model_on_disk_that_does_not_check_out_is_downloaded_again() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("ggml-test.bin");
    std::fs::write(&dest, b"something else").unwrap();
    let pin = pin_for(b"the real model");
    let url = serve_once(b"the real model".to_vec());

    let reply = download_to(&url, &dest, pin, &AtomicBool::new(false), |_, _| {}).await;

    assert_eq!(reply["ok"], true, "{reply}");
    assert_ne!(reply["already"], true, "{reply}");
    assert_eq!(std::fs::read(&dest).unwrap(), b"the real model");
}
