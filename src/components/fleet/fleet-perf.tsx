/** How the agents perform, in the control centre (services/metrics, read by metrics-store): the fleet, each agent
 *  and each model over a window of time, a turn that runs now against what is usual for it, and one session's own.
 *
 *  Figures, not verdicts: a rate shows with how many turns it is of, and a range rather than a bare percentage when
 *  it is of few; a median and the time nine turns in ten stay under, never an average a single stuck turn can drag.
 *  No money: what a subscription costs is not per turn, and the overview already says what API keys have paid. */
import type { ReactNode } from "react";
import { liveNow, type LiveTurn, type Pace, type Rate, type SessionMetrics, type Summary } from "@/stores/metrics-store";
import { kfmt, QUIET_MS, span } from "./card-face";

const pct = (x: number) => `${Math.round(x * 100)}%`;
const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** A stretch of time as short as it reads, days included: 42s, 4:05, 3h 10m, 2d 4h. */
export function stretch(ms: number): string {
  const h = Math.floor(ms / 3_600_000);
  return h >= 48 ? `${Math.floor(h / 24)}d ${h % 24}h` : span(ms);
}

/** A group's figures in one line, for a row of the list. */
export function perfLine(s: Summary): string {
  return [plural(s.turns, "turn"), s.success ? `${pct(s.success.value)} succeeded` : "", s.turn_ms ? `usually ${span(s.turn_ms.p50)}` : ""].filter(Boolean).join(" · ");
}

/** A running turn against what is usual for it, in words: the same as the card says. */
export function paceLine(live: { active: number; quiet: number }, pace: Pace | null): { text: string; warn: boolean } {
  if (live.quiet >= QUIET_MS) return { text: `Nothing from it for ${span(live.quiet)}`, warn: true };
  if (!pace) return { text: `${span(live.active)} into its turn`, warn: false };
  const r = live.active / pace.usual_ms;
  const warn = live.active > pace.long_ms;
  return { text: r < 1 ? `${span(live.active)}, within its usual ${span(pace.usual_ms)}` : r < 1.5 ? `${span(live.active)}, past its usual ${span(pace.usual_ms)}` : `${span(live.active)}, ${r < 10 ? r.toFixed(1) : Math.round(r)}× its usual`, warn };
}

/** "9 in 10 under" a time, when there are turns enough to say it; the longest, when there are not. */
const ninety = (d: { n: number; p90: number; max: number }) => (d.n >= 10 ? `9 in 10 under ${span(d.p90)}` : `longest ${span(d.max)}`);

const rateTitle = (r: Rate, what: string) =>
  `${r.k} of ${r.n} ${what}. With this many, the true rate is likely between ${pct(r.low)} and ${pct(r.high)}.`;

/** The six figures that say most: how many turns, how many ended well, how long one takes, how soon it answers,
 *  how much it leans on tools, and how much of what it reads comes from the cache. */
function Tiles({ s, note }: { s: Summary; note: string }) {
  const o = s.outcomes, failed = o.error + o.timeout, t = s.tokens;
  const total = t ? t.input + t.output + t.cache_read + t.cache_write : 0;
  const shaky = !!s.success && s.success.n < 20;
  return (
    <div className="fr-isl-stats">
      <div><span>Turns</span><b>{s.turns}</b><small>{note}</small></div>
      <div className={s.success && s.success.value < 0.9 ? "s-warning" : undefined} title={s.success ? rateTitle(s.success, "turns ended well") : undefined}>
        <span>Succeeded</span><b>{s.success ? pct(s.success.value) : "—"}</b>
        <small>{!s.success ? "no turn ended yet" : shaky ? `${pct(s.success.low)}–${pct(s.success.high)} likely` : failed ? `${failed} failed` : "none failed"}</small>
      </div>
      <div><span>Usual turn</span><b>{s.turn_ms ? span(s.turn_ms.p50) : "—"}</b><small>{s.turn_ms ? ninety(s.turn_ms) : "no time measured"}</small></div>
      <div><span>First word</span><b>{s.ttft_ms ? span(s.ttft_ms.p50) : "—"}</b><small>{s.ttft_ms ? ninety(s.ttft_ms) : "from new turns"}</small></div>
      <div className={s.tool_failure && s.tool_failure.value >= 0.1 ? "s-warning" : undefined} title={s.tool_failure ? rateTitle(s.tool_failure, "tool calls failed") : undefined}>
        <span>Tools a turn</span><b>{s.tools_per_turn != null ? s.tools_per_turn.toFixed(s.tools_per_turn < 10 ? 1 : 0) : "—"}</b>
        <small>{s.tool_failure ? `${pct(s.tool_failure.value)} of ${kfmt(s.tool_calls)} failed` : "none called"}</small>
      </div>
      <div><span>From cache</span><b>{s.cache_hit != null ? pct(s.cache_hit) : "—"}</b><small>{total ? `${kfmt(total)} tokens` : "no tokens counted"}</small></div>
    </div>
  );
}

/** Where its time went: the model thinking and writing, its tools, and waiting on you. A bar, and its key. */
function TimeSplit({ s }: { s: Summary }) {
  const all = s.active_ms + s.wait_ms;
  if (all < 1000) return null;
  const tools = s.tool_share != null ? Math.round(s.active_ms * s.tool_share) : 0;
  const parts: [string, string, number][] = [
    ["k-model", s.tool_share != null ? "Thinking and writing" : "At work", s.active_ms - tools],
    ["k-tools", "In tools", tools],
    ["k-wait", "Waiting on you", s.wait_ms],
  ].filter((x): x is [string, string, number] => (x[2] as number) > 0);
  return (
    <div className="fr-isl-split">
      <div className="fr-isl-label">Where the time went<em>{stretch(all)}</em></div>
      <i className="fr-isl-split-bar">{parts.map(([k, , ms]) => <b key={k} className={k} style={{ width: `${(ms / all) * 100}%` }} />)}</i>
      <div className="fr-isl-split-key">{parts.map(([k, label, ms]) => <span key={k}><i className={k} />{label}<em>{stretch(ms)}</em></span>)}</div>
    </div>
  );
}

/** How its turns ended, and the rest worth knowing in one line. */
function Ends({ s }: { s: Summary }) {
  const o = s.outcomes;
  const facts: [string, boolean][] = [
    [o.error ? plural(o.error, "error") : "", true],
    [o.timeout ? `${o.timeout} timed out` : "", true],
    [o.stopped ? `${o.stopped} stopped by you` : "", false],
    [s.output_tps ? `writes ${Math.round(s.output_tps)} tokens/s` : "", false],
    [s.retries ? plural(s.retries, "retry", "retries") : "", false],
    [s.denied ? `${s.denied} denied` : "", false],
    // turns rebuilt from messages know less (no first word, no tools); say so once some were timed as they ran
    [s.measured && s.measured < s.turns ? `${s.measured} of ${s.turns} timed as they ran` : "", false],
  ];
  const shown = facts.filter(([t]) => t);
  return shown.length ? <div className="fr-isl-facts">{shown.map(([t, bad]) => <span key={t} className={bad ? "is-bad" : undefined}>{t}</span>)}</div> : null;
}

/** A group of turns (the fleet, an agent, a model) over the window. */
export function PerfDetail({ icon, title, chip, s, note }: { icon: ReactNode; title: string; chip: string; s: Summary; note: string }) {
  return (
    <>
      <div className="fr-isl-dh">{icon}<b>{title}</b><span className="fr-isl-state">{chip}</span></div>
      {s.turns ? (
        <>
          <Tiles s={s} note={note} />
          <TimeSplit s={s} />
          <Ends s={s} />
        </>
      ) : <div className="fr-isl-text is-dim">No turn ended in this window. Pick a longer one.</div>}
    </>
  );
}

/** Where a running turn has got, against a mark at its usual time: orange past nine turns in ten, or when quiet. */
function PaceBar({ active, quiet, pace }: { active: number; quiet: number; pace: Pace | null }) {
  const warn = quiet >= QUIET_MS || (!!pace && active > pace.long_ms);
  const scale = Math.max(pace ? Math.max(pace.long_ms * 1.15, pace.usual_ms * 1.5) : 0, active, 1);
  return (
    <div className={`fr-isl-pace${warn ? " is-warn" : ""}`}>
      <i><b style={{ width: `${Math.min(100, (active / scale) * 100)}%` }} />{pace && <u style={{ left: `${(pace.usual_ms / scale) * 100}%` }} />}{pace && <u className="is-long" style={{ left: `${(pace.long_ms / scale) * 100}%` }} />}</i>
    </div>
  );
}

/** What a usual time is drawn from: the session's own turns, else its model's, else its agent's, across the fleet. */
const BASIS: Record<Pace["basis"], (n: number, model: string) => string> = {
  session: n => `${n} of its own turns`,
  model: (n, m) => `${n} turns of ${m || "its model"} across the fleet`,
  agent: n => `${n} turns of its agent across the fleet`,
};

/** The turn a session runs now: how far in, against what is usual for it and what that is drawn from. */
export function LiveTurnDetail({ live, pace, readAt, now, model }: { live: LiveTurn; pace: Pace | null; readAt: number; now: number; model: string }) {
  const at = liveNow(live, readAt, now);
  const line = paceLine(at, pace);
  const facts = [
    live.ttft_ms != null ? `first word after ${span(live.ttft_ms)}` : "",
    live.tool_calls ? plural(live.tool_calls, "tool call") : "",
    live.tool_errors ? `${live.tool_errors} failed` : "",
    live.retries ? plural(live.retries, "retry", "retries") : "",
    live.wait_ms > 0 ? `${span(live.wait_ms + (live.waiting ? Math.max(0, now - readAt) : 0))} waiting on you` : "",
  ].filter(Boolean);
  return (
    <div className={`fr-isl-livepace${line.warn ? " is-warn" : ""}`}>
      <div className="fr-isl-label">This turn<em>{live.waiting ? "waiting on you" : live.in_tool ? "in a tool" : "at work"}</em></div>
      <PaceBar active={at.active} quiet={at.quiet} pace={pace} />
      <div className="fr-isl-text">{line.text}</div>
      {pace && <div className="fr-isl-text is-dim">Usually {span(pace.usual_ms)}, 9 in 10 under {span(pace.long_ms)}: from {BASIS[pace.basis](pace.n, model)}.</div>}
      {facts.length > 0 && <div className="fr-isl-facts">{facts.map(f => <span key={f} className={f.endsWith("failed") ? "is-bad" : undefined}>{f}</span>)}</div>}
    </div>
  );
}

/** One session's figures, every turn it has had, under an agent's details. */
export function SessionPerf({ m }: { m: SessionMetrics | undefined }) {
  if (!m || !m.summary.turns) return null;
  const s = m.summary;
  const facts = [
    s.success ? `${pct(s.success.value)} succeeded` : "",
    s.turn_ms ? `usually ${span(s.turn_ms.p50)}` : "",
    s.ttft_ms ? `first word ${span(s.ttft_ms.p50)}` : "",
    s.output_tps ? `${Math.round(s.output_tps)} tokens/s` : "",
    s.cache_hit != null ? `${pct(s.cache_hit)} from cache` : "",
    s.tool_failure && s.tool_errors ? `${s.tool_errors} of ${s.tool_calls} tools failed` : "",
  ].filter(Boolean);
  const failed = s.outcomes.error + s.outcomes.timeout;
  return (
    <div className="fr-isl-perf">
      <div className="fr-isl-label">How it performs<em>{plural(s.turns, "turn")}</em>{failed > 0 && <em className="is-bad">{failed} failed</em>}</div>
      <div className="fr-isl-facts">{facts.map(f => <span key={f} className={f.endsWith("failed") ? "is-bad" : undefined}>{f}</span>)}</div>
    </div>
  );
}
