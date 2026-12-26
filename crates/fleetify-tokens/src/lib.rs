//! The colours, type, sizes and motion both native apps draw with. Plain
//! values, with no UI framework: `apps/gpui` turns them into GPUI's types.
//!
//! The values come from `tokens/*.json`. After changing one, run
//! `cargo run -p fleetify-tokens`, which writes `src/generated.rs` here and
//! `DesignTokens.swift` in the macOS app.

// Whole, so that the generator, which builds with this library, still builds
// when the file is emptied (the way out of a merge conflict in it).
#[rustfmt::skip]
mod generated;
pub use generated::*;

/// A colour in sRGB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    /// From 0, clear, to 1, solid.
    pub alpha: f32,
}

impl Color {
    /// A solid colour, from `0xRRGGBB`.
    pub const fn rgb(hex: u32) -> Self {
        Self::rgba(hex, 1.0)
    }

    /// A colour from `0xRRGGBB` and its alpha.
    pub const fn rgba(hex: u32, alpha: f32) -> Self {
        let [_, red, green, blue] = hex.to_be_bytes();
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    /// The same colour with another alpha, as the design washes with
    /// [`ThemeColor::ink`] at a few percent.
    #[must_use]
    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self { alpha, ..self }
    }
}

/// A shadow, measured as CSS measures it: `blur` is twice the deviation of the
/// Gaussian.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub color: Color,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    /// Drawn inside the box instead of around it.
    pub inset: bool,
}

/// A timing curve: CSS `cubic-bezier(x1, y1, x2, y2)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicBezier {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl CubicBezier {
    /// How far along something is after this part of its time. Both go from 0
    /// to 1.
    pub fn at(self, time: f32) -> f32 {
        let time = time.clamp(0.0, 1.0);
        // The polynomial of a curve from (0, 0) to (1, 1).
        let along = |one: f32, two: f32, s: f32| {
            let c = 3.0 * one;
            let b = 3.0 * (two - one) - c;
            ((1.0 - c - b) * s + b) * s * s + c * s
        };
        // What `x` grows with, so this comes ever closer to where it is `time`.
        let (mut low, mut high) = (0.0, 1.0);
        let mut s = time;
        for _ in 0..32 {
            let x = along(self.x1, self.x2, s);
            if (x - time).abs() < 1e-6 {
                break;
            }
            if x < time {
                low = s;
            } else {
                high = s;
            }
            s = (low + high) / 2.0;
        }
        along(self.y1, self.y2, s).clamp(0.0, 1.0)
    }
}

/// How much may move. A hidden or minimised window draws nothing at all,
/// whatever the level (docs/FLEET_SCENE.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MotionLevel {
    #[default]
    Full,
    /// Everything moves except ambient light.
    Reduced,
    /// Nothing moves: every change shows its last frame at once.
    Static,
}

impl MotionLevel {
    /// The level for the system's Reduce Motion, the app's "Pause motion" and
    /// the system's Low Power Mode.
    pub const fn new(reduce_motion: bool, paused: bool, low_power: bool) -> Self {
        if reduce_motion || paused {
            Self::Static
        } else if low_power {
            Self::Reduced
        } else {
            Self::Full
        }
    }

    /// Whether transitions and animations run.
    pub const fn moves(self) -> bool {
        !matches!(self, Self::Static)
    }

    /// Whether ambient light glows and drifts.
    pub const fn glows(self) -> bool {
        matches!(self, Self::Full)
    }
}
