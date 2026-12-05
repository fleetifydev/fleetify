//! Which URLs may be opened, and opening one.

use super::*;

/// Why a link can't be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlRejected {
    /// It doesn't parse as an absolute URL (the parser's error).
    Unparsable(String),
    /// Its scheme is not http, https or mailto.
    Scheme(String),
    /// An http or https link without a host.
    NoHost,
    /// The serialized URL holds a `"`, whitespace or a control character,
    /// which a command line could act on.
    UnsafeCharacter(char),
    /// A mailto link with a field other than [`MAIL_FIELDS`]: some mail
    /// clients attach the local file an `attach` field names.
    MailField(String),
    /// A mailto link whose fields hold a `;`: some mail clients split fields
    /// on it as well as on `&`, so a field hidden in a value would get past
    /// [`MAIL_FIELDS`].
    MailSemicolon,
}

impl fmt::Display for UrlRejected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unparsable(error) => write!(f, "it isn't a URL ({error})"),
            Self::Scheme(scheme) => write!(
                f,
                "only http, https and mailto links are opened, not {scheme}:"
            ),
            Self::NoHost => write!(f, "it has no host"),
            Self::UnsafeCharacter(c) => write!(f, "it holds a character that isn't allowed: {c:?}"),
            Self::MailField(field) => {
                write!(f, "a mail link can't set the {field:?} field")
            }
            Self::MailSemicolon => write!(f, "a mail link's fields can't hold a ;"),
        }
    }
}

impl std::error::Error for UrlRejected {}

/// Why opening a link failed.
#[derive(Debug)]
pub enum OpenError {
    /// The link was refused, so nothing was launched.
    Rejected(UrlRejected),
    /// The system couldn't open it.
    Launch(io::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(rejected) => write!(f, "this link can't be opened: {rejected}"),
            Self::Launch(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// The fields a mailto link may fill in, compared case-insensitively: the
/// recipients, the subject and the body.
pub const MAIL_FIELDS: [&str; 5] = ["to", "cc", "bcc", "subject", "body"];

/// `raw` as a URL the system may open: an http or https link with a host,
/// or a mailto link that fills in only [`MAIL_FIELDS`], with no `;` in its
/// fields (some mail clients split on it too).
///
/// - An http or https link loses its username and password: the browser
///   never sees credentials a remote or a link carried.
/// - The serialized URL must hold no `"`, whitespace or control character.
///   The parser drops tabs and newlines and percent-encodes a `"` or space
///   in a path, query or fragment; what it keeps (a `"` in a host, a space
///   in a mailto address) is refused.
/// - Under WSL, `open::that` hands the URL to `wslview`, which runs it
///   through PowerShell, where `$(…)` runs and `$env:X` expands: a `$` or
///   backtick in the host is refused, and anywhere else it is
///   percent-encoded (`%24`, `%60`). The URL returned is that encoded form.
pub fn validate_external_url(raw: &str) -> Result<Url, UrlRejected> {
    let mut url = Url::parse(raw).map_err(|error| UrlRejected::Unparsable(error.to_string()))?;
    match url.scheme() {
        "http" | "https" => {
            if url.host_str().is_none_or(str::is_empty) {
                return Err(UrlRejected::NoHost);
            }
            // Can't fail: an http(s) URL with a host can have credentials.
            let _ = url.set_username("");
            let _ = url.set_password(None);
        }
        "mailto" => {
            // Fields split on `&` (RFC 6068); a client that also splits on
            // `;` would find a field hidden in a value.
            if url.query().is_some_and(|query| query.contains(';')) {
                return Err(UrlRejected::MailSemicolon);
            }
            if let Some((field, _)) = url
                .query_pairs()
                .find(|(field, _)| !MAIL_FIELDS.iter().any(|f| f.eq_ignore_ascii_case(field)))
            {
                return Err(UrlRejected::MailField(field.into_owned()));
            }
        }
        other => return Err(UrlRejected::Scheme(other.to_string())),
    }
    if let Some(c) = url
        .host_str()
        .and_then(|host| host.chars().find(|c| matches!(c, '$' | '`')))
    {
        return Err(UrlRejected::UnsafeCharacter(c));
    }
    if let Some(c) = url
        .as_str()
        .chars()
        .find(|c| *c == '"' || c.is_whitespace() || c.is_control())
    {
        return Err(UrlRejected::UnsafeCharacter(c));
    }
    if url.as_str().contains(['$', '`']) {
        let encoded = url.as_str().replace('$', "%24").replace('`', "%60");
        url = Url::parse(&encoded).map_err(|error| UrlRejected::Unparsable(error.to_string()))?;
    }
    Ok(url)
}

/// Opens `raw` with the system's default handler, when
/// [`validate_external_url`] accepts it. What is opened is the serialized
/// URL, never `raw` itself.
pub fn open_url(raw: &str) -> Result<(), OpenError> {
    let url = validate_external_url(raw).map_err(OpenError::Rejected)?;
    launch(url.as_str()).map_err(OpenError::Launch)
}
