//! The images that come in a `data:` address, and the tile of a plugin's.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use fleetify_desktop::pictures;
use fleetify_viewmodel::plugins::names_no_file;
use gpui::{div, img, prelude::*, px, App, Div, Image, ImageFormat, Img, ObjectFit, Window};

use crate::assets::Icon;
use crate::theme::{hsla, Palette};
use crate::ui::frames;
use crate::ui::icon::icon;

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
pub fn picture_at(address: &str) -> Option<Arc<Image>> {
    let (kind, data) = parts(address)?;
    whole_picture(kind, BASE64.decode(data).ok()?)
}

/// The same from its bytes.
fn whole_picture(kind: &str, bytes: Vec<u8>) -> Option<Arc<Image>> {
    if kind != "image/svg+xml" {
        return read_picture(kind, bytes);
    }
    let is_whole = std::str::from_utf8(&bytes).is_ok_and(names_no_file);
    is_whole.then(|| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)))
}

/// A picture in its own proportions, at most `wide` and `high`.
///
/// A browser keeps the proportions whatever limits it. GPUI does so for a width
/// in px alone: beside a limit for the height it applies each by itself, and one
/// that is a share of the place comes too late, once the place is as high as the
/// whole picture. In a column the picture needs a box of its own around it, for
/// the column takes the whole height too.
pub fn fitted(
    picture: Arc<Image>,
    wide: f32,
    high: Option<f32>,
    window: &mut Window,
    cx: &mut App,
) -> Img {
    let wide = high
        .and_then(|high| {
            // Nothing shows before it is read.
            let read = picture.clone().use_render_image(window, cx)?;
            let own = read.size(0);
            Some(wide.min(high * own.width.0 as f32 / own.height.0.max(1) as f32))
        })
        .unwrap_or(wide);
    img(picture).max_w(px(wide))
}

/// A picture of the web that a text names, as far as it was loaded.
#[derive(Clone)]
pub enum Fetched {
    Underway,
    Here(Arc<Image>),
    /// There is none, or none that can be shown.
    Missing,
}

/// Loads the picture at `address`, on the web.
pub async fn fetch(address: String) -> Fetched {
    let picture = match pictures::fetch(&address).await {
        Ok(picture) => picture,
        Err(why) => {
            // The address may say who the user is.
            tracing::debug!(why = why.reason(), "a picture didn't load");
            return Fetched::Missing;
        }
    };
    // Looking through a long GIF takes a moment.
    let read = move || whole_picture(&picture.kind, picture.bytes);
    let read = tokio::task::spawn_blocking(read).await;
    read.ok().flatten().map_or(Fetched::Missing, Fetched::Here)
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
        let whole = picture_at(address)?;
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
