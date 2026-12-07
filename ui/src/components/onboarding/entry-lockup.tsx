import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { LogoMark } from "@/components/brand/logo-mark";

/** The way into the app at the end of onboarding, carried by Fleetify's
 *  lockup. It takes over from the onboarding chat's header lockup where that
 *  one stands, comes to the middle a little larger (as on launch) while the
 *  chat goes and the window opens to the app's size around it, then the word
 *  goes and the mark settles into its place on the page (the empty hub's mark
 *  over "Talk to Fleetify", or the map's lockup), and the page builds under
 *  it (globals.css, `:root[data-entry]`). With nothing to settle into, it
 *  fades where it is. Under reduced motion the app never mounts this. */

/** The onboarding chat's header lockup: its middle, from the top of the window. */
const HEADER_MID = 26;
/** How much larger the lockup is in the middle. */
const CENTER_SCALE = 1.45;
/** The window opens on the shell's spring; the mark waits for it before settling. */
const OPEN_MS = 820;
/** The move to the middle (globals.css .entry-lockup) ends before it settles. */
const CENTER_MS = 640;
/** The longest it waits for the page to be there before letting go. */
const WAIT_MS = 4000;
const SPRING = "cubic-bezier(0.32, 0.72, 0, 1)";
/** After the mark lands on the empty map, how long the map's build runs (its last part, the sidebar, ends here). */
const BUILD_MAP_MS = 1900;

type Phase = "start" | "center" | "settle";

export function EntryLockup({ main, onDone }: {
  /** the main shell is mounted: the window is opening */
  main: boolean;
  /** the page is built and the lockup gone */
  onDone: () => void;
}) {
  const [phase, setPhase] = useState<Phase>("start");
  const [wordGone, setWordGone] = useState(false);
  const [veilGone, setVeilGone] = useState(false);
  const lockRef = useRef<HTMLDivElement>(null);
  const markRef = useRef<HTMLDivElement>(null);
  const settledRef = useRef(false);
  const onDoneRef = useRef(onDone);
  useEffect(() => { onDoneRef.current = onDone; }, [onDone]);

  // The page under it stays unbuilt until the mark settles (globals.css).
  useLayoutEffect(() => {
    document.documentElement.dataset.entry = "wait";
    return () => { delete document.documentElement.dataset.entry; };
  }, []);

  // To the middle, the frame after it took the header's place; a timer too,
  // as a window behind another one gets no frames.
  const centerAtRef = useRef<number | null>(null);
  useEffect(() => {
    const go = () => { if (centerAtRef.current === null) { centerAtRef.current = performance.now(); setPhase("center"); } };
    let raf = requestAnimationFrame(() => { raf = requestAnimationFrame(go); });
    const t = window.setTimeout(go, 60);
    return () => { cancelAnimationFrame(raf); clearTimeout(t); };
  }, []);

  // Once the window has opened and the page is there: settle.
  useEffect(() => {
    if (!main) return;
    const started = performance.now();
    let poll = 0;
    let timers: number[] = [];
    const finish = (buildMs: number) => {
      timers.push(window.setTimeout(() => {
        delete document.documentElement.dataset.entry;
        onDoneRef.current();
      }, buildMs));
    };
    const settle = () => {
      if (settledRef.current) return;
      settledRef.current = true;
      clearInterval(poll);
      const target = document.querySelector<HTMLElement>(".efm-lockup")
        ?? document.querySelector<HTMLElement>(".landing-head [role=img]")
        ?? document.querySelector<HTMLElement>(".fr-lockup");
      setPhase("settle");
      setVeilGone(true);
      document.documentElement.dataset.entry = "build";
      const lock = lockRef.current, mark = markRef.current;
      if (!target || !lock || !mark) { finish(1250); return; }
      // a whole lockup (the empty map's, or the map's) takes the whole lockup; the hub's lone mark takes the mark
      const toLockup = target.classList.contains("fr-lockup") || target.classList.contains("efm-lockup");
      const moving = toLockup ? lock : mark;
      if (!toLockup) setWordGone(true);
      const from = moving.getBoundingClientRect(), to = target.getBoundingClientRect();
      const dx = (to.left + to.width / 2) - (from.left + from.width / 2);
      const dy = (to.top + to.height / 2) - (from.top + from.height / 2);
      const s = to.height / from.height;
      // The whole lockup onto the map's lockup; or the mark alone onto the
      // hub's mark, moving inside the scaled lockup, so in the lockup's units.
      const frames = toLockup
        ? [{ transform: `translate(-50%, -50%) scale(${CENTER_SCALE})` },
           { transform: `translate(calc(-50% + ${dx}px), calc(-50% + ${dy}px)) scale(${CENTER_SCALE * s})` }]
        : [{ transform: "none" }, { transform: `translate(${dx / CENTER_SCALE}px, ${dy / CENTER_SCALE}px) scale(${s})` }];
      target.style.opacity = "0";
      const anim = moving.animate(frames, { duration: 720, easing: SPRING, fill: "forwards" });
      anim.onfinish = () => {
        target.style.opacity = "";
        if (lock) lock.style.visibility = "hidden";
        // the empty map builds in a longer sequence (globals.css, "the way in lands on the map")
        finish(target.classList.contains("efm-lockup") ? BUILD_MAP_MS : 560);
      };
    };
    const look = () => {
      const now = performance.now(), waited = now - started;
      const centered = centerAtRef.current !== null && now - centerAtRef.current >= CENTER_MS;
      const ready = document.querySelector(".efm-lockup, .landing-head [role=img], .fr-lockup");
      if ((waited >= OPEN_MS && centered && ready) || waited >= WAIT_MS) settle();
    };
    // a timer, not frames: a window behind another one gets no frames
    poll = window.setInterval(look, 50);
    return () => { clearInterval(poll); timers.forEach(clearTimeout); timers = []; };
  }, [main]);

  return (
    <>
      {/* the page's background over the shell until the mark settles; under
          onboarding's backdrop, which fades out over it as the window opens */}
      {main && <div className="entry-veil" data-gone={veilGone || undefined} aria-hidden />}
      <div
        aria-hidden
        ref={lockRef}
        className="entry-lockup"
        data-phase={phase}
        style={{ ["--entry-header" as string]: `${HEADER_MID}px`, ["--entry-scale" as string]: CENTER_SCALE }}
      >
        <div ref={markRef} className="entry-lockup__mark"><LogoMark size={18} color="currentColor" ariaLabel="" /></div>
        <span className="entry-lockup__word" data-gone={wordGone || undefined}>Fleetify</span>
      </div>
    </>
  );
}
