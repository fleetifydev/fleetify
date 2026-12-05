/**
 * What the app shows of the plan Fleet is offered under, when the backend
 * names one (`useFleetPlan`): during early access, a badge beside Fleet's
 * name in the hub's header, and a note the first time the hub opens, until
 * it is dismissed. Without a plan, neither shows.
 */
import { useState } from "react";
import { X } from "lucide-react";
import { useFleetPlan } from "@/lib/features/server-features";

const EARLY_ACCESS_DETAIL =
  "Fleet is free while it is in early access. It will move to a paid plan later; we'll let you know before that happens.";

/** Where the dismissal of the early-access note is kept. */
export const EARLY_ACCESS_NOTICE_KEY = "fleetify.fleet-early-access-notice.dismissed";

function noticeDismissed(): boolean {
  try {
    return localStorage.getItem(EARLY_ACCESS_NOTICE_KEY) === "1";
  } catch {
    return false;
  }
}

/** The badge beside Fleet's name: "Early access · Free for now". */
export function FleetPlanBadge() {
  const plan = useFleetPlan();
  if (plan !== "early_access") return null;
  return (
    <span
      data-testid="fleet-plan-badge"
      title={EARLY_ACCESS_DETAIL}
      className="no-drag"
      style={{
        display: "inline-flex", alignItems: "center", height: 20, padding: "0 8px",
        borderRadius: 999, border: "1px solid var(--border)",
        color: "var(--c-low)", fontSize: 11, lineHeight: 1, whiteSpace: "nowrap",
        cursor: "default", userSelect: "none",
      }}
    >
      Early access · Free for now
    </span>
  );
}

/** The note the hub shows once, until the user dismisses it. */
export function FleetEarlyAccessNotice() {
  const plan = useFleetPlan();
  const [dismissed, setDismissed] = useState(noticeDismissed);
  if (plan !== "early_access" || dismissed) return null;
  const dismiss = () => {
    try {
      localStorage.setItem(EARLY_ACCESS_NOTICE_KEY, "1");
    } catch {
      /* not kept: it shows again next time */
    }
    setDismissed(true);
  };
  return (
    <div
      role="note"
      data-testid="fleet-early-access-notice"
      className="no-drag"
      style={{
        position: "absolute", top: 56, left: "50%", transform: "translateX(-50%)", zIndex: 5,
        width: "min(420px, calc(100% - 32px))", padding: "12px 14px",
        display: "flex", gap: 12, alignItems: "flex-start",
        background: "var(--card)", border: "1px solid var(--border)", borderRadius: 10,
        boxShadow: "0 8px 24px rgba(0, 0, 0, 0.25)",
        fontSize: 12.5, lineHeight: 1.5, color: "var(--c-low)",
      }}
    >
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ color: "var(--foreground)", fontWeight: 500, marginBottom: 2 }}>
          Fleet is free during early access
        </div>
        <div>{EARLY_ACCESS_DETAIL}</div>
        <button
          type="button"
          onClick={dismiss}
          style={{
            marginTop: 8, padding: "4px 10px", borderRadius: 6,
            border: "1px solid var(--border)", background: "transparent",
            color: "var(--foreground)", fontSize: 12, cursor: "pointer",
          }}
        >
          Got it
        </button>
      </div>
      <button
        type="button"
        aria-label="Dismiss"
        onClick={dismiss}
        style={{ background: "transparent", border: 0, padding: 2, color: "var(--c-low)", cursor: "pointer" }}
      >
        <X size={14} />
      </button>
    </div>
  );
}
