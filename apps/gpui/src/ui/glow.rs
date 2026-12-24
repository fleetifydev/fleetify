//! The faint light at the window's bottom right corner
//! (`radial-gradient(circle 34vmax at 106% 110%, …)`).

use std::sync::Arc;

use gpui::IntoElement;
use gpui::{canvas, point, px, size, Bounds, Corners, Pixels, RenderImage, Size, Styled as _};
use image::{Frame, RgbaImage};

use crate::theme::Palette;

/// The light, drawn once for a size and a theme.
#[derive(Default)]
pub struct Glow {
    drawn: Option<Drawn>,
}

struct Drawn {
    within: Size<Pixels>,
    scale: f32,
    dark: bool,
    image: Arc<RenderImage>,
}

/// Where the light reaches in a window of this size.
fn reach(within: Size<Pixels>) -> (f32, f32, f32) {
    let (width, height) = (f32::from(within.width), f32::from(within.height));
    // It is gone at 70% of its radius.
    let radius = 0.34 * width.max(height) * 0.7;
    (width * 1.06, height * 1.10, radius)
}

impl Glow {
    /// The light as a layer over the window's background.
    pub fn layer(
        &mut self,
        within: Size<Pixels>,
        scale: f32,
        palette: Palette,
    ) -> impl IntoElement {
        let kept = self.drawn.take().filter(|drawn| {
            drawn.within == within && drawn.scale == scale && drawn.dark == palette.dark
        });
        let drawn = self.drawn.insert(kept.unwrap_or_else(|| Drawn {
            within,
            scale,
            dark: palette.dark,
            image: draw(within, scale, palette),
        }));
        let image = drawn.image.clone();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let pixels = image.size(0);
                let shown = size(
                    px(i32::from(pixels.width) as f32 / scale),
                    px(i32::from(pixels.height) as f32 / scale),
                );
                let at = Bounds::new(
                    bounds.bottom_right() - point(shown.width, shown.height),
                    shown,
                );
                if let Err(error) = window.paint_image(at, at, Corners::default(), image, 0, false)
                {
                    tracing::debug!(%error, "couldn't draw the light");
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

fn draw(within: Size<Pixels>, scale: f32, palette: Palette) -> Arc<RenderImage> {
    let (x, y, radius) = reach(within);
    let (width, height) = (f32::from(within.width), f32::from(within.height));
    let (left, top) = ((x - radius).max(0.0), (y - radius).max(0.0));
    let pixels = |length: f32| ((length * scale).ceil() as u32).max(1);
    let light = palette.theme.color.glow;
    let strongest = light.alpha;
    let image = RgbaImage::from_fn(pixels(width - left), pixels(height - top), |column, row| {
        let across = left + (column as f32 + 0.5) / scale - x;
        let down = top + (row as f32 + 0.5) / scale - y;
        let faint = (1.0 - across.hypot(down) / radius).max(0.0);
        let alpha = (strongest * faint * 255.0).round() as u8;
        // GPUI takes its images as BGRA.
        image::Rgba([light.blue, light.green, light.red, alpha])
    });
    Arc::new(RenderImage::new(vec![Frame::new(image)]))
}
