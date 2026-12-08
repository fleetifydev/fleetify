/**
 * The onboarding backdrop's light in the colour of the desktop picture behind
 * the window: the shell reads the picture once (window.fleetify.wallpaperTint,
 * macOS) and then tells us when the user picks another (onWallpaperTint), which
 * it hears from the system; nothing here polls. The colour goes on the root as
 * `--backdrop-light`, which the backdrop's pools and the launch's glow draw
 * with, crossfading from one colour to the next (globals.css). Without an
 * answer (another system, a picture that can't be read) the light stays the
 * brand blue.
 */

/* ── The accent from the picture ──
   The picture's colour is a mood, not a colour to draw controls with: it can
   be dark, washed out or very bright. The accent keeps its hue and sets its
   own lightness and strength, one tone for each theme, in OKLCH, so every hue
   reads equally on the page (the way the macOS accent colour does). A picture
   with next to no colour (grey, black, white) gives no accent: the brand blue
   stays. */

type Lab = [number, number, number];

const toLinear = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const toGamma = (c: number) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);

function hexToOklab(hex: string): Lab {
  const n = parseInt(hex.slice(1), 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => toLinear(v / 255)) as Lab;
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

/** Linear sRGB of an OKLab colour (may fall outside 0..1). */
function oklabToLinear([L, a, b]: Lab): Lab {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
}

/** `oklch(L C h)` as `#rrggbb`, with the strength lowered until it fits sRGB. */
function oklchToHex(L: number, C: number, h: number): string {
  let c = C;
  let rgb = oklabToLinear([L, c * Math.cos(h), c * Math.sin(h)]);
  while (c > 0 && rgb.some((v) => v < -0.0005 || v > 1.0005)) {
    c -= 0.004;
    rgb = oklabToLinear([L, c * Math.cos(h), c * Math.sin(h)]);
  }
  return `#${rgb.map((v) => Math.round(toGamma(Math.min(1, Math.max(0, v))) * 255).toString(16).padStart(2, "0")).join("")}`;
}

/** The accent tones for a picture's colour: [light theme, dark theme], or
 *  null when the picture has too little colour to give one. */
export function accentTones(tint: string): [string, string] | null {
  const [, a, b] = hexToOklab(tint);
  const chroma = Math.hypot(a, b);
  if (chroma < 0.03) return null;
  const hue = Math.atan2(b, a);
  const c = Math.min(0.15, Math.max(0.09, chroma));
  return [oklchToHex(0.53, c, hue), oklchToHex(0.72, c, hue)];
}

/** The picture's colour on, or, when the shell has none for this picture, the
 *  brand blue back: never the colour of a picture no longer on the desktop.
 *  The light takes the colour as it is; the accent takes its tones. */
function apply(tint: string | null | undefined): void {
  const root = document.documentElement;
  const tones = tint && /^#[0-9a-f]{6}$/i.test(tint) ? accentTones(tint) : null;
  if (tint && /^#[0-9a-f]{6}$/i.test(tint)) root.style.setProperty("--backdrop-light", tint);
  else root.style.removeProperty("--backdrop-light");
  if (tones) {
    root.style.setProperty("--wallpaper-accent-light", tones[0]);
    root.style.setProperty("--wallpaper-accent-dark", tones[1]);
  } else {
    root.style.removeProperty("--wallpaper-accent-light");
    root.style.removeProperty("--wallpaper-accent-dark");
  }
}

/** Each read of the colour, and each change the shell sends, takes the next
 *  number, and goes on only if nothing later is on already: a read that comes
 *  back after a newer read or change can't put an older colour back. Shared
 *  by the splash's read and the backdrop's. */
let asked = 0;
let shown = 0;

/** `tint` on as answer `n`, unless a later answer is on already. */
function applyLatest(n: number, tint: string | null | undefined): void {
  if (n <= shown) return;
  shown = n;
  apply(tint);
}

/** Puts the current colour on, and follows its changes until the returned
 *  function is called. */
export function followWallpaperTint(): () => void {
  const bridge = typeof window !== "undefined" ? window.fleetify : undefined;
  if (!bridge?.wallpaperTint) return () => {};
  let alive = true;
  const read = () => {
    const n = ++asked;
    void bridge.wallpaperTint?.().then((t) => { if (alive) applyLatest(n, t); }).catch(() => undefined);
  };
  read();
  const stop = bridge.onWallpaperTint?.((t) => { if (alive) applyLatest(++asked, t); });
  // a switch between light and dark mode can change which picture a dynamic
  // desktop picture shows: ask again then (an event, not a poll)
  const scheme = window.matchMedia?.("(prefers-color-scheme: dark)");
  scheme?.addEventListener?.("change", read);
  return () => {
    alive = false;
    stop?.();
    scheme?.removeEventListener?.("change", read);
  };
}

/** The colour once, for the splash to wait on so the launch opens in it. */
export function readWallpaperTint(): Promise<void> {
  const read = typeof window !== "undefined" ? window.fleetify?.wallpaperTint : undefined;
  if (!read) return Promise.resolve();
  const n = ++asked;
  return read().then((t) => applyLatest(n, t)).catch(() => undefined);
}
