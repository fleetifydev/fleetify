//! Credentials taken out of remote URLs and of text that may hold them.

/// `url` without its username and password, when it has any. A URL that
/// doesn't parse loses them the way free text does
/// ([`redact_url_credentials`]).
pub(crate) fn without_credentials(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        Ok(_) => url.to_string(),
        Err(_) => redact_url_credentials(url),
    }
}

/// `text` without the userinfo (`user:token@`, `token@`) of the URLs in it:
/// every `scheme://userinfo@host` becomes `scheme://host`. For free text that
/// can quote a remote URL, such as `git remote -v` output. An scp-style
/// `git@host:path` has no `://` and stays as it is. The userinfo ends at the
/// last `@` before the authority ends (at `/`, `?`, `#` or whitespace), so a
/// password holding an `@` goes too.
pub(crate) fn redact_url_credentials(text: &str) -> String {
    let mut redacted = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (head, tail) = rest.split_at(start + "://".len());
        redacted.push_str(head);
        let authority_end = tail
            .find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .unwrap_or(tail.len());
        rest = match tail[..authority_end].rfind('@') {
            Some(userinfo_end) => &tail[userinfo_end + 1..],
            None => tail,
        };
    }
    redacted.push_str(rest);
    redacted
}
