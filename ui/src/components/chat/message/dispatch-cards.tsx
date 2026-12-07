/**
 * Cards for Fleet's dispatches in the transcript: pending, and an agent's
 * report back.
 */
import React from "react";
import { FolderOpen } from "lucide-react";
import { useState, useCallback } from "react";
import { useChatStore } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import { folderName } from "@/lib/utils";
import { AgentRow, useAgentTool } from "./agent-avatar";

/* ── Dispatch permission card ─────────────────────────────────────
   Permission state lives entirely in the right sidebar:
   - Pending  → PendingPermissionsQueue at the top of the Pulse panel
   - Resolved → Live Pulse event stream (audit trail)

   Chat NEVER renders these cards. Earlier we tried a "fallback when right
   panel is closed" mode but the user's feedback was that long sessions
   pile up dozens of `Allowed · WebSearch · agent` rows in chat history,
   which is pure noise. The right sidebar is the single source of truth.
   We keep the component as a typed no-op so DispatchPermissionBlock
   message lookups don't crash. */
export function DispatchPermissionCard(_props: { block: import("@/types/chat").DispatchPermissionBlock }): React.JSX.Element | null {
  void _props;
  return null;
}

/* ── Dispatch pending — frameless inline indicator + live preview ── */
export function DispatchPendingCard({ block }: { block: import("@/types/chat").DispatchPendingBlock }) {
  // Subscribe to the live preview buffer for this dispatch. The backend
  // mirrors the target agent's text/thinking deltas + last tool name to
  // the staff WS while the dispatch is in flight; we render a tail
  // (last ~280 chars of text, or current tool/thinking) under the
  // header so the user can watch the agent work without leaving Fleet.
  const preview = useChatStore(s => s.dispatchPreviews[block.agent_id]);
  // Selectors for the click-through on the agent name. Mirrors the
  // pattern in DispatchResultCard — wrap the name in a button that
  // sets the active session so the user can jump into the dispatched
  // agent's own chat (and watch the same stream live there) without
  // leaving the pill.
  const sessions = useAppStore(s => s.sessions);
  const setActiveSession = useAppStore(s => s.setActiveSession);
  const targetSession = sessions.find(s => s.id === block.agent_id);
  const [nameHover, setNameHover] = useState(false);
  const openTarget = useCallback(() => {
    if (!targetSession) return;
    setActiveSession(block.agent_id);
  }, [targetSession, setActiveSession, block.agent_id]);

  const tail = preview?.text?.trim().slice(-280) ?? "";
  const thinkingTail = preview?.thinking?.trim().slice(-160) ?? "";
  const showText = tail.length > 0;
  const showTool = !showText && !!preview?.lastTool;
  const showThinking = !showText && !showTool && thinkingTail.length > 0;

  // Phase badge — visible feedback during the 2-5s window between
  // "task accepted" and "first stream event arrived". Without this,
  // the user stares at three dots and can't tell whether the agent
  // is booting, stuck, or whether the dispatch even reached the
  // backend at all. Mapped from the dispatch_progress WS event:
  //   "starting" → "Waking up" (auto-wake of stopped/error agent)
  //   "received" → "Received"  (target was already idle/running)
  //   "running"  → no badge   (the live preview rail itself is the
  //                            signal — duplicating it as a badge
  //                            would be visual noise)
  const phase = preview?.phase;
  const autoWoken = !!preview?.autoWoken;
  const phaseLabel: string | null =
    phase === "starting" ? (autoWoken ? "Waking" : "Starting")
  : phase === "received" ? "Received"
  : null; // intentionally null on "running" — the preview rail is the signal

  return (
    <div className="fade-in" style={{ margin: "2px 0 16px" }}>
      <AgentRow tool={targetSession?.tool ?? null} busy>
      <div style={{ display: "flex", alignItems: "center", gap: 7 }}>
        <span style={{ fontSize: 12, color: "var(--c-dim)" }}>
          {"Dispatching to "}
          {/* Agent name is a click-through into the target session's own
              chat. Same affordance the result card carries — gives the
              user a way to jump out of Fleet and watch the dispatched
              agent live without waiting for it to finish. Disabled if
              the session record is missing (archived / deleted) so the
              click can't strand the user on an unresolvable id. */}
          <button
            type="button"
            onClick={openTarget}
            disabled={!targetSession}
            onMouseEnter={() => targetSession && setNameHover(true)}
            onMouseLeave={() => setNameHover(false)}
            title={targetSession ? `Open ${block.agent_name}'s session` : "Session no longer available"}
            style={{
              display: "inline",
              padding: 0, background: "transparent", border: "none",
              cursor: targetSession ? "pointer" : "default",
              fontFamily: "inherit", fontSize: "inherit",
              fontWeight: 500,
              color: nameHover ? "var(--c-high)" : "var(--c-med)",
              textDecoration: nameHover ? "underline" : "none",
              textDecorationThickness: 1,
              textUnderlineOffset: 2,
              transition: "color 0.12s",
              outline: "none",
            }}
          >
            {block.agent_name}
          </button>
          {block.task && <span style={{ color: "var(--c-ghost)" }}> — {block.task.length > 70 ? block.task.slice(0, 70) + "…" : block.task}</span>}
        </span>
        {phaseLabel && (
          <span
            title={autoWoken ? "Agent was stopped — auto-waking it for this dispatch" : undefined}
            style={{
              flexShrink: 0,
              fontSize: 9.5, fontWeight: 600,
              letterSpacing: "0.06em", textTransform: "uppercase",
              padding: "2px 6px", borderRadius: 999,
              background: "var(--c-srf)", color: "var(--c-low)",
              border: "1px solid var(--c-brd)",
            }}
          >
            {phaseLabel}
          </span>
        )}
        <span style={{ display: "flex", gap: 2.5, flexShrink: 0 }} aria-hidden>
          {[0,1,2].map(j => (
            <span key={j} style={{ width: 3, height: 3, borderRadius: "50%", background: "var(--c-ghost)", display: "block", animation: `dot-seq 1.4s ease-in-out ${j*0.22}s infinite` }} />
          ))}
        </span>
      </div>

      {/* Live preview rail, under the line, in the avatar's content column. */}
      {(showText || showTool || showThinking) && (
        <div style={{
          marginTop: 6,
          paddingLeft: 8, borderLeft: "1.5px solid var(--c-brd)",
          fontSize: 11.5, lineHeight: 1.45,
          color: "var(--c-dim)",
          maxHeight: 110, overflow: "hidden",
          maskImage: "linear-gradient(to bottom, black 60%, transparent 100%)",
          WebkitMaskImage: "linear-gradient(to bottom, black 60%, transparent 100%)",
        }}>
          {showText && (
            <span style={{ whiteSpace: "pre-wrap", wordBreak: "break-word" }}>
              {tail}
            </span>
          )}
          {showTool && (
            <span style={{
              fontFamily: "var(--font-mono, 'SF Mono', monospace)",
              color: "var(--c-low)",
            }}>
              ⚙ {preview!.lastTool}
            </span>
          )}
          {showThinking && (
            <span style={{ fontStyle: "italic", color: "var(--c-ghost)" }}>
              <span className="status-sheen" data-label="thinking">thinking</span> · {thinkingTail}
            </span>
          )}
        </div>
      )}
      </AgentRow>
    </div>
  );
}

/* ── Agent report card ── */
export function AgentReportCard({ block }: { block: import("@/types/chat").AgentReportBlock }) {
  // Per-field selector — full-state useAppStore() re-rendered the
  // report card on every unrelated app-store mutation.
  const sessions = useAppStore(s => s.sessions);
  const session = sessions.find(s => s.id === block.agent_id);
  const folder = folderName(session?.project_path) || null;

  const palette = {
    error: { dot: "rgba(248,113,113,0.9)", bg: "rgba(248,113,113,0.06)", brd: "rgba(248,113,113,0.18)", badge: "rgba(248,113,113,0.12)" },
    warn:  { dot: "rgba(251,146,60,0.9)",  bg: "rgba(251,146,60,0.06)",  brd: "rgba(251,146,60,0.18)",  badge: "rgba(251,146,60,0.12)"  },
    info:  { dot: "rgba(96,165,250,0.85)", bg: "rgba(96,165,250,0.05)",  brd: "rgba(96,165,250,0.15)",  badge: "rgba(96,165,250,0.10)"  },
  };
  const p = palette[block.level] ?? palette.info;
  const tool = useAgentTool(block.agent_id);

  return (
    <div className="fade-in" style={{ margin: "4px 0 14px" }}>
    <AgentRow tool={tool}>
    <div style={{
      borderRadius: 10,
      border: `1px solid ${p.brd}`,
      background: p.bg,
      overflow: "hidden",
    }}>
      {/* Header */}
      <div style={{
        display: "flex", alignItems: "center", gap: 7,
        padding: "8px 12px 7px",
        borderBottom: `1px solid ${p.brd}`,
      }}>
        {/* Animated level dot */}
        <span style={{
          width: 6, height: 6, borderRadius: "50%",
          background: p.dot, flexShrink: 0,
          boxShadow: `0 0 0 3px ${p.badge}`,
        }} />

        {/* Agent name */}
        <span style={{
          fontSize: 12, fontWeight: 600, color: p.dot,
          background: p.badge, padding: "1px 7px", borderRadius: 5,
        }}>
          {block.agent_name}
        </span>

        {/* Project folder */}
        {folder && (
          <>
            <span style={{ color: "var(--c-ghost)", fontSize: 10, opacity: 0.6 }}>in</span>
            <span style={{
              display: "flex", alignItems: "center", gap: 3,
              fontSize: 11, color: "var(--c-dim)", fontFamily: "var(--font-mono)",
            }}>
              <FolderOpen size={10} style={{ opacity: 0.7 }} />
              {folder}
            </span>
          </>
        )}

        <span style={{ flex: 1 }} />

        {/* Level badge */}
        <span style={{
          fontSize: 9.5, letterSpacing: "0.1em", textTransform: "uppercase",
          color: p.dot, fontWeight: 600, opacity: 0.8,
        }}>
          {block.level}
        </span>
      </div>

      {/* Message body */}
      <div style={{ padding: "9px 12px 10px 25px", fontSize: 13, color: "var(--c-high)", lineHeight: 1.6 }}>
        {block.message}
      </div>
    </div>
    </AgentRow>
    </div>
  );
}
