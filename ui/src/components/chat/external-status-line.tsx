/**
 * The line above the composer for a session that is open outside Fleetify:
 * "Open in a terminal · Working", or "Running in the background · Idle".
 *
 * It follows the session row, which the list poll refreshes, and renders
 * nothing once the session is closed there.
 */
import { externalStatusText } from "@/lib/cli-sessions";
import type { Session } from "@/types/session";

export function ExternalStatusLine({ session }: { session: Session }) {
  const text = externalStatusText(session);
  if (text === null) return null;
  // The outer gutter and the inner width are the composer's own (ChatInput's
  // root), so the line starts where the composer does.
  return (
    <div style={{ flexShrink: 0, padding: "0 16px 6px" }}>
      <div style={{
        maxWidth: 900, margin: "0 auto", paddingInline: 4,
        fontSize: 12, lineHeight: 1.5, color: "var(--c-low)",
        overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
      }}>
        {text}
      </div>
    </div>
  );
}
