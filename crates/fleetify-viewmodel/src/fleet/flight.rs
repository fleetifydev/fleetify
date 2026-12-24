//! How the map's camera travels from one view to another.
//!
//! Long moves follow van Wijk and Nuij's smooth zoom path ("Smooth and
//! efficient zooming and panning", 2003): out a little, across, and back in,
//! so the user keeps their bearings. Short ones go straight, in log width.
//! Durations follow the path's length, within bounds.

use std::f64::consts::SQRT_2;

/// What the camera shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// The point of the world at the centre of the view.
    pub cx: f64,
    pub cy: f64,
    /// How much of the world's width is visible.
    pub w: f64,
}

/// Who asked for a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mover {
    /// The user: it answers at once, and slows down as it lands.
    User,
    /// The camera itself: it starts gently too, so a move that begins at the
    /// edge of sight is no jolt.
    Auto,
}

/// How long a short move takes, ms.
const SHORT: f64 = 260.0;
/// The least and the most a long one takes, ms.
const MIN: f64 = 420.0;
const MAX: f64 = 1100.0;
/// What share of the path's natural duration a move takes.
const SPEED: f64 = 0.6;

const RHO: f64 = SQRT_2;

fn cosh(x: f64) -> f64 {
    let e = x.exp();
    (e + 1.0 / e) / 2.0
}

fn sinh(x: f64) -> f64 {
    let e = x.exp();
    (e - 1.0 / e) / 2.0
}

fn tanh(x: f64) -> f64 {
    let e = (2.0 * x).exp();
    (e - 1.0) / (e + 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Path {
    /// Already there.
    At(View),
    /// Straight, in log width.
    Straight { from: View, to: View },
    /// The same place, closer or further.
    Zoom {
        from: View,
        dx: f64,
        dy: f64,
        s: f64,
    },
    /// Out, across and in.
    Arc {
        from: View,
        dx: f64,
        dy: f64,
        d1: f64,
        r0: f64,
        s: f64,
    },
}

impl Path {
    /// The van Wijk and Nuij path, and how long it takes by itself, ms.
    fn between(from: View, to: View) -> (Self, f64) {
        let (dx, dy) = (to.cx - from.cx, to.cy - from.cy);
        let (w0, w1) = (from.w, to.w);
        let d2 = dx * dx + dy * dy;
        let rho2 = RHO * RHO;
        let rho4 = rho2 * rho2;
        if d2 < 1e-12 {
            let s = (w1 / w0).ln() / RHO;
            return (Self::Zoom { from, dx, dy, s }, s.abs() * 1000.0);
        }
        let d1 = d2.sqrt();
        let b0 = (w1 * w1 - w0 * w0 + rho4 * d2) / (2.0 * w0 * rho2 * d1);
        let b1 = (w1 * w1 - w0 * w0 - rho4 * d2) / (2.0 * w1 * rho2 * d1);
        let r0 = ((b0 * b0 + 1.0).sqrt() - b0).ln();
        let r1 = ((b1 * b1 + 1.0).sqrt() - b1).ln();
        let s = (r1 - r0) / RHO;
        let arc = Self::Arc {
            from,
            dx,
            dy,
            d1,
            r0,
            s,
        };
        (arc, (s * 1000.0 * RHO) / SQRT_2)
    }

    /// The view a share `t` of the way along.
    fn at(&self, t: f64) -> View {
        match *self {
            Self::At(view) => view,
            Self::Straight { from, to } => {
                let (lw0, lw1) = (from.w.ln(), to.w.ln());
                View {
                    cx: from.cx + (to.cx - from.cx) * t,
                    cy: from.cy + (to.cy - from.cy) * t,
                    w: (lw0 + (lw1 - lw0) * t).exp(),
                }
            }
            Self::Zoom { from, dx, dy, s } => View {
                cx: from.cx + t * dx,
                cy: from.cy + t * dy,
                w: from.w * (RHO * t * s).exp(),
            },
            Self::Arc {
                from,
                dx,
                dy,
                d1,
                r0,
                s,
            } => {
                let s = t * s;
                let c0 = cosh(r0);
                let u = (from.w / (RHO * RHO * d1)) * (c0 * tanh(RHO * s + r0) - sinh(r0));
                View {
                    cx: from.cx + u * dx,
                    cy: from.cy + u * dy,
                    w: (from.w * c0) / cosh(RHO * s + r0),
                }
            }
        }
    }
}

/// A move of the camera under way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flight {
    started: f64,
    duration: f64,
    path: Path,
    mover: Mover,
}

impl Flight {
    /// Plans a move that starts at `now` (ms, of whichever clock the caller
    /// goes by). One under a quarter of the view with little zoom is a short
    /// one. `reduced`, for a user who asked for less motion, lands at once.
    pub fn plan(from: View, to: View, mover: Mover, now: f64, reduced: bool) -> Self {
        let (path, duration) = if reduced {
            (Path::At(to), 0.0)
        } else {
            let moved = (to.cx - from.cx).hypot(to.cy - from.cy) / from.w;
            let ratio = (to.w / from.w).max(from.w / to.w);
            if moved < 0.25 && ratio < 1.15 {
                (Path::Straight { from, to }, SHORT)
            } else {
                let (path, natural) = Path::between(from, to);
                (path, (natural * SPEED).clamp(MIN, MAX))
            }
        };
        Self {
            started: now,
            duration,
            path,
            mover,
        }
    }

    /// How long it takes, ms.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// Where the camera is at `now`, and whether it has landed.
    pub fn at(&self, now: f64) -> (View, bool) {
        let u = if self.duration <= 0.0 {
            1.0
        } else {
            ((now - self.started) / self.duration).clamp(0.0, 1.0)
        };
        let eased = match self.mover {
            Mover::User => 1.0 - (1.0 - u).powi(3),
            Mover::Auto if u < 0.5 => 4.0 * u * u * u,
            Mover::Auto => 1.0 - (-2.0 * u + 2.0).powi(3) / 2.0,
        };
        (self.path.at(eased), u >= 1.0)
    }
}
