/**
 * Smooth wheel scrolling for every scrollable area of the app, the way the chat scrolls (Lenis,
 * chat-view.tsx): a wheel or trackpad step moves a target, and the area glides to it.
 *
 * One listener for the whole document rather than a Lenis per list: it finds the area under the
 * pointer that can scroll that way (or its nearest ancestor that can: scroll chaining), and runs a
 * frame loop only while something is gliding. Left alone: areas that scroll themselves (Lenis — the
 * chat, the sidebar — the terminal, the code editor), anything marked `data-native-scroll`,
 * horizontal scrolling, pinch zoom (⌃-wheel), and everything when the user asks for reduced motion.
 */

/** How much of the remaining distance each frame covers: the chat's feel (Lenis lerp 0.1, a touch quicker). */
const LERP = 0.14;
/** Areas that scroll on their own. */
const OWN_SCROLL = ".lenis, [data-lenis-prevent], [data-native-scroll], .xterm, .cm-editor";

/** `last`: where the glide last put the area, to tell when something else moved it. */
interface Glide { target: number; raf: number; last: number }
const gliding = new Map<HTMLElement, Glide>();

function stopAll() {
  for (const g of gliding.values()) cancelAnimationFrame(g.raf);
  gliding.clear();
}

function canScroll(el: HTMLElement, dy: number): boolean {
  const oy = getComputedStyle(el).overflowY;
  if (oy !== "auto" && oy !== "scroll" && oy !== "overlay") return false;
  const max = el.scrollHeight - el.clientHeight;
  if (max <= 1) return false;
  return dy < 0 ? el.scrollTop > 0 : el.scrollTop < max - 0.5;
}

/** The area the wheel should move: the nearest one under the pointer that can scroll that way. */
function scrollerFor(start: EventTarget | null, dy: number): HTMLElement | null {
  let el = start instanceof Element ? (start as HTMLElement) : null;
  // Inside an area that scrolls on its own, that area decides, nested
  // scrollers included (Lenis leaves the ones it declines to native scroll).
  if (el?.closest(OWN_SCROLL)) return null;
  while (el && el !== document.body && el !== document.documentElement) {
    if (canScroll(el, dy)) return el;
    el = el.parentElement;
  }
  return null;
}

function glide(el: HTMLElement, g: Glide) {
  const step = () => {
    const cur = el.scrollTop;
    // something else scrolled it (a keyboard step, scrollIntoView): let that stand
    if (Math.abs(cur - g.last) > 1) { gliding.delete(el); return; }
    const diff = g.target - cur;
    if (Math.abs(diff) < 0.5) {
      el.scrollTop = g.target;
      gliding.delete(el);
      return;
    }
    el.scrollTop = cur + diff * LERP;
    g.last = el.scrollTop;
    // the area could not move (it reached an end, or was resized): stop rather than spin
    if (Math.abs(el.scrollTop - cur) < 0.05) { gliding.delete(el); return; }
    g.raf = requestAnimationFrame(step);
  };
  g.raf = requestAnimationFrame(step);
}

function onWheel(e: WheelEvent) {
  if (e.defaultPrevented || e.ctrlKey || e.metaKey) return;
  if (Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
  const dy = e.deltaMode === 1 ? e.deltaY * 16 : e.deltaMode === 2 ? e.deltaY * window.innerHeight : e.deltaY;
  if (!dy) return;
  const el = scrollerFor(e.target, dy);
  if (!el) return;
  e.preventDefault();
  const max = el.scrollHeight - el.clientHeight;
  let g = gliding.get(el);
  // something else moved the area since the glide's last frame: start over from where it is
  if (g && Math.abs(el.scrollTop - g.last) > 1) {
    cancelAnimationFrame(g.raf);
    gliding.delete(el);
    g = undefined;
  }
  if (g) {
    g.target = Math.max(0, Math.min(max, g.target + dy));
  } else {
    const fresh = { target: Math.max(0, Math.min(max, el.scrollTop + dy)), raf: 0, last: el.scrollTop };
    gliding.set(el, fresh);
    glide(el, fresh);
  }
}

/** Install it once for the window; returns the uninstall. Stands aside while the user asks for
 *  reduced motion, and follows that setting as it changes. */
export function installSmoothWheel(): () => void {
  if (typeof window === "undefined") return () => {};
  const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)");
  let on = false;
  const sync = () => {
    const want = !reduce?.matches;
    if (want === on) return;
    on = want;
    if (on) document.addEventListener("wheel", onWheel, { passive: false });
    else { document.removeEventListener("wheel", onWheel); stopAll(); }
  };
  sync();
  reduce?.addEventListener?.("change", sync);
  return () => {
    reduce?.removeEventListener?.("change", sync);
    document.removeEventListener("wheel", onWheel);
    stopAll();
  };
}
