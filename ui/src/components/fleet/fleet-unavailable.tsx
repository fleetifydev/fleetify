/**
 * What the Fleet hub and the Fleet panel show when the backend carries no
 * Fleet (`useServerFeature("fleet")` is false): a short note and a link to
 * the official app. Agents, sessions and the rest of the app work as usual.
 */
import { Download } from "lucide-react";
import { openExternalUrl } from "@/lib/links";
import { OFFICIAL_APP_DOWNLOAD_URL } from "@/lib/features/server-features";

export function FleetUnavailable({ compact = false }: { compact?: boolean }) {
  return (
    <div
      role="note"
      data-testid="fleet-unavailable"
      style={{
        display: "flex", flexDirection: "column", alignItems: compact ? "flex-start" : "center",
        gap: 8, padding: compact ? "12px 14px" : 24,
        textAlign: compact ? "left" : "center",
        color: "var(--c-low)", fontSize: compact ? 12 : 13, lineHeight: 1.5,
      }}
    >
      <div style={{ color: "var(--foreground)", fontWeight: 500, fontSize: compact ? 12.5 : 15 }}>
        Fleet is part of the official Fleetify app
      </div>
      <div>
        This build runs your agents and sessions; Fleet, the orchestrator that
        plans and hands out work across them, comes with the official app.
      </div>
      <a
        href={OFFICIAL_APP_DOWNLOAD_URL}
        onClick={(e) => { e.preventDefault(); openExternalUrl(OFFICIAL_APP_DOWNLOAD_URL); }}
        style={{
          display: "inline-flex", alignItems: "center", gap: 6, marginTop: 4,
          color: "var(--foreground)", fontSize: 12, textDecoration: "underline",
          cursor: "pointer",
        }}
      >
        <Download size={12} />
        Download the official app
      </a>
    </div>
  );
}
