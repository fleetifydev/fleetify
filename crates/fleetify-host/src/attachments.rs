//! The files that go with a message.

use std::io;
use std::path::Path;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use fleetify_viewmodel::chat::composer::{is_text, media_type, File};
use fleetify_viewmodel::chat::Image;

/// Reads the file at `path`, to go with a message. Runs on the host's runtime.
///
/// # Errors
///
/// When it can't be read.
pub async fn read(path: &Path) -> io::Result<File> {
    let bytes = tokio::fs::read(path).await?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let kind = media_type(&name);
    Ok(packed(name.into_owned(), kind, bytes))
}

/// A file as it goes with a message. An image keeps what shows it.
pub fn packed(name: String, media_type: Option<&str>, bytes: Vec<u8>) -> File {
    let content = if is_text(media_type.unwrap_or_default(), &name) {
        Image {
            media_type: media_type.unwrap_or("text/plain").to_owned(),
            data: String::from_utf8_lossy(&bytes).into_owned(),
            preview: None,
            name: Some(name.clone()),
        }
    } else {
        let media_type = media_type.unwrap_or("application/octet-stream");
        let data = BASE64_STANDARD.encode(&bytes);
        let is_image = media_type.starts_with("image/");
        Image {
            preview: is_image.then(|| format!("data:{media_type};base64,{data}")),
            media_type: media_type.to_owned(),
            data,
            name: Some(name.clone()),
        }
    };
    File { name, content }
}
