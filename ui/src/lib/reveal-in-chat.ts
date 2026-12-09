/**
 * Brings something the user just opened in the chat (a step's output, a
 * folded turn's steps) into view: the chat follows it down as it grows, so
 * the user can read it without scrolling by hand. It never scrolls the
 * thing's own top out of view, and it stops the moment the user scrolls.
 */
const TOP_ROOM = 84;     // the chat header floats over the transcript's top
const BOTTOM_ROOM = 28;  // and the composer's fade over its bottom
const FOLLOW_MS = 650;   // long enough to ride the open animation

export function revealInChat(el: HTMLElement | null | undefined): void {
  if (!el) return;
  const sc = el.closest<HTMLElement>("[data-chat-scroll]");
  if (!sc) return;
  const instant = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  let stopped = false;
  const stop = () => { stopped = true; };
  sc.addEventListener("wheel", stop, { once: true, passive: true });
  sc.addEventListener("touchstart", stop, { once: true, passive: true });
  const start = performance.now();
  let last = start;

  const step = (now: number) => {
    if (stopped) return;
    const done = now - start >= FOLLOW_MS;
    const box = sc.getBoundingClientRect();
    const r = el.getBoundingClientRect();
    const below = r.bottom - (box.bottom - BOTTOM_ROOM);
    const room = r.top - (box.top + TOP_ROOM);
    const want = Math.min(below, Math.max(0, room));
    if (want > 0.5) {
      // Ease by elapsed time, not frame count, so a throttled frame rate
      // still arrives; the last frame lands exactly.
      const k = 1 - Math.pow(0.8, (now - last) / 16.7);
      sc.scrollTop += instant || done ? want : Math.max(1, want * k);
    }
    last = now;
    if (!done) requestAnimationFrame(step);
    else {
      sc.removeEventListener("wheel", stop);
      sc.removeEventListener("touchstart", stop);
    }
  };
  requestAnimationFrame(step);
}
