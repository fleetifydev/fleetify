//! The design's values as GPUI takes them.

use fleetify_host::ui_state::ThemeMode;
use fleetify_tokens::{Color, CubicBezier, Shadow, Theme, DARK, LIGHT};
use gpui::{point, px, App, BoxShadow, Global, Hsla, Pixels, Rgba, Window, WindowAppearance};

/// The theme the user picked.
#[derive(Debug, Clone, Copy)]
pub struct Picked(pub ThemeMode);

impl Global for Picked {}

/// The colours of the theme that is on, by the names the React UI's stylesheet
/// has for them.
#[derive(Clone, Copy)]
pub struct Palette {
    pub theme: &'static Theme,
    pub dark: bool,
    /// The window's device pixels in one of ours.
    pub scale: f32,
}

/// The palette of the picked theme, or of how the system looks.
pub fn palette(window: &Window, cx: &App) -> Palette {
    let dark = match cx.global::<Picked>().0 {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    Palette {
        theme: if dark { &DARK } else { &LIGHT },
        dark,
        scale: window.scale_factor(),
    }
}

/// `box-shadow: x y blur spread color`. GPUI's blur is the deviation of its
/// Gaussian, which is half of what CSS calls the blur
/// (docs/native/adr/0009-design-and-motion-tokens.md).
pub fn cast(color: Hsla, [x, y]: [f32; 2], blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(x), px(y)),
        blur_radius: px(blur / 2.0),
        spread_radius: px(spread),
        inset: false,
    }
}

impl Palette {
    /// `--c-high`
    pub fn high(self) -> Hsla {
        hsla(self.theme.color.text.primary)
    }

    /// `--c-med`
    pub fn med(self) -> Hsla {
        hsla(self.theme.color.text.secondary)
    }

    /// `--c-low`
    pub fn low(self) -> Hsla {
        hsla(self.theme.color.text.tertiary)
    }

    /// `--c-dim`
    pub fn dim(self) -> Hsla {
        hsla(self.theme.color.text.dim)
    }

    /// `--c-ghost`
    pub fn ghost(self) -> Hsla {
        hsla(self.theme.color.text.ghost)
    }

    /// `--c-srf`
    pub fn srf(self) -> Hsla {
        hsla(self.theme.color.surface.hover)
    }

    /// `rgba(var(--fg-rgb), alpha)`
    pub fn fg(self, alpha: f32) -> Hsla {
        hsla(self.theme.color.ink.with_alpha(alpha))
    }

    /// `box-shadow: 0 0 0 0.5px color`, around an element or `inset` in it.
    ///
    /// GPUI draws whole device pixels only: none within an element, and a full
    /// one around it. A browser lets the pixel through in part.
    pub fn ring(self, color: Hsla, inset: bool) -> BoxShadow {
        const WIDTH: f32 = 0.5;
        /// Keeps the edge on its side of the pixel's.
        const WITHIN: f32 = 0.01;
        let wide = WIDTH * self.scale;
        let whole = wide.ceil();
        let edge = if inset {
            whole + WITHIN
        } else {
            whole - WITHIN
        };
        BoxShadow {
            color: color.opacity(wide / whole),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(edge / self.scale),
            inset,
        }
    }

    /// The least a line can be, for one that CSS has at half a pixel.
    pub fn hairline(self) -> Pixels {
        px((0.5 * self.scale).ceil() / self.scale)
    }

    /// CSS `box-shadow`s for GPUI.
    pub fn shadows(self, shadows: &[Shadow]) -> Vec<BoxShadow> {
        let shadow = |shadow: &Shadow| {
            let color = hsla(shadow.color);
            let is_ring = shadow.x == 0.0 && shadow.y == 0.0 && shadow.blur == 0.0;
            if is_ring && shadow.spread == 0.5 {
                return self.ring(color, shadow.inset);
            }
            BoxShadow {
                inset: shadow.inset,
                ..cast(color, [shadow.x, shadow.y], shadow.blur, shadow.spread)
            }
        };
        shadows.iter().map(shadow).collect()
    }

    /// One value for each theme.
    pub fn pick<T>(self, dark: T, light: T) -> T {
        if self.dark {
            dark
        } else {
            light
        }
    }
}

/// `color` for GPUI.
pub fn hsla(color: Color) -> Hsla {
    rgba(color).into()
}

fn rgba(color: Color) -> Rgba {
    let part = |value: u8| f32::from(value) / 255.0;
    Rgba {
        r: part(color.red),
        g: part(color.green),
        b: part(color.blue),
        a: color.alpha,
    }
}

/// `over` drawn on `under`, as one solid colour.
pub fn mixed(under: Color, over: Color, alpha: f32) -> Hsla {
    let (under, over) = (rgba(under), rgba(over));
    let part = |under: f32, over: f32| under + (over - under) * alpha;
    Rgba {
        r: part(under.r, over.r),
        g: part(under.g, over.g),
        b: part(under.b, over.b),
        a: 1.0,
    }
    .into()
}

/// A curve of the design's, as a function of time.
pub fn curve(curve: CubicBezier) -> impl Fn(f32) -> f32 + 'static {
    gpui_base::animation::cubic_bezier(curve.x1, curve.y1, curve.x2, curve.y2)
}
