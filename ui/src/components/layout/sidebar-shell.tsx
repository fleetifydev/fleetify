import type { ReactNode } from "react";
import { usesInAppTitleBar } from "@/lib/utils";

/** Shared default sidebar width. app-shell's LEFT_DEFAULT is set from this;
 *  Settings/Library render at it. Replaces the old hand-coded 224s. */
export const SIDEBAR_DEFAULT_WIDTH = 224;

/** Shared nav row — icon + label, optional active/badge/count. Moved here
 *  from sidebar.tsx so Fleet, Settings, and Library share one definition. */
export function SideRow({
  icon, label, onClick, badge, active, count, tourKey, hint,
}: {
  icon?: ReactNode; label: string; onClick?: () => void;
  badge?: string; active?: boolean; count?: number; tourKey?: string;
  /** A shortcut shown quietly at the row's end (Search: ⌘K). */
  hint?: string;
}) {
  // The sign-in pages' look: a neutral grey wash for the chosen row (never a colour), 32px rows.
  const baseBg = active ? "rgba(var(--fg-rgb),0.085)" : "transparent";
  const baseColor = active ? "var(--c-high)" : "var(--c-med)";
  const iconColor = active ? "var(--c-high)" : "var(--c-dim)";
  return (
    <button onClick={onClick} data-tour={tourKey} style={{
      display: "flex", alignItems: "center", gap: 11, width: "100%",
      height: 32, padding: "0 10px", border: "none", cursor: "pointer",
      textAlign: "left", fontSize: 13.5, fontWeight: active ? 500 : 400, letterSpacing: "-0.006em",
      borderRadius: 8, background: baseBg,
      color: baseColor, transition: "none",
    }}
      onMouseEnter={e => { if (!active) { e.currentTarget.style.background = "rgba(var(--fg-rgb),0.05)"; e.currentTarget.style.color = "var(--c-high)"; } }}
      onMouseLeave={e => { if (!active) { e.currentTarget.style.background = "transparent"; e.currentTarget.style.color = "var(--c-med)"; } }}
    >
      {icon != null && <span style={{ flexShrink: 0, display: "flex", color: iconColor, transition: "none" }}>{icon}</span>}
      <span style={{ flex: 1 }}>{label}</span>
      {count != null && count > 0 && (
        <span style={{ fontSize: 11, color: active ? "var(--c-dim)" : "var(--c-ghost)", fontVariantNumeric: "tabular-nums", lineHeight: 1, flexShrink: 0 }}>{count}</span>
      )}
      {hint && (
        <span style={{ fontSize: 11.5, color: "var(--c-ghost)", letterSpacing: "0.02em", flexShrink: 0 }}>{hint}</span>
      )}
      {badge && (
        <span style={{ fontSize: 9.5, color: "var(--c-low)", background: "var(--c-srf2)", padding: "1px 6px", borderRadius: 3, fontWeight: 500, letterSpacing: 0.2 }}>{badge}</span>
      )}
    </button>
  );
}

interface SidebarShellProps {
  caption?: { icon: ReactNode; label: string };
  topBar?: ReactNode;
  /** The top bar fills the row from the traffic lights on (Fleet's back / forward
   *  and Map / Chat switch) instead of sitting at the right edge. On macOS the row
   *  stays a drag region: the caller marks its own controls no-drag. */
  topBarFill?: boolean;
  /** Fixed (non-scrolling) content rendered after the caption and before the
   *  scroll area. Fleet's search overlay lives here so it stays pinned while
   *  the session list scrolls. */
  aboveScroll?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  width?: number | string;
  chrome?: boolean;
  /** When set, becomes the `data-tour` attribute on the <nav>. Fleet passes
   *  "sidebar-rail" so the first-launch tour can anchor on the shell's nav. */
  navTour?: string;
  /** Whether the shell owns the scroll area. `true` (default, Settings/Library)
   *  wraps `children` in a `scroll-subtle` `overflowY:auto` div. `false` (Fleet)
   *  renders a plain non-overflow `flex:1` div so the caller's own scroller
   *  (Fleet's `<ReactLenis>`) owns scrolling — no double scroll container. The
   *  `0 6px` padding is identical either way so rows align. */
  scroll?: boolean;
}

/** The shared left-sidebar chrome: optional outer card, 44px top bar (beside
 *  the window buttons on macOS; elsewhere only with a `topBar`, the title bar
 *  above having those), optional rail caption, optional fixed
 *  above-scroll slot, scroll area, optional footer. `chrome={false}` returns
 *  just the <nav> (Fleet, whose card lives in app-shell); `chrome={true}`
 *  draws the card (Settings/Library). */
export function SidebarShell({
  caption, topBar, topBarFill = false, aboveScroll, children, footer,
  width = SIDEBAR_DEFAULT_WIDTH, chrome = true, navTour, scroll = true,
}: SidebarShellProps) {
  const inApp = usesInAppTitleBar();
  const nav = (
    <nav data-tour={navTour} style={{
      height: "100%", display: "flex", flexDirection: "column",
      background: "var(--sidebar)", overflow: "hidden", userSelect: "none",
    }}>
      {inApp && !topBar && <div style={{ height: 12, flexShrink: 0 }} />}
      {(!inApp || topBar) && (
        <div className={inApp ? "side-toprow" : "drag-region side-toprow"} style={{
          height: 44, flexShrink: 0, display: "flex", alignItems: "center",
          // Fleet's sidebar runs to the window's edge: the lights sit 22pt in
          // from its top and left, so its row starts clear of them and stays on
          // their centre line. Settings / Library draw an inset card (8pt down).
          // Off macOS the title bar above has the window's buttons and drags
          // the window: the row starts at the sidebar's edge, and only when the
          // page has something for it (Fleet's back / forward and Map / Chat).
          padding: inApp ? "0 12px" : chrome ? "0 10px 0 78px" : "0 12px 0 80px",
        }}>
          {!topBarFill && <div style={{ flex: 1 }} />}
          {topBar && (
            <div className={topBarFill ? undefined : "no-drag"} style={{ display: "flex", alignItems: "center", gap: 1, marginTop: chrome && !inApp ? -16 : 0, flex: topBarFill ? 1 : undefined, minWidth: 0 }}>
              {topBar}
            </div>
          )}
        </div>
      )}
      {caption && <div className="side-title">{caption.label}</div>}
      {aboveScroll && <div style={{ flexShrink: 0 }}>{aboveScroll}</div>}
      {scroll ? (
        <div className="scroll-subtle" style={{ flex: 1, overflowY: "auto", minHeight: 0, padding: "0 6px" }}>
          {children}
        </div>
      ) : (
        /* Caller owns scrolling. A transparent flex-column pass-through so a
           `flex:1` child (e.g. Fleet's <ReactLenis>) still resolves to a
           bounded height and scrolls instead of clipping. No overflow and no
           padding here: the caller's subtree supplies its own inner padding,
           so adding `0 6px` would double-inset the rows. */
        <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
          {children}
        </div>
      )}
      {footer && <div style={{ flexShrink: 0, padding: "6px 6px 8px" }}>{footer}</div>}
    </nav>
  );
  if (!chrome) return nav;
  return (
    <div style={{
      width, flexShrink: 0, marginTop: 8, marginBottom: 8,
      borderRadius: 8, border: "1px solid var(--c-brd)",
      background: "var(--sidebar)", overflow: "hidden",
    }}>
      {nav}
    </div>
  );
}
