/** A closed card's face on Fleet's map, and how much of it the card has room for at the camera's zoom.
 *
 *  The card is drawn at one size on the map (CARD_H in fleet-roots), so the map never moves as the camera zooms.
 *  Its text is drawn at a size that reads about the same on screen at any zoom (`--fr-face-fs`, set by the map), so
 *  the closer the camera, the more lines of that text the card holds. The face is laid out for exactly that room:
 *  the title always at the top, the model and branch always at the foot, and between them what the agent is doing,
 *  then as much as fits, most telling first — its plan, its steps, what it was asked, its latest steps beside the
 *  files it changed — so the card is full at every zoom and nothing is ever cut in half. Zooming in only adds;
 *  nothing already shown moves to another place.
 *
 *  The detail rows carry no icons: like a details panel (incident.io, Linear), a quiet label column on the left
 *  (Asked, Plan, Steps, and the verbs of the steps: Edited, Ran, Read) and the values beside it, aligned. The plan
 *  is a row of segments, one per step of it (as Replit draws a pipeline); the steps are a strip of ticks, one per
 *  tool call, in order (as Browserbase draws a run): edits in the diff's green, failures in red, the rest grey.
 *
 *  How the session performs (services/metrics) takes rows of its own in the same voice. Pace, while it works: a
 *  track to the point its turn has reached, against a mark at its usual turn time, orange past nine turns in ten
 *  or after minutes without a word. Turns: a bar per finished turn, as tall as it was long, failures in red. Tokens
 *  and Speed: what it read and wrote, how much came from the cache, how soon it answers and how fast it writes.
 *
 *  Pure: no store, no app module, so it can be drawn and measured on its own. */
import { createContext, useContext } from "react";
import { CircleCheckBig, CircleHelp, CircleX, LoaderCircle, type LucideIcon } from "lucide-react";
import type { NodeState } from "./roots-layout";

export const kfmt = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1000 ? `${Math.round(n / 1000)}k` : String(n));

/** What the face takes, in units of its text size (globals.css, `.fr-face` and `.fr-fx`): the title row, the gap
 *  and one line of what it is doing, the least gap above the foot and the foot; the least gap before the detail
 *  rows; a detail row; a further line of what it is doing. */
const FACE_BASE = 1.3 + 0.12 + 1.118 + 0.3 + 1.053, FACE_GAP = 0.25, FACE_ROW = 1.12, FACE_LINE = 1.118;

/** What a closed card holds beyond its three rows: `u` units with detail rows under them (a detail row or a
 *  further line of what it is doing each), or `m` further lines of what it is doing alone. */
export interface FaceRoom { u: number; m: number }
/** The room of a closed card whose face is drawn at `fs` px in `room` px of height. */
export function faceRoom(fs: number, room: number): FaceRoom {
  const free = room / fs - FACE_BASE;
  return { u: Math.max(0, Math.floor((free - FACE_GAP) / FACE_ROW + 1e-6)), m: Math.max(0, Math.floor(free / FACE_LINE + 1e-6)) };
}
const NONE: FaceRoom = { u: 0, m: 0 };
/** The room every closed card on the map has at the camera's zoom (fleet-roots provides it). */
export const FaceCtx = createContext<FaceRoom>(NONE);

/** One tool call, as a tick of the steps strip. */
export interface Tick { kind: "edit" | "run" | "read"; err?: boolean; live?: boolean }
/** One finished step, as a row: its verb in the label column, what it worked on, how long ago. */
export interface StepRow { key: string; verb: string; target: string; time?: string; err?: boolean }
/** One changed file, as a row: its name and the lines it gained and lost. */
export interface FileRow { key: string; name: string; add: number; del: number }
export interface PlanStep { content: string; status: string; activeForm?: string }

/** How the session performs, for its card. Times are ms of the agent at work (waiting on the user left out). */
export interface FacePerf {
  /** its latest finished turns, oldest first, and how each ended (`ok`, `error`, `stopped`, `timeout`) */
  recent: { ms: number | null; outcome: string | null }[];
  /** how many turns it has finished in all */
  turns: number;
  /** its median turn */
  usual?: number;
  /** turns that failed or ran out of time */
  failed: number;
  /** its turn running now: how far it has got, what is usual for it (its median and 90th percentile, when there
   *  are turns enough to say), and how long since its last word */
  pace?: { active: number; usual?: number; long?: number; quiet: number };
  /** what it read and wrote, and the spend beside it (only where it is paid per use) */
  tokens?: { text: string; n?: string };
  /** how soon it answers and how fast it writes */
  speed?: string;
}

/** After this long without a word, out of a tool and not waiting on the user, a working agent may be stuck. */
export const QUIET_MS = 120_000;

export interface FaceProps {
  state: NodeState;
  title: string;
  /** on the right of the title: how long it has run while it works, or how long ago it last moved */
  time: string;
  /** under the title: what it needs, what broke, what it is doing, what it came back with */
  doing: string | null;
  /** the quiet line at the foot: model (or the agent, when the model is unknown), branch */
  facts: string[];
  /** what it changed in all: files (in its tooltip), lines added and lines removed */
  diff?: { files: number; add: number; del: number };
  /** what it was asked, when its title does not already say so */
  asked?: string;
  plan?: PlanStep[];
  /** every tool call, oldest first, and how many there were in all */
  ticks?: Tick[];
  steps?: StepRow[];
  files?: FileRow[];
  perf?: FacePerf;
  /** the servers the agent works on: the one it runs on, or those attached to it */
  servers?: FaceServer[];
  /** the room the card has; the map's (FaceCtx) when not given. An open card has none: it shows it all below. */
  room?: FaceRoom;
}

/** A server at the foot: its name, its connection's state (the status pill's colours) and its tooltip. */
export interface FaceServer {
  name: string;
  status: "connected" | "testing" | "error" | "needs_setup";
  title: string;
}

const ICON_OF: Record<NodeState, LucideIcon> = { working: LoaderCircle, needs: CircleHelp, failed: CircleX, done: CircleCheckBig };

/** How wide the face is, in units of its text size, when it holds `u` units: the card is 374px of text across and
 *  `room / fs` tall, so the two grow together (u = 0 is the farthest, narrowest). */
const widthAt = (u: number) => (u ? 18.9 + 4.87 * u : 17);

interface Allot {
  lines: number; asked: boolean; plan: boolean; ticks: boolean; steps: number; files: number; both: boolean;
  pace: boolean; turns: boolean; tokens: boolean; speed: boolean;
}

/** A time, as short as it reads: 4.2s, 42s, 4:05, 1h 12m. */
export function span(ms: number): string {
  const s = Math.max(0, ms) / 1000;
  if (s < 10) return `${s.toFixed(1)}s`;
  if (s < 60) return `${Math.round(s)}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, "0")}m`;
}

/** Whether a working card has a pace to show: what is usual for it, or a silence worth saying. */
const hasPace = (p: FaceProps) => p.state === "working" && !!p.perf?.pace && (p.perf.pace.usual != null || p.perf.pace.quiet >= QUIET_MS);

/** What the face shows in its room, most telling first: a second line for a question, a failure or a result,
 *  the plan, a working agent's pace, the steps strip, the strip of its turns, what it was asked, a second line for
 *  what a working agent is doing, its tokens and its speed, then the latest steps and the files it changed (side by
 *  side once the card is wide enough), and what is left to the message, up to the lines it needs. */
function allot(p: FaceProps, { u, m }: FaceRoom): Allot {
  const a: Allot = { lines: 1, asked: false, plan: false, ticks: false, steps: 0, files: 0, both: false, pace: false, turns: false, tokens: false, speed: false };
  let left = u;
  const take = () => (left > 0 ? (left--, true) : false);
  const W = widthAt(u);
  // a message line holds about this many characters (the face less its icon column, at .86 of the text size)
  const need = p.doing ? Math.min(4, Math.ceil(p.doing.length / Math.max(8, (W - 2.2) * 2.2))) : 1;
  // what it asks, what broke and what it came back with are what the card is for; what a working agent is doing
  // is one short line, and its plan says more
  const urgent = p.state !== "working";
  if (urgent && need > 1 && take()) a.lines = 2;
  if (p.plan?.length) a.plan = take();
  if (hasPace(p)) a.pace = take();
  if ((p.ticks?.length ?? 0) > 1) a.ticks = take();
  // one turn is no rhythm yet
  if ((p.perf?.recent.length ?? 0) > 1) a.turns = take();
  if (p.asked) a.asked = take();
  if (!urgent && need > 1 && a.lines < 2 && take()) a.lines = 2;
  if (p.perf?.tokens) a.tokens = take();
  if (p.perf?.speed) a.speed = take();
  const ns = p.steps?.length ?? 0, nf = p.files?.length ?? 0;
  if (left > 0 && ns && nf && W >= 38) {
    a.both = true;
    a.steps = Math.min(ns, left); a.files = Math.min(nf, left);
    left -= Math.max(a.steps, a.files);
  } else if (left > 0) {
    a.steps = Math.min(ns, left); left -= a.steps;
    a.files = Math.min(nf, left); left -= a.files;
  }
  while (left > 0 && a.lines < need) { a.lines++; left--; }
  // with no detail row at all, the message has the whole room, gap included
  if (!a.plan && !a.ticks && !a.asked && !a.steps && !a.files && !a.pace && !a.turns && !a.tokens && !a.speed) a.lines = Math.max(a.lines, Math.min(need, 1 + m));
  return a;
}

function Steps({ rows }: { rows: StepRow[] }) {
  return rows.map(r => (
    <div key={r.key} className={`fr-fx-row${r.err ? " is-err" : ""}`}>
      <span className="fr-fx-k">{r.verb}</span><span className="fr-fx-v">{r.target}</span>{r.time && <span className="fr-fx-n">{r.time}</span>}
    </div>
  ));
}
const pct = (x: number) => `${Math.round(Math.min(1, Math.max(0, x)) * 1000) / 10}%`;

/** A working agent's turn against its usual: the track runs to where the turn has got, the mark stands at its usual
 *  time. Past its 90th percentile, or quiet for minutes, it turns orange. */
function PaceRow({ pace }: { pace: NonNullable<FacePerf["pace"]> }) {
  const { active, usual, long, quiet } = pace;
  const still = quiet >= QUIET_MS;
  const over = long != null && active > long;
  const ratio = usual ? active / usual : 0;
  // Short enough to sit beside the track on a narrow card: "usually 41s" at the end says which time it means.
  const text = still ? `Nothing for ${span(quiet)}` : !usual ? "" : ratio < 1 ? "Within its usual" : ratio < 1.5 ? "Past its usual"
    : `${ratio < 10 ? ratio.toFixed(1) : Math.round(ratio)}× its usual`;
  const scale = Math.max((long ?? usual ?? active) * 1.15, (usual ?? 0) * 1.5, active, 1);
  return (
    <div className={`fr-fx-row${still || over ? " is-warn" : ""}`}>
      <span className="fr-fx-k">Pace</span>
      {usual != null && (
        <span className={`fr-fx-pace${over || still ? " is-over" : ""}`} aria-hidden>
          <b style={{ width: pct(active / scale) }} /><i style={{ left: pct(usual / scale) }} />
        </span>
      )}
      <span className="fr-fx-v">{text}</span>
      {usual != null && <span className="fr-fx-n">usually {span(usual)}</span>}
    </div>
  );
}

/** Its latest turns, a bar each, as tall as it was long (by the square root, so a short one still shows). */
function TurnsRow({ perf }: { perf: FacePerf }) {
  const rs = perf.recent.slice(-16);
  const max = Math.max(1, ...rs.map(r => r.ms ?? 0));
  return (
    <div className="fr-fx-row">
      <span className="fr-fx-k">Turns</span>
      <span className="fr-fx-bars" aria-hidden>
        {rs.map((r, i) => <i key={i} className={`o-${r.outcome ?? "unknown"}`} style={{ height: pct(Math.max(0.2, Math.sqrt((r.ms ?? 0) / max))) }} />)}
      </span>
      <span className="fr-fx-v">{perf.usual != null ? `${perf.turns}, usually ${span(perf.usual)}` : String(perf.turns)}</span>
      {perf.failed > 0 && <span className="fr-fx-n is-bad">{perf.failed} failed</span>}
    </div>
  );
}

function Files({ rows, label }: { rows: FileRow[]; label: boolean }) {
  return rows.map((f, i) => (
    <div key={f.key} className="fr-fx-row">
      {label && <span className="fr-fx-k">{i ? "" : "Files"}</span>}
      <span className="fr-fx-v">{f.name}</span><span className="fr-fx-n fr-fx-d"><b>+{kfmt(f.add)}</b><i>−{kfmt(f.del)}</i></span>
    </div>
  ));
}

export function CardFace(p: FaceProps) {
  const ctx = useContext(FaceCtx);
  const a = allot(p, p.room ?? ctx);
  const Icon = ICON_OF[p.state];
  const plan = p.plan ?? [];
  const done = plan.filter(t => t.status === "completed").length;
  const at = plan.find(t => t.status === "in_progress") ?? plan.find(t => t.status === "pending");
  // the plan's count rides on the foot until the plan has a row of its own
  const facts = plan.length && !a.plan ? [...p.facts, `${done}/${plan.length} steps`] : p.facts;
  const ticks = p.ticks ?? [];
  const steps = (p.steps ?? []).slice(0, a.steps), files = (p.files ?? []).slice(0, a.files);
  return (
    <div className="fr-face">
      <span className={`fr-face-ic s-${p.state}`}><Icon aria-hidden /></span>
      <div className="fr-face-body">
        <div className="fr-face-row"><span className="fr-face-title">{p.title}</span>{p.time && <span className="fr-face-time">{p.time}</span>}</div>
        {p.doing && <div className="fr-face-doing" style={{ WebkitLineClamp: a.lines }} title={p.doing}>{p.doing}</div>}
        {(a.asked || a.plan || a.ticks || a.pace || a.turns || a.tokens || a.speed || steps.length > 0 || files.length > 0) && (
          <div className="fr-fx">
            {a.asked && <div className="fr-fx-row"><span className="fr-fx-k">Asked</span><span className="fr-fx-v">{p.asked}</span></div>}
            {a.plan && (
              <div className="fr-fx-row">
                <span className="fr-fx-k">Plan</span>
                <span className="fr-fx-seg" aria-label={`${done} of ${plan.length} done`}>
                  {plan.length <= 14
                    ? plan.map((t, i) => <i key={i} className={t.status === "completed" ? "is-done" : t === at && t.status === "in_progress" ? "is-now" : ""} />)
                    : <b style={{ width: `${(done / plan.length) * 100}%` }} />}
                </span>
                <span className="fr-fx-v">{!at ? "Every step done" : at.status === "in_progress" && at.activeForm ? at.activeForm : at.content}</span>
                <span className="fr-fx-n">{done}/{plan.length}</span>
              </div>
            )}
            {a.pace && p.perf?.pace && <PaceRow pace={p.perf.pace} />}
            {a.ticks && (
              <div className="fr-fx-row">
                <span className="fr-fx-k">Steps</span>
                <span className="fr-fx-ticks" aria-hidden>
                  {ticks.slice(-40).map((t, i) => <i key={i} className={`k-${t.kind}${t.err ? " is-err" : ""}${t.live ? " is-live" : ""}`} />)}
                </span>
                <span className="fr-fx-n">{ticks.length}</span>
              </div>
            )}
            {a.turns && p.perf && <TurnsRow perf={p.perf} />}
            {a.tokens && p.perf?.tokens && (
              <div className="fr-fx-row"><span className="fr-fx-k">Tokens</span><span className="fr-fx-v">{p.perf.tokens.text}</span>{p.perf.tokens.n && <span className="fr-fx-n">{p.perf.tokens.n}</span>}</div>
            )}
            {a.speed && p.perf?.speed && <div className="fr-fx-row"><span className="fr-fx-k">Speed</span><span className="fr-fx-v">{p.perf.speed}</span></div>}
            {a.both ? (
              <div className="fr-fx-cols"><div><Steps rows={steps} /></div><div><Files rows={files} label={false} /></div></div>
            ) : (
              <><Steps rows={steps} /><Files rows={files} label /></>
            )}
          </div>
        )}
        <div className="fr-face-row fr-face-foot">
          {p.servers?.map((s) => (
            <span key={s.name} className="fr-face-server" data-status={s.status} title={s.title}><i aria-hidden /><span>{s.name}</span></span>
          ))}
          <span className="fr-face-facts">{facts.join(" · ")}</span>
          {p.diff && p.diff.files > 0 && (
            <span className="fr-face-diff" title={`${p.diff.files} file${p.diff.files === 1 ? "" : "s"} changed`}><b>+{kfmt(p.diff.add)}</b><i>−{kfmt(p.diff.del)}</i></span>
          )}
        </div>
      </div>
    </div>
  );
}
