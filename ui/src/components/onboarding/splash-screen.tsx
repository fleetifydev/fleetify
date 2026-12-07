import { useEffect, useState } from "react";
import { LAUNCH_LOCKUP } from "./launch-lockup";
import { readWallpaperTint } from "@/lib/wallpaper-tint";

interface SplashScreenProps {
  onDone: () => void;
  /** While true the splash stays up, neither fading out nor calling
   *  `onDone`: the start doesn't know yet whether the user is signed in, or
   *  is loading the model lists, and moves on by itself once it has. */
  hold?: boolean;
}

/** The longest the splash waits for the page to be ready before it hands over anyway, ms. */
const READY_CAP_MS = 700;

/**
 * Splash: the first frame, held only until the page is ready (the fonts, the wordmark's included, have
 * arrived and a frame has been painted). It draws nothing of its own; the backdrop behind it is the frame. The launch is the welcome
 * screen's (`WelcomeScreen intro`): one element, one timeline, so nothing is handed from one screen to
 * another mid-movement and nothing can hitch at a seam. The whole surface is a drag region.
 */
export function SplashScreen({ onDone, hold = false }: SplashScreenProps) {
  // The page's readiness is waited on from the first frame, held or not, so a
  // hold that ends doesn't start the wait over.
  const [ready, setReady] = useState(false);
  useEffect(() => {
    let alive = true;
    const markReady = () => { if (alive) setReady(true); };
    const cap = setTimeout(markReady, READY_CAP_MS);
    // the wordmark's font too: the welcome screen measures the lockup the moment it takes over, and a font
    // that arrived later would move the mark off the centre the launch starts it from
    const fonts = document.fonts;
    // and the light's colour from the desktop picture, so the launch opens in it
    void Promise.all([fonts?.ready, fonts?.load(`700 ${LAUNCH_LOCKUP.word}px "Geist Variable"`), readWallpaperTint()].map(f => f?.catch(() => undefined)))
      .then(markReady);
    return () => { alive = false; clearTimeout(cap); };
  }, []);

  useEffect(() => {
    // held: the start moves on by itself once it knows where to go
    if (!ready || hold) return;
    let alive = true, raf = 0;
    raf = requestAnimationFrame(() => { raf = requestAnimationFrame(() => { if (alive) onDone(); }); });
    return () => { alive = false; cancelAnimationFrame(raf); };
  }, [ready, onDone, hold]);

  return <div className="drag-region" style={{ height: "100vh", width: "100vw", background: "transparent" }} />;
}
