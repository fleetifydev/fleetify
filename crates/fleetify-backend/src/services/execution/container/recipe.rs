//! The values a `docker-run` session's container is built from: the image,
//! the Dockerfile or compose file, and the compose service.
//!
//! Each one reaches the `docker` command line as an argument of its own, and
//! the image also lands in the compose file the scaffold writes. So each is
//! checked where it enters (the session API, the scaffold) and again where a
//! stored value is used, and from there on it travels as its own type: the
//! argv builders only take a value that has passed the check.

use std::fmt;

/// An image reference, `[registry[:port]/]name[:tag][@digest]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerImage(String);

/// The name of a service in a compose file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeService(String);

/// A Dockerfile or compose file path, relative to the project or absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerFile(String);

/// Longest image reference accepted. Docker caps a repository name at 255
/// characters, and a tag (128) and a digest (71) can follow it.
const MAX_IMAGE_LEN: usize = 512;
/// Longest compose service name accepted.
const MAX_SERVICE_LEN: usize = 255;
/// Longest Dockerfile or compose file path accepted.
const MAX_FILE_LEN: usize = 4096;

/// A refused value as an error message quotes it: escaped, and cut short so
/// a pasted page doesn't become the message.
fn shown(raw: &str) -> String {
    let cut: String = raw.chars().take(80).collect();
    if cut.len() < raw.len() {
        format!("{cut:?}…")
    } else {
        format!("{cut:?}")
    }
}

impl ContainerImage {
    /// A reference starts with a letter or digit and holds only the
    /// characters a reference can: letters, digits, and `. _ - / : @`. So it
    /// can't start with `-`, and it has no spaces or line breaks.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let ok = !raw.is_empty()
            && raw.len() <= MAX_IMAGE_LEN
            && raw.starts_with(|c: char| c.is_ascii_alphanumeric())
            && raw.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':' | '@')
            });
        if ok {
            Ok(Self(raw.to_string()))
        } else {
            Err(format!(
                "{} isn't a valid container image name. Use a name like node:22 or \
                 ghcr.io/org/image:tag.",
                shown(raw)
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ComposeService {
    /// The compose spec's own pattern, `[a-zA-Z0-9._-]+`, without a leading
    /// `-`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let ok = !raw.is_empty()
            && raw.len() <= MAX_SERVICE_LEN
            && !raw.starts_with('-')
            && raw
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if ok {
            Ok(Self(raw.to_string()))
        } else {
            Err(format!(
                "{} isn't a valid compose service name. Use the name the service has in \
                 your compose file.",
                shown(raw)
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ContainerFile {
    /// Any path the user can pick, relative or absolute, spaces included,
    /// but not blank, not starting with `-`, and with no control characters
    /// (line breaks, tabs, NUL).
    pub fn parse(raw: &str) -> Result<Self, String> {
        let ok = !raw.trim().is_empty()
            && raw.len() <= MAX_FILE_LEN
            && !raw.starts_with('-')
            && !raw.chars().any(char::is_control);
        if ok {
            Ok(Self(raw.to_string()))
        } else {
            Err(format!(
                "{} isn't a usable Dockerfile or compose file path. Pick the file again \
                 in the container settings.",
                shown(raw)
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ContainerImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for ComposeService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Check the recipe values a session create or update carries. A blank
/// value means "not set" and passes; the error names the field that failed.
pub fn check(image: Option<&str>, file: Option<&str>, service: Option<&str>) -> Result<(), String> {
    fn set(v: Option<&str>) -> Option<&str> {
        v.filter(|s| !s.trim().is_empty())
    }
    if let Some(v) = set(image) {
        ContainerImage::parse(v)?;
    }
    if let Some(v) = set(file) {
        ContainerFile::parse(v)?;
    }
    if let Some(v) = set(service) {
        ComposeService::parse(v)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_references_docker_accepts_parse() {
        for ok in [
            "node:22",
            "alpine",
            "typesense/typesense:30.2",
            "ghcr.io/acme/My_App:1.0",
            "localhost:5000/img",
            "registry.example.com:5000/team/app:v1.2-rc.1",
            "node@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "fleetify-img-abc123",
        ] {
            let image = ContainerImage::parse(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
            assert_eq!(image.as_str(), ok);
        }
    }

    /// An image is a positional argument of `docker run`: one that starts
    /// with `-` reads as an option. A line break or a space never belongs in
    /// a reference, and a line break would add lines to the scaffolded
    /// compose file.
    #[test]
    fn an_image_that_could_read_as_an_option_or_add_lines_is_refused() {
        for bad in [
            "",
            "-x",
            "--privileged",
            "node:22\nservices:",
            "node:22\r\n",
            "node 22",
            "node:22 --privileged",
            "\tnode",
            "a;b",
            "$(id)",
            "a`b`",
            "img#tag",
            ".hidden",
            "/abs",
            ":tag",
            "@sha256:00",
        ] {
            assert!(
                ContainerImage::parse(bad).is_err(),
                "{bad:?} should be refused"
            );
        }
        let long = format!("a{}", "b".repeat(600));
        assert!(ContainerImage::parse(&long).is_err());
    }

    #[test]
    fn compose_service_names_follow_the_compose_spec() {
        for ok in [
            "dev",
            "web-1",
            "my_app",
            "app.v2",
            "Postgres",
            "_internal",
            ".x",
        ] {
            assert_eq!(ComposeService::parse(ok).unwrap().as_str(), ok);
        }
        for bad in ["", "-d", "--detach", "a b", "a\nb", "a:b", "a/b", "$x"] {
            assert!(
                ComposeService::parse(bad).is_err(),
                "{bad:?} should be refused"
            );
        }
        assert!(ComposeService::parse(&"s".repeat(300)).is_err());
    }

    #[test]
    fn container_files_are_paths_without_line_breaks_or_a_leading_dash() {
        for ok in [
            "Dockerfile",
            "docker/compose.yml",
            "/home/me/proj/docker-compose.yml",
            "my dir/Dockerfile",
            r"C:\Users\me\proj\Dockerfile",
            "./Dockerfile.dev",
        ] {
            assert_eq!(ContainerFile::parse(ok).unwrap().as_str(), ok);
        }
        for bad in [
            "",
            "   ",
            "-f",
            "--file=x",
            "Dockerfile\n",
            "a\rb",
            "a\0b",
            "a\tb",
        ] {
            assert!(
                ContainerFile::parse(bad).is_err(),
                "{bad:?} should be refused"
            );
        }
        assert!(ContainerFile::parse(&"d".repeat(5000)).is_err());
    }

    /// A blank value is "not set" (the composer sends one), so it passes;
    /// a bad one fails and the message names its field.
    #[test]
    fn check_passes_blanks_and_names_the_field_that_failed() {
        assert!(check(None, None, None).is_ok());
        assert!(check(Some(""), Some("  "), Some("")).is_ok());
        assert!(check(Some("node:22"), Some("Dockerfile"), Some("dev")).is_ok());

        let e = check(Some("--privileged"), None, None).unwrap_err();
        assert!(e.to_lowercase().contains("image"), "{e}");
        let e = check(None, Some("-f"), None).unwrap_err();
        assert!(e.to_lowercase().contains("file"), "{e}");
        let e = check(None, None, Some("a b")).unwrap_err();
        assert!(e.to_lowercase().contains("service"), "{e}");
    }
}
