import { useEffect } from "react";
import { followWallpaperTint } from "@/lib/wallpaper-tint";

/**
 * The moving backdrop behind the screens before the main shell: soft light
 * drifting slowly from side to side, in the colour of the desktop picture
 * behind the window (`--backdrop-light`, lib/wallpaper-tint.ts, macOS), else
 * the brand blue (`--m-brand`, docs/BRAND.md). App mounts it once for all of those screens, so it carries on from
 * one to the next.
 *
 * Decoration only: hidden from assistive technology and never in the way of
 * a click or a window drag (`pointer-events: none`). Still, without motion,
 * when the system asks for reduced motion. The styles are in globals.css
 * (`.onboarding-backdrop`).
 */
export function OnboardingBackdrop() {
  useEffect(() => followWallpaperTint(), []);

  return (
    <div className="onboarding-backdrop" data-testid="onboarding-backdrop" aria-hidden="true">
      <span className="onboarding-backdrop__light onboarding-backdrop__light--a" />
      <span className="onboarding-backdrop__light onboarding-backdrop__light--b" />
      <span className="onboarding-backdrop__light onboarding-backdrop__light--c" />
    </div>
  );
}
