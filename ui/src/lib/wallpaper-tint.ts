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

/** Puts the current colour on, and follows its changes until the returned
 *  function is called. */
export function followWallpaperTint(): () => void {
  const bridge = typeof window !== "undefined" ? window.fleetify : undefined;
  if (!bridge?.wallpaperTint) return () => {};
  let alive = true;
  const read = () => {
    void bridge.wallpaperTint?.().then((t) => { if (alive) apply(t); }).catch(() => undefined);
  };
  read();
  const stop = bridge.onWallpaperTint?.((t) => { if (alive) apply(t); });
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
  return read().then(apply).catch(() => undefined);
}
