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

/** The picture's colour on, or, when the shell has none for this picture, the
 *  brand blue back: never the colour of a picture no longer on the desktop. */
function apply(tint: string | null | undefined): void {
  const root = document.documentElement;
  if (tint && /^#[0-9a-f]{6}$/i.test(tint)) root.style.setProperty("--backdrop-light", tint);
  else root.style.removeProperty("--backdrop-light");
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
