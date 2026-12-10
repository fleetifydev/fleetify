/**
 * The composer's limits as one hairline across the card, between the box and
 * its tray: it fills with the context window, and turns amber, then red, as
 * that window or the plan's usage window runs out. Hovering it opens a small
 * card with the numbers (context used, each plan window and when it resets)
 * and the one thing that helps when the context is full: Compact.
 */
import { useEffect, useState } from "react";
import { useAppStore } from "@/stores/app-store";
import { useUsageStore, accountKey, liveWindow, windowLabel, resetsIn, planName, type UsageWindow } from "@/stores/usage-store";

function tokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(n % 1_000_000 === 0 ? 0 : 1)}M`;
  if (n >= 1000) return `${Math.round(n / 1000)}k`;
  return String(n);
}

/** The plan's usage windows (five hours, a week; not overage) of the account a
 *  session runs on, with a clock that moves by the minute for "resets in". */
export function usePlanWindows(sessionId: string | null | undefined): { windows: UsageWindow[]; now: number; plan: string | null } {
  const session = useAppStore((s) => (sessionId ? s.sessions.find((x) => x.id === sessionId) : undefined));
  const accounts = useUsageStore((s) => s.accounts);
  const accountOf = useUsageStore((s) => s.accountOf);
  const defaults = useUsageStore((s) => s.defaults);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const iv = window.setInterval(() => setNow(Date.now()), 60_000);
    return () => window.clearInterval(iv);
  }, []);
  const key = sessionId ? (accountOf[sessionId] ?? (session ? accountKey(session, defaults) : undefined)) : undefined;
  const windows = key && accounts[key]
    ? Object.values(accounts[key]!.windows).map((w) => liveWindow(w, now)).filter((w) => w.id !== "overage")
    : [];
  const auth = useUsageStore((s) => (key ? s.auth[key] : undefined));
  const plan = (key && accounts[key]?.plan) || auth?.plan || null;
  return { windows, now, plan };
}

/** What a usage window counts, said with the models it covers. */
function windowName(w: UsageWindow): string {
  if (w.id === "five_hour") return "5-hour · all models";
  if (w.id === "seven_day") return "Weekly · all models";
  if (w.id === "seven_day_opus") return "Weekly · Opus";
  if (w.id === "seven_day_sonnet") return "Weekly · Sonnet";
  return windowLabel(w);
}

/** Ring colour by how full: amber from 70%, red from 90% (or a spent window). */
const toneOf = (pct: number, limited = false) => (limited || pct >= 90 ? " is-high" : pct >= 70 ? " is-mid" : "");

/** Everything the usage views need: this chat's context window and the
 *  plan's windows, the tightest of them (for the ring), and the plan's name. */
export function useUsage(sessionId: string | null, used: number | undefined, max: number | undefined, fraction: number) {
  const { windows, now, plan } = usePlanWindows(sessionId);
  const ctxPct = Math.min(100, Math.round(used && max ? (used / max) * 100 : fraction * 100));
  const hasCtx = ctxPct > 0;
  const rows = windows.map((w) => ({ w, pct: w.used == null ? null : Math.round(w.used * 100) }));
  const limited = windows.some((w) => w.status === "limited");
  const peak = Math.max(hasCtx ? ctxPct : 0, ...rows.map((r) => (r.w.status === "limited" ? 100 : r.pct ?? 0)));
  return { now, plan, ctxPct, hasCtx, rows, limited, peak, known: hasCtx || windows.length > 0 };
}

/** A small ring that fills with the tightest limit (amber from 70%, red from 90%). */
export function UsageRing({ peak, limited, size = 14 }: { peak: number; limited?: boolean; size?: number }) {
  const C = 2 * Math.PI * 6;
  return (
    <svg className={`cz-ring2${toneOf(peak, limited)}`} viewBox="0 0 16 16" width={size} height={size} aria-hidden>
      <circle cx="8" cy="8" r="6" className="cz-usage__track" />
      <circle cx="8" cy="8" r="6" className="cz-usage__fill" strokeDasharray={C} strokeDashoffset={C * (1 - Math.min(100, peak) / 100)} />
    </svg>
  );
}

/** The usage rows: this chat's context window and each plan window, named
 *  with the models it covers, how full and when it resets; Compact beside
 *  the title when the context is filling. */
export function UsageRows({ sessionId, used, max, fraction, onCompact }: {
  sessionId: string | null; used?: number; max?: number; fraction: number; onCompact?: () => void;
}) {
  const u = useUsage(sessionId, used, max, fraction);
  if (!u.known) return null;
  return (
    <div className="cz-usage__rows">
      <div className="cz-usage__head">
        <span>{u.plan ? `Usage limits · ${planName(u.plan)}` : "Usage limits"}</span>
        {onCompact && u.hasCtx && u.ctxPct >= 20 && (
          <button type="button" className="cz-usage__act" onMouseDown={(e) => e.preventDefault()} onClick={onCompact}>Compact</button>
        )}
      </div>
      {u.hasCtx && (
        <div className="cz-usage__row">
          <div className="cz-usage__line">
            <span className="cz-usage__name">Context · this chat</span>
            <span className="cz-usage__meta">{used && max ? `${tokens(used)} of ${tokens(max)}` : ""}<b>{u.ctxPct}%</b></span>
          </div>
          <div className={`cz-usage__bar${toneOf(u.ctxPct)}`}><i style={{ width: `${u.ctxPct}%` }} /></div>
        </div>
      )}
      {u.rows.map(({ w, pct }) => (
        <div key={w.id} className="cz-usage__row">
          <div className="cz-usage__line">
            <span className="cz-usage__name">{windowName(w)}</span>
            <span className="cz-usage__meta">
              {w.resetsAt ? `Resets ${resetsIn(w.resetsAt, u.now)}` : ""}
              <b>{w.status === "limited" ? "Limit reached" : pct == null ? "OK" : `${pct}%`}</b>
            </span>
          </div>
          <div className={`cz-usage__bar${toneOf(pct ?? 0, w.status === "limited")}`}><i style={{ width: `${w.status === "limited" ? 100 : pct ?? 0}%` }} /></div>
        </div>
      ))}
    </div>
  );
}

/**
 * The composer's usage: a small ring in the bar that fills with the tightest
 * limit (this chat's context window, or a plan window), and on hover a
 * compact card that names each limit, the models it covers, how full it is
 * and when it resets, with Compact for the context window.
 */
export function ComposerLimits({ sessionId, used, max, fraction, onCompact }: {
  sessionId: string | null;
  used?: number;
  max?: number;
  /** the context window used, 0–1, when the token counts are not known */
  fraction: number;
  /** compact the conversation; absent where it can't be (no session, running) */
  onCompact?: () => void;
}) {
  const { windows, now, plan } = usePlanWindows(sessionId);
  const ctxPct = Math.min(100, Math.round(used && max ? (used / max) * 100 : fraction * 100));
  const hasCtx = ctxPct > 0;
  if (!hasCtx && windows.length === 0) return null;

  const rows = windows.map((w) => ({ w, pct: w.used == null ? null : Math.round(w.used * 100) }));
  const limited = windows.some((w) => w.status === "limited");
  const peak = Math.max(hasCtx ? ctxPct : 0, ...rows.map((r) => (r.w.status === "limited" ? 100 : r.pct ?? 0)));
  const C = 2 * Math.PI * 6;

  return (
    <div className="cz-usage">
      <button
        type="button"
        className={`cz-icon cz-usage__btn${toneOf(peak, limited)}`}
        aria-label={`Usage: ${peak}% of the tightest limit`}
        onMouseDown={(e) => e.preventDefault()}
      >
        <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden>
          <circle cx="8" cy="8" r="6" className="cz-usage__track" />
          <circle cx="8" cy="8" r="6" className="cz-usage__fill" strokeDasharray={C} strokeDashoffset={C * (1 - Math.min(100, peak) / 100)} />
        </svg>
      </button>
      <div className="cz-usage__pop" role="tooltip">
        <div className="cz-usage__head">
          <span>{plan ? `Usage limits · ${planName(plan)}` : "Usage limits"}</span>
          {onCompact && hasCtx && ctxPct >= 20 && (
            <button type="button" className="cz-usage__act" onMouseDown={(e) => e.preventDefault()} onClick={onCompact}>Compact</button>
          )}
        </div>
        {hasCtx && (
          <div className="cz-usage__row">
            <div className="cz-usage__line">
              <span className="cz-usage__name">Context · this chat</span>
              <span className="cz-usage__meta">{used && max ? `${tokens(used)} of ${tokens(max)}` : ""}<b>{ctxPct}%</b></span>
            </div>
            <div className={`cz-usage__bar${toneOf(ctxPct)}`}><i style={{ width: `${ctxPct}%` }} /></div>
          </div>
        )}
        {rows.map(({ w, pct }) => (
          <div key={w.id} className="cz-usage__row">
            <div className="cz-usage__line">
              <span className="cz-usage__name">{windowName(w)}</span>
              <span className="cz-usage__meta">
                {w.resetsAt ? `Resets ${resetsIn(w.resetsAt, now)}` : ""}
                <b>{w.status === "limited" ? "Limit reached" : pct == null ? "OK" : `${pct}%`}</b>
              </span>
            </div>
            <div className={`cz-usage__bar${toneOf(pct ?? 0, w.status === "limited")}`}><i style={{ width: `${w.status === "limited" ? 100 : pct ?? 0}%` }} /></div>
          </div>
        ))}
      </div>
    </div>
  );
}
