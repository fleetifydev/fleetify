/** How full a session's context window is, as a short meter: "ctx 64%" with a thin bar. Orange past
 *  80%, red past 92%, where the agent is about to compact its conversation. Nothing until the agent
 *  has reported it (after its first turn). `wide` adds the token counts, for a detail view; `ring`
 *  draws the share as a small filling ring in place of the bar, for a line of facts. */
import { contextLevel, tokens, useUsageStore } from "@/stores/usage-store";

export function ContextMeter({ sessionId, wide, ring, className }: { sessionId: string; wide?: boolean; ring?: boolean; className?: string }) {
  const c = useUsageStore(s => s.context[sessionId]);
  const lv = contextLevel(c);
  if (!c || !lv) return null;
  const title = `Context window: ${tokens(c.used)} of ${tokens(c.window)} tokens (${lv.pct}%)${lv.tone === "ok" ? "" : lv.tone === "warning" ? ". Getting full: the agent will compact soon." : ". Nearly full: the agent is about to compact."}`;
  if (ring) {
    const r = 5.2, len = 2 * Math.PI * r;
    return (
      <span className={`ctx-meter is-ring t-${lv.tone}${className ? ` ${className}` : ""}`} title={title}>
        <svg width="11" height="11" viewBox="0 0 16 16" aria-hidden>
          <circle className="ctx-track" cx="8" cy="8" r={r} fill="none" strokeWidth="3" />
          <circle className="ctx-arc" cx="8" cy="8" r={r} fill="none" strokeWidth="3" strokeDasharray={`${(len * Math.min(100, lv.pct)) / 100} ${len}`} transform="rotate(-90 8 8)" />
        </svg>
        <span className="ctx-v">{lv.pct}%</span>
      </span>
    );
  }
  return (
    <span className={`ctx-meter t-${lv.tone}${wide ? " is-wide" : ""}${className ? ` ${className}` : ""}`} title={title}>
      <span className="ctx-l">{wide ? "Context" : "ctx"}</span>
      <i><b style={{ width: `${lv.pct}%` }} /></i>
      <span className="ctx-v">{lv.pct}%</span>
      {wide && <span className="ctx-n">{tokens(c.used)} / {tokens(c.window)}</span>}
    </span>
  );
}
