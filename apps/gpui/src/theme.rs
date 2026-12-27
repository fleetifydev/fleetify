//! The design's values as GPUI takes them.

use fleetify_tokens::{Color, Theme, DARK, LIGHT};
use gpui::{Rgba, WindowAppearance};

/// The theme that goes with how the system looks.
pub fn for_appearance(appearance: WindowAppearance) -> &'static Theme {
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => &DARK,
        WindowAppearance::Light | WindowAppearance::VibrantLight => &LIGHT,
    }
}

/// `color` for GPUI.
pub fn rgba(color: Color) -> Rgba {
    let part = |value: u8| f32::from(value) / 255.0;
    Rgba {
        r: part(color.red),
        g: part(color.green),
        b: part(color.blue),
        a: color.alpha,
    }
}
