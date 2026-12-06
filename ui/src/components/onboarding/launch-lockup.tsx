import type { CSSProperties, Ref } from "react";
import { LogoMark } from "@/components/brand/logo-mark";

/** The welcome screen's lockup: the mark and the "Fleetify" wordmark, side by side. */
export const LAUNCH_LOCKUP = { mark: 26, gap: 9, word: 22 } as const;

interface LaunchLockupProps {
  /** The whole lockup, for the launch to move the pair as one. */
  lockupRef?: Ref<HTMLDivElement>;
  /** The mark's own element, for the launch to bring it in. */
  markRef?: Ref<HTMLSpanElement>;
  /** The wordmark's element, for the launch to bring it in. */
  wordRef?: Ref<HTMLSpanElement>;
  style?: CSSProperties;
}

export function LaunchLockup({ lockupRef, markRef, wordRef, style }: LaunchLockupProps) {
  return (
    <div ref={lockupRef} style={{ display: "inline-flex", alignItems: "center", gap: LAUNCH_LOCKUP.gap, color: "var(--m-text)", ...style }}>
      <span ref={markRef} style={{ display: "flex" }}>
        <LogoMark size={LAUNCH_LOCKUP.mark} color="currentColor" />
      </span>
      <span
        ref={wordRef}
        style={{
          fontFamily: "'Geist Variable', 'Geist', system-ui, sans-serif",
          fontWeight: 700,
          fontSize: LAUNCH_LOCKUP.word,
          letterSpacing: "-0.025em",
          lineHeight: 1,
          whiteSpace: "nowrap",
        }}
      >
        Fleetify
      </span>
    </div>
  );
}
