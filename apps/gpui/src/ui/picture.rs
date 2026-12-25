//! The images that come in a `data:` address.

use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use gpui::{Image, ImageFormat};

/// The image in `address`. Not an SVG: GPUI would read the files that one
/// names, and what an agent writes must not make the app open any.
pub fn picture(address: &str) -> Option<Arc<Image>> {
    let (kind, data) = parts(address)?;
    let format = match kind {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        "image/gif" => ImageFormat::Gif,
        "image/bmp" => ImageFormat::Bmp,
        "image/tiff" => ImageFormat::Tiff,
        _ => return None,
    };
    let bytes = BASE64.decode(data).ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

/// The same for a plugin's icon, which may be an SVG that names no file.
pub fn plugin_icon(address: &str) -> Option<Arc<Image>> {
    let (kind, data) = parts(address)?;
    if kind != "image/svg+xml" {
        return picture(address);
    }
    let bytes = BASE64.decode(data).ok()?;
    let is_whole = std::str::from_utf8(&bytes).is_ok_and(names_no_file);
    is_whole.then(|| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)))
}

fn parts(address: &str) -> Option<(&str, &str)> {
    address.strip_prefix("data:")?.split_once(";base64,")
}

/// Whether everything that an SVG refers to is in itself. An entity could hide
/// what it isn't, so there must be none.
fn names_no_file(svg: &str) -> bool {
    let mut links = svg.split("href").skip(1);
    !svg.contains("<!ENTITY")
        && links.all(|after| {
            let link = after.trim_start().strip_prefix('=').map(str::trim_start);
            let link = link.and_then(|link| link.strip_prefix(['"', '\'']));
            link.is_some_and(|link| {
                let link = link.trim_start();
                link.starts_with('#') || link.starts_with("data:image/")
            })
        })
}
