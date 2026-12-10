/**
 * The "Reading" and "Focused" chat styles fold each agent turn's work (its
 * tool calls and the prose between them) into one "Worked for 42s" line or
 * card, and show the turn's final answer below it. "Clean" renders every
 * step inline, as before.
 */
import { memo, useEffect, useMemo, useRef, useState } from "react";
import { ChevronDown, type LucideIcon } from "lucide-react";
import { revealInChat } from "@/lib/reveal-in-chat";
import { MessageContent } from "../message-content";
import { AssistantMessage } from "./assistant-message";
import { MessageStatsRow } from "./stats-row";
import type { ChatMessage } from "@/types/chat";
import { stripDispatch } from "./directive-text";
import { stepIcon, stepIconEl, summarizeTools } from "./tool-rows";
import { fmtDuration } from "./tool-format";

const COMPACT_SUMMARY_MARKER = "[fleet:compact-summary]";

type ToolLike = { tool_id?: string; tool_name?: string; name?: string; tool_kind?: string; input?: Record<string, unknown> };

export type TurnItem =
  | { kind: "msg"; message: ChatMessage }
  | {
      kind: "turn";
      key: string;
      /** Messages (or the head of the answer's message, up to `to`) inside the fold. */
      work: { message: ChatMessage; to?: number }[];
      /** The final answer: its message, from its last text block on. */
      answer?: { message: ChatMessage; from: number };
      /** Tool-only messages that came after the answer. */
      after: ChatMessage[];
      tools: ToolLike[];
      errors: number;
      durationMs?: number;
      /** The reasoning of the folded steps: shown on the answer's Thought
       *  control, since the steps themselves render without it. */
      thinking: { text: string; durationMs?: number }[];
    };

function isCompactSummary(m: ChatMessage): boolean {
  const t = m.content.find((b) => b.type === "text") as { text?: string } | undefined;
  return (t?.text ?? "").trimStart().startsWith(COMPACT_SUMMARY_MARKER);
}

/** A user row that holds only tool results: a mirrored CLI transcript keeps
 *  each result in its own user entry. Its results are already on their calls
 *  (lib/tool-results.ts) and the row shows nothing, so it is part of the
 *  agent's turn, not a turn boundary. */
function onlyToolResults(m: ChatMessage): boolean {
  return m.role === "user" && m.content.length > 0 && m.content.every((b) => b.type === "tool_result");
}

/** The reasoning bursts with text in `messages`, in order. */
export function turnThinking(messages: ChatMessage[]): { text: string; durationMs?: number }[] {
  const out: { text: string; durationMs?: number }[] = [];
  for (const m of messages) {
    for (const b of m.content) {
      if (b.type !== "thinking") continue;
      const t = b as { text?: string; duration_ms?: number };
      if (typeof t.text === "string" && t.text.trim()) out.push({ text: t.text, durationMs: t.duration_ms });
    }
  }
  return out;
}

function hasAnswerText(b: ChatMessage["content"][number]): boolean {
  return b.type === "text" && !!stripDispatch((b as { text: string }).text).trim();
}

/** Group the transcript into plain messages and folded agent turns. A turn
 *  is a run of consecutive assistant messages; it folds only when it used a
 *  tool before its final text. */
/** Whether a chat folds each agent turn's steps into one "Worked for…" row:
 *  Reading and Focused do, in the Normal view only. Thinking shows every
 *  reasoning burst (which would sit hidden inside the fold), Verbose opens
 *  everything and Summary drops the steps, so none of them fold. */
export function foldsTurns(chatStyle: string, transcriptView: string): boolean {
  return chatStyle !== "clean" && transcriptView === "normal";
}

export function groupTurns(messages: ChatMessage[]): TurnItem[] {
  const out: TurnItem[] = [];
  let i = 0;
  while (i < messages.length) {
    const m = messages[i]!;
    if (m.role !== "assistant" || isCompactSummary(m)) {
      out.push({ kind: "msg", message: m });
      i++;
      continue;
    }
    let j = i;
    while (
      j < messages.length
      && ((messages[j]!.role === "assistant" && !isCompactSummary(messages[j]!)) || onlyToolResults(messages[j]!))
    ) j++;
    const run = messages.slice(i, j).filter((r) => r.role === "assistant");

    // The answer is the turn's last non-empty text block.
    let am = -1;
    let ab = -1;
    for (let k = run.length - 1; k >= 0 && am < 0; k--) {
      const c = run[k]!.content;
      for (let b = c.length - 1; b >= 0; b--) {
        if (hasAnswerText(c[b]!)) { am = k; ab = b; break; }
      }
    }

    const tools: ToolLike[] = [];
    const failed = new Set<string>();
    const workEnd = am < 0 ? run.length : am + 1;
    for (let k = 0; k < workEnd; k++) {
      const c = run[k]!.content;
      const stop = k === am ? ab : c.length;
      for (let b = 0; b < stop; b++) {
        const bl = c[b]!;
        if (bl.type === "tool_use") tools.push(bl as ToolLike);
        else if (bl.type === "tool_result") {
          const r = bl as { tool_id?: string; is_error?: boolean };
          if (r.is_error && r.tool_id) failed.add(r.tool_id);
        }
      }
    }
    const errors = tools.filter((t) => t.tool_id && failed.has(t.tool_id)).length;

    if (tools.length === 0) {
      for (const r of run) out.push({ kind: "msg", message: r });
      i = j;
      continue;
    }

    const work: { message: ChatMessage; to?: number }[] = run
      .slice(0, am < 0 ? run.length : am)
      .map((message) => ({ message }));
    if (am >= 0 && ab > 0) work.push({ message: run[am]!, to: ab });

    // Time: the turn's own durations, else the gap since the user's message.
    let durationMs = run.reduce((n, r) => n + (r.duration_ms ?? 0), 0) || undefined;
    if (!durationMs) {
      const prev = messages[i - 1];
      const last = run[run.length - 1]!;
      if (prev?.role === "user") {
        const d = Date.parse(last.timestamp) - Date.parse(prev.timestamp);
        if (Number.isFinite(d) && d > 0 && d < 6 * 3600_000) durationMs = d;
      }
    }

    out.push({
      kind: "turn",
      key: `turn-${run[0]!.id}`,
      work,
      answer: am >= 0 ? { message: run[am]!, from: ab } : undefined,
      after: am >= 0 ? run.slice(am + 1) : [],
      tools,
      errors,
      durationMs,
      // the answer's own message shows its reasoning already
      thinking: turnThinking(work.filter((w) => w.to === undefined).map((w) => w.message)),
    });
    i = j;
  }
  return out;
}

/** One folded agent turn: its answer, with a "Worked for…" chip on the
 *  answer's footer row that opens the steps underneath. A turn that never
 *  wrote an answer (stopped, or still going in a mirrored CLI session)
 *  shows the chip on its own. */
export const TurnView = memo(function TurnView({ item }: { item: Extract<TurnItem, { kind: "turn" }> }) {
  const [open, setOpen] = useState(false);
  const panelRef = useRef<HTMLDivElement>(null);
  // Opened: the chat follows the steps down as they unfold.
  useEffect(() => { if (open) revealInChat(panelRef.current); }, [open]);
  const steps = item.tools.length;
  // The kinds of work the turn did, as a stack of icons: one per kind, in
  // the order they first ran, at most four.
  const kinds = useMemo(() => {
    const seen = new Map<LucideIcon, number>();
    for (const t of item.tools) {
      const Icon = stepIcon(t.tool_name || t.name || "", t.tool_kind, t.input || {});
      seen.set(Icon, (seen.get(Icon) ?? 0) + 1);
    }
    return [...seen.keys()];
  }, [item.tools]);
  const shownKinds = kinds.slice(0, 4);
  const time = item.durationMs ? fmtDuration(item.durationMs) : null;
  const chip = (
    <button
      type="button"
      className={`turn-chip${open ? " is-open" : ""}${item.errors > 0 ? " has-err" : ""}`}
      onClick={() => setOpen((o) => !o)}
      aria-expanded={open}
      title={summarizeTools(item.tools)}
    >
      <span className="turn-chip__stack" aria-hidden>
        {shownKinds.map((Icon, i) => (
          <span key={i} className="turn-chip__tile">{stepIconEl(Icon, 12)}</span>
        ))}
        {kinds.length > shownKinds.length && <span className="turn-chip__tile is-more">+{kinds.length - shownKinds.length}</span>}
      </span>
      <span className="turn-chip__label">{time ? <>Worked for <b>{time}</b></> : "Worked"}</span>
      <span className="turn-chip__detail">{steps} {steps === 1 ? "step" : "steps"}</span>
      {item.errors > 0 && <span className="turn-chip__err">{item.errors} failed</span>}
      <ChevronDown className="turn-chip__chev" size={13} strokeWidth={2} />
    </button>
  );
  const panel = open ? (
    <div ref={panelRef} className="turn-panel">
      {item.work.map((w) => (
        <div key={`${w.message.id}-${w.to ?? "all"}`}>
          <MessageContent message={w.message} range={w.to !== undefined ? { to: w.to } : undefined} slim />
        </div>
      ))}
    </div>
  ) : null;

  return (
    <>
      {item.answer ? (
        <AssistantMessage message={item.answer.message} range={{ from: item.answer.from }} foldChip={chip} foldPanel={panel}
          turnThinking={item.thinking} />
      ) : item.thinking.length > 0 ? (
        <div className="turn-alone msg-in">
          <MessageStatsRow message={item.work[item.work.length - 1]!.message} hovered={false} toolOnly thinkingBursts={item.thinking} lead={chip} below={panel} />
        </div>
      ) : (
        <div className="turn-alone msg-in">{chip}{panel}</div>
      )}
      {item.after.map((m) => <MessageContent key={m.id} message={m} />)}
    </>
  );
});
