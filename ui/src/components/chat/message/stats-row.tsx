/**
 * The row under an assistant message: model, tokens, cost, time, thoughts,
 * and the copy, bookmark and retry actions.
 */
import React from "react";
import type { ChatMessage } from "@/types/chat";
import { LogoMark } from "@/components/brand/logo-mark";
import { ChevronRight, Copy, Check, Bookmark, BookmarkCheck, Clock, ArrowUp, Database } from "lucide-react";
import { createSessionMemory } from "@/lib/api";
import { useState, useCallback, useRef } from "react";
import { useAppStore } from "@/stores/app-store";
import { useSessionCapabilities } from "@/lib/session-backends";
import { usePaneSessionId } from "../pane-session-context";
import { stripDispatch } from "./directive-text";
import { fmtDuration, fmtTokens } from "./tool-format";

/* ── Message stats + copy row ── */
export function MessageStatsRow({ message, hovered, toolOnly = false, thinkingBursts = [], forceThoughtsOpen = false, lead, below }: {
  message: ChatMessage; hovered: boolean; toolOnly?: boolean;
  thinkingBursts?: Array<{ text: string; durationMs?: number }>; forceThoughtsOpen?: boolean;
  /** Shown first on the row at full strength: a folded turn's "Worked for…"
   *  chip, which then carries the time in place of the clock. */
  lead?: React.ReactNode;
  /** Shown under the row: the folded turn's steps when its chip is open. */
  below?: React.ReactNode;
}) {
  const { usage, cost_usd, duration_ms } = message;
  const [copied, setCopied] = useState(false);
  const [saved, setSaved] = useState(false);
  const [saving, setSaving] = useState(false);
  // The Fleetify mark doubles as the thoughts toggle: click it to reveal the
  // model's reasoning bursts inline below the stats row. Recedes to a static
  // signature when the message has no thinking.
  const [thoughtsOpen, setThoughtsOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  // Toggle the reasoning panel WITHOUT moving the viewport. Expanding/
  // collapsing changes the message height, and Lenis (smooth scroll) +
  // browser scroll-anchoring otherwise drift the page. We pin the chat
  // scroll container's scrollTop for a few frames across the open/close so
  // the clicked row stays exactly where it is.
  const toggleThoughts = useCallback(() => {
    const sc = rootRef.current?.closest("[data-chat-scroll]") as HTMLElement | null;
    if (!sc) { setThoughtsOpen(v => !v); return; }
    const pinned = sc.scrollTop;
    const startedAt = Date.now();
    const hold = () => {
      sc.scrollTop = pinned;
      if (Date.now() - startedAt < 360) requestAnimationFrame(hold);
    };
    setThoughtsOpen(v => !v);
    requestAnimationFrame(hold);
  }, []);
  // Per-field selectors so the stats row doesn't re-render on every
  // notification / draft / pane-focus change. With one stats row per
  // assistant message and dozens of messages on screen, this was
  // multiplying every app-store mutation by N.
  const activeSessionId = useAppStore(s => s.activeSessionId);
  const staffSessionId = useAppStore(s => s.staffSessionId);
  // The session this message is shown in. One whose capabilities leave out
  // memory (a session of another backend) offers no "Save to memory".
  const shownSessionId = usePaneSessionId();
  const memoryAllowed = useSessionCapabilities(shownSessionId || staffSessionId).memory;

  const fullText = message.content
    .filter((b): b is { type: "text"; text: string } => b.type === "text")
    .map(b => stripDispatch(b.text)).join("\n\n");

  const copy = useCallback(() => {
    navigator.clipboard.writeText(fullText).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    });
  }, [fullText]);

  // One-click "save this message to long-term memory". Auto-extracts a
  // title from the first non-empty line (truncated to ~80 chars), saves
  // the full body as content with kind="note". User can refine title /
  // change kind from the right-sidebar Memory section.
  const saveToMemory = useCallback(async () => {
    const sid = activeSessionId || staffSessionId;
    if (!sid || !fullText.trim() || saving) return;
    // Heuristic title — first non-empty line, strip markdown chrome.
    const firstLine = fullText
      .split("\n")
      .map(l => l.trim())
      .find(l => l.length > 0) ?? "Saved message";
    const cleanTitle = firstLine
      .replace(/^#+\s*/, "")          // markdown headers
      .replace(/^[-*•]\s*/, "")       // list bullets
      .replace(/^\*\*(.+?)\*\*$/, "$1") // bold-only
      .slice(0, 120) || "Saved message";
    setSaving(true);
    try {
      await createSessionMemory(sid, {
        title: cleanTitle,
        content: fullText,
        kind: "note",
      });
      setSaved(true);
      setTimeout(() => setSaved(false), 2400);
    } catch (err) {
      console.error("Save to memory failed:", err);
    } finally {
      setSaving(false);
    }
  }, [activeSessionId, staffSessionId, fullText, saving]);

  const outputTok = usage?.output_tokens ?? 0;
  const cacheTok  = usage?.cache_read_tokens ?? 0;

  // Cost is intentionally NOT surfaced in the per-message footer.
  void cost_usd;

  const hasThoughts = thinkingBursts.length > 0;
  const thoughtMs = thinkingBursts.reduce((a, b) => a + (b.durationMs ?? 0), 0);
  const open = thoughtsOpen || forceThoughtsOpen;

  // Structured meta segments rendered as discrete tokens (icon-led) rather
  // than one mono string — easier to scan: ⏱ time · ↑ tokens · ⛁ cached.
  const segs: Array<{ icon: React.ReactNode; text: string }> = [];
  if (duration_ms != null && duration_ms > 0 && !lead) {
    segs.push({ icon: <Clock size={10} strokeWidth={1.9} />, text: fmtDuration(duration_ms) });
  }
  if (outputTok > 0) {
    segs.push({ icon: <ArrowUp size={10} strokeWidth={2} />, text: `${fmtTokens(outputTok)} tok` });
  }
  if (cacheTok > 0) {
    segs.push({ icon: <Database size={10} strokeWidth={1.8} />, text: `${fmtTokens(cacheTok)} cached` });
  }

  // The figures (time, tokens, cache) no longer sit under every reply: the
  // composer says them once, briefly, when the turn ends. They stay in the
  // row's tooltip for anyone who looks.
  const metaTitle = segs.map((x) => x.text).join(" · ");
  const hasMeta = false;
  const showRow = hasMeta || hasThoughts || !toolOnly || !!lead;
  if (!showRow) return null;

  return (
    <div ref={rootRef} title={metaTitle || undefined} style={{ marginTop: lead ? 10 : 6 }}>
    <div style={{ display: "flex", alignItems: "center", gap: 10, minHeight: 22 }}>
    {lead}
    <div style={{
      flex: 1, minWidth: 0,
      display: "flex", alignItems: "center", gap: 9,
      minHeight: 22,
      opacity: (hasMeta || hasThoughts || hovered) ? (hovered ? 1 : 0.5) : 0,
      transition: "opacity 0.2s",
    }}>
      {/* Fleetify mark — ALWAYS present at the foot of an assistant message.
          When the message has reasoning, it's a button: click to reveal the
          thoughts inline below. A subtle "Thought {time}" label sits beside
          it so the affordance is discoverable; otherwise it's a quiet static
          signature. */}
      {hasThoughts ? (
        <button
          type="button"
          onClick={toggleThoughts}
          title={open ? "Hide reasoning" : "Show reasoning"}
          style={{
            display: "inline-flex", alignItems: "center", gap: 6,
            padding: "2px 6px 2px 2px", marginLeft: -2,
            background: open ? "rgba(var(--fg-rgb),0.06)" : "none",
            border: "none", outline: "none", cursor: "pointer", borderRadius: 5,
            color: open ? "var(--c-med)" : "var(--c-dim)",
            transition: "background 0.12s, color 0.12s",
            flexShrink: 0,
          }}
          onMouseEnter={e => { e.currentTarget.style.background = "rgba(var(--fg-rgb),0.06)"; e.currentTarget.style.color = "var(--c-med)"; }}
          onMouseLeave={e => { if (!open) { e.currentTarget.style.background = "none"; e.currentTarget.style.color = "var(--c-dim)"; } }}
        >
          <LogoMark size={12} glow={open} style={{ flexShrink: 0, color: open ? "var(--c-high)" : "var(--c-med)" }} />
          <span style={{ fontSize: 11, fontFamily: "var(--font-sans)", fontWeight: 500 }}>
            Thought{thoughtMs > 0 ? ` ${fmtDuration(thoughtMs)}` : ""}
          </span>
          <ChevronRight size={10} strokeWidth={2} style={{
            color: "var(--c-ghost)", flexShrink: 0,
            transform: open ? "rotate(90deg)" : "none", transition: "transform 0.15s",
          }} />
        </button>
      ) : hasMeta ? (
        <LogoMark size={11} ariaLabel="Fleetify" style={{ color: "var(--c-dim)", opacity: 0.6, flexShrink: 0 }} />
      ) : null}

      {/* Meta segments — icon-led, evenly spaced. */}
      {hasMeta && (
        <div style={{ display: "inline-flex", alignItems: "center", gap: 10 }}>
          {segs.map((s, i) => (
            <span key={i} style={{
              display: "inline-flex", alignItems: "center", gap: 4,
              fontSize: 11, color: "var(--c-dim)",
              fontFamily: "var(--font-mono)", letterSpacing: "-0.01em",
            }}>
              <span style={{ display: "inline-flex", opacity: 0.7 }}>{s.icon}</span>
              {s.text}
            </span>
          ))}
        </div>
      )}

      {/* Action cluster — Save to memory + Copy. Both fade in on hover so
          they don't compete with the cost/token meta line at rest. */}
      <div style={{ marginLeft: "auto", display: "flex", alignItems: "center", gap: 2 }}>
        {/* Save to memory — only when there's text body to save */}
        {fullText.trim() && memoryAllowed && (
          <button
            onClick={saveToMemory}
            disabled={saving}
            title={saved ? "Saved to memory" : "Save to memory"}
            style={{
              width: 22, height: 22,
              display: "flex", alignItems: "center", justifyContent: "center",
              borderRadius: 5, background: "none", border: "none", cursor: "pointer",
              color: saved ? "var(--c-high)" : "var(--c-dim)",
              opacity: hovered || saved ? 1 : 0,
              transition: "opacity 0.15s, color 0.1s, background 0.1s",
              pointerEvents: hovered ? "auto" : "none",
            }}
            onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf2)"; e.currentTarget.style.color = "var(--c-high)"; }}
            onMouseLeave={e => { e.currentTarget.style.background = "none"; e.currentTarget.style.color = saved ? "var(--c-high)" : "var(--c-dim)"; }}
          >
            {saved
              ? <BookmarkCheck size={12} strokeWidth={2} />
              : <Bookmark size={12} strokeWidth={1.75} />}
          </button>
        )}

        {/* Copy */}
        <button
          onClick={copy}
          title="Copy"
          style={{
            width: 22, height: 22,
            display: "flex", alignItems: "center", justifyContent: "center",
            borderRadius: 5, background: "none", border: "none", cursor: "pointer",
            color: copied ? "var(--c-high)" : "var(--c-dim)",
            opacity: hovered ? 1 : 0,
            transition: "opacity 0.15s, color 0.1s",
            pointerEvents: hovered ? "auto" : "none",
          }}
          onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf2)"; e.currentTarget.style.color = "var(--c-high)"; }}
          onMouseLeave={e => { e.currentTarget.style.background = "none"; e.currentTarget.style.color = copied ? "var(--c-high)" : "var(--c-dim)"; }}
        >
          {copied ? <Check size={12} strokeWidth={2} /> : <Copy size={12} strokeWidth={1.75} />}
        </button>
      </div>
    </div>
    </div>

      {/* Reasoning panel — revealed when the Fleetify mark is clicked. Each
          burst is rendered as a quiet italic block with a left rail, the
          same treatment the old inline ThoughtsChip used. */}
      {hasThoughts && (
        <div style={{
          display: "grid",
          gridTemplateRows: open ? "1fr" : "0fr",
          transition: "grid-template-rows 0.2s ease",
        }}>
          <div style={{ overflow: "hidden" }}>
            <div style={{
              marginTop: 7, marginLeft: 2,
              paddingLeft: 11,
              borderLeft: "2px solid var(--c-brd)",
            }}>
              {thinkingBursts.map((b, i) => (
                <p key={i} style={{
                  fontSize: 12.5, color: "var(--c-dim)",
                  lineHeight: 1.65, margin: i === 0 ? 0 : "8px 0 0",
                  whiteSpace: "pre-wrap", fontStyle: "italic",
                }}>
                  {b.text}
                </p>
              ))}
            </div>
          </div>
        </div>
      )}
      {below}
    </div>
  );
}
