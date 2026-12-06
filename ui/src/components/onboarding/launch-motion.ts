/**
 * The first launch's motion: real springs, the way Apple's interfaces move.
 *
 * `spring()` simulates a damped spring from rest at 0 to rest at 1, Apple's way of naming one (`response`,
 * how long one swing takes, s; `damping`, 1 for no overshoot, below 1 for a touch of it), and returns its
 * curve as a CSS `linear()` easing with the time it takes to settle. WebKit and Chromium draw `linear()`
 * natively; where it isn't supported, a close cubic-bezier stands in.
 */

/** A spring's curve, the time it takes to settle, and the time it first gets nine tenths of the way, ms. */
export interface Spring { easing: string; duration: number; reach90: number }

const FALLBACK = "cubic-bezier(0.32, 0.72, 0, 1)";

function linearSupported(): boolean {
  return typeof CSS !== "undefined" && typeof CSS.supports === "function" && CSS.supports("animation-timing-function", "linear(0, 1)");
}

export function spring(response: number, damping: number): Spring {
  const k = (2 * Math.PI / response) ** 2, c = (4 * Math.PI * damping) / response;
  const dt = 1 / 240;
  let x = 0, v = 0, t = 0, reach90 = 0;
  const samples: [number, number][] = [[0, 0]];
  // settle: within a thousandth of rest and barely moving, for a few frames running
  for (let still = 0; t < 3 && still < 12; ) {
    const a = -k * (x - 1) - c * v;
    v += a * dt; x += v * dt; t += dt;
    samples.push([t, x]);
    if (!reach90 && x >= 0.9) reach90 = t;
    still = Math.abs(1 - x) < 0.001 && Math.abs(v) < 0.01 ? still + 1 : 0;
  }
  const duration = Math.round(t * 1000), r90 = Math.round(reach90 * 1000);
  if (!linearSupported()) return { easing: FALLBACK, duration, reach90: r90 };
  // about 48 points along the curve are plenty for a smooth line
  const step = Math.max(1, Math.floor(samples.length / 48));
  const pts: string[] = [];
  for (let i = 0; i < samples.length; i += step) {
    const [st, sx] = samples[i]!;
    pts.push(`${sx.toFixed(4)} ${((st / t) * 100).toFixed(2)}%`);
  }
  pts.push("1 100%");
  return { easing: `linear(${pts.join(", ")})`, duration, reach90: r90 };
}

/** The launch's measures. The mark first shows alone, `fromMark` px, centred in the window; then it
 *  dissolves towards the viewer (to `awayScale`) while the page comes into focus behind it, in place. */
export const LAUNCH = {
  fromMark: 64,
  awayScale: 1.16,
  /** How long the mark rests in the middle once it has come in, before it dissolves, ms. */
  holdMs: 240,
  /** The page starts coming into focus this long after the mark starts to dissolve, ms. */
  pageAfterMs: 90,
  /** The lines start this long after the lockup, ms, and follow one another this close. */
  restAfterMs: 70,
  cascadeMs: 50,
} as const;
