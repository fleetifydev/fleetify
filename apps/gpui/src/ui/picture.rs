//! The images that come in a `data:` address, and the tile of a plugin's.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use gpui::{div, img, prelude::*, px, App, Div, Image, ImageFormat, ObjectFit};

use crate::assets::Icon;
use crate::theme::{hsla, Palette};
use crate::ui::frames;
use crate::ui::icon::icon;

/// The image in `address`. Not an SVG: GPUI would read the files that one
/// names, and what an agent writes must not make the app open any.
pub fn picture(address: &str) -> Option<Arc<Image>> {
    let (kind, data) = parts(address)?;
    read_picture(kind, BASE64.decode(data).ok()?)
}

/// The image that these bytes of this `kind` are, unless it is an SVG.
pub fn read_picture(kind: &str, bytes: Vec<u8>) -> Option<Arc<Image>> {
    let format = match kind {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        "image/gif" => ImageFormat::Gif,
        "image/bmp" => ImageFormat::Bmp,
        "image/tiff" => ImageFormat::Tiff,
        _ => return None,
    };
    image(format, bytes)
}

/// The image in these bytes, unless it takes too much memory. One that moves for
/// too long stands still.
pub fn image(format: ImageFormat, bytes: Vec<u8>) -> Option<Arc<Image>> {
    let bytes = match format {
        ImageFormat::Gif => frames::gif(bytes)?,
        ImageFormat::Webp => frames::webp(bytes)?,
        // GPUI has a limit for the others.
        _ => bytes,
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

/// The same for what a plugin shows, which may be an SVG that names no file.
pub fn plugin_picture_at(address: &str) -> Option<Arc<Image>> {
    let (kind, data) = parts(address)?;
    plugin_picture(kind, BASE64.decode(data).ok()?)
}

/// The same from its bytes.
pub fn plugin_picture(kind: &str, bytes: Vec<u8>) -> Option<Arc<Image>> {
    if kind != "image/svg+xml" {
        return read_picture(kind, bytes);
    }
    let is_whole = std::str::from_utf8(&bytes).is_ok_and(names_no_file);
    is_whole.then(|| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)))
}

/// A plugin's icon, sharp in every size that it is shown in.
#[derive(Clone)]
pub struct PluginIcon(Rc<Sizes>);

struct Sizes {
    whole: Arc<Image>,
    /// Whether it can be drawn in another size than its own.
    is_scalable: bool,
    /// The ones of an SVG that were made for a size, by that.
    made: RefCell<HashMap<u32, Arc<Image>>>,
}

impl PluginIcon {
    pub fn read(address: &str) -> Option<Self> {
        let whole = plugin_picture_at(address)?;
        // An SVG in another one can't hold pictures itself.
        let is_scalable = whole.format() == ImageFormat::Svg
            && std::str::from_utf8(whole.bytes()).is_ok_and(|svg| !svg.contains("<image"));
        Some(Self(Rc::new(Sizes {
            whole,
            is_scalable,
            made: RefCell::default(),
        })))
    }

    /// The icon for a place this many px wide and high. GPUI draws an SVG as
    /// large as it says it is and stretches that, so it is put into one that
    /// says the right size.
    fn across(&self, across: f32) -> Arc<Image> {
        let whole = &self.0.whole;
        if !self.0.is_scalable {
            return whole.clone();
        }
        let mut made = self.0.made.borrow_mut();
        let made = made.entry(across.to_bits()).or_insert_with(|| {
            let data = BASE64.encode(whole.bytes());
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{across}" height="{across}"><image width="{across}" height="{across}" href="data:image/svg+xml;base64,{data}"/></svg>"#
            );
            Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
        });
        made.clone()
    }

    /// Lets go of what GPUI made of it.
    pub fn forget(&self, cx: &mut App) {
        for (_, picture) in self.0.made.borrow_mut().drain() {
            picture.remove_asset(cx);
        }
        self.0.whole.clone().remove_asset(cx);
    }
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

/// The white tile with a plugin's icon: how large it is, its corners, and how
/// large the icon in it is, or the mark in place of one.
pub fn tile(
    picture: Option<&PluginIcon>,
    [size, radius, across, mark]: [f32; 4],
    palette: Palette,
) -> Div {
    const DARK: u32 = 0x33_33_33;
    // Its white lies on its edge: under a border it would show at the corners.
    let white = div()
        .flex()
        .size_full()
        .items_center()
        .justify_center()
        .rounded(px(radius - 1.0))
        .bg(gpui::white())
        .text_color(gpui::rgb(DARK))
        .child(match picture {
            Some(picture) => img(picture.across(across))
                .size(px(across))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => icon(Icon::Package, mark).into_any_element(),
        });
    div()
        .flex_none()
        .size(px(size))
        .p(px(1.0))
        .rounded(px(radius))
        .bg(hsla(palette.theme.color.border.sidebar))
        .child(white)
}
