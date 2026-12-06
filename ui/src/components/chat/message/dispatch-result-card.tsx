/**
 * The card for a finished dispatch: the agent's result, with its summary
 * and actions.
 */
import { CheckCircle2, AlertCircle, FolderOpen, CornerDownLeft, Send, RotateCcw } from "lucide-react";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { useState, useEffect, useCallback, useRef } from "react";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { useAppStore } from "@/stores/app-store";
import { MarkdownBody } from "./markdown-body";
import { AgentRow } from "./agent-avatar";

/* ── Dispatch result — frameless, looks like a regular message with a source tag ── */
export function DispatchResultCard({ block }: { block: import("@/types/chat").DispatchResultBlock }) {
  // Per-field selectors — full-state useAppStore() re-rendered every
  // dispatch card on every notification / draft / pane-focus change.
  const sessions = useAppStore(s => s.sessions);
  const staffSessionId = useAppStore(s => s.staffSessionId);
  const setActiveSession = useAppStore(s => s.setActiveSession);
  const session = sessions.find(s => s.id === block.agent_id);
  // Prefer the path persisted on the block (survives session eviction /
  // cold reloads); fall back to the live session lookup. We show the
  // FULL absolute path next to the folder icon — short names hid which
  // worktree a dispatch ran in when two agents share a folder name.
  const folder = block.project_path || session?.project_path || null;
  const failColor = "rgba(248,113,113,0.85)";

  // Hover state for the attribution-row button — drives a subtle color
  // shift on `agent_name` to telegraph that the cluster is clickable.
  // Local state instead of CSS :hover so we can scope it to the row
  // only (the row sits inside a larger card whose own hover styles
  // would otherwise muddy the signal).
  const [headerHover, setHeaderHover] = useState(false);

  // Inline reply state — textarea is hidden until the user clicks Reply.
  // We deliberately don't auto-open it because every dispatch_result would
  // pile up open inputs in long staff conversations.
  const [replyOpen, setReplyOpen] = useState(false);
  const [replyText, setReplyText] = useState("");
  const [sending, setSending] = useState(false);
  const [retrying, setRetrying] = useState(false);
  const [retried, setRetried] = useState(false);
  const replyRef = useRef<HTMLTextAreaElement>(null);

  // Navigate into the dispatched agent's own chat. Disabled if the
  // session record is missing (archived or already deleted) — clicking
  // would otherwise switch to an id that the chat-view can't resolve.
  const openSession = useCallback(() => {
    if (!session) return;
    setActiveSession(block.agent_id);
  }, [session, setActiveSession, block.agent_id]);

  useEffect(() => {
    if (replyOpen) replyRef.current?.focus();
  }, [replyOpen]);

  const sendReply = useCallback(async () => {
    const t = replyText.trim();
    if (!t || sending) return;
    setSending(true);
    try {
      const { dispatchFollowUp } = await import("@/lib/api");
      await dispatchFollowUp(block.agent_id, t, staffSessionId ?? undefined);
      setReplyText("");
      setReplyOpen(false);
    } catch (err) {
      console.error("Reply failed:", err);
    } finally {
      setSending(false);
    }
  }, [replyText, sending, block.agent_id, staffSessionId]);

  // Re-dispatch the same task when a dispatch failed. Reuses the
  // existing follow-up endpoint — same backend code path as Reply,
  // just with the original task as payload. Shows a brief "Retried"
  // state so the user knows their click registered.
  const retryDispatch = useCallback(async () => {
    if (retrying || retried) return;
    const task = block.task?.trim();
    if (!task) return;
    setRetrying(true);
    try {
      const { dispatchFollowUp } = await import("@/lib/api");
      await dispatchFollowUp(block.agent_id, task, staffSessionId ?? undefined);
      setRetried(true);
      setTimeout(() => setRetried(false), 4000);
    } catch (err) {
      console.error("Retry failed:", err);
    } finally {
      setRetrying(false);
    }
  }, [retrying, retried, block.agent_id, block.task, staffSessionId]);

  return (
    <div
      className="fade-in"
      // Used by the notification stack to scroll-and-highlight the
      // matching result card when the user clicks "agent finished" —
      // they stay on the Fleet chat instead of being yanked to the
      // dispatched agent's session.
      data-dispatch-result-agent={block.agent_id}
      style={{
        margin: "4px 0 20px",
        // Highlight target — the notification onClick handler toggles
        // this class for ~2s when the user clicks to focus the result.
        transition: "background 0.4s ease, box-shadow 0.4s ease",
        borderRadius: 8,
      }}
    >
      <AgentRow tool={session?.tool ?? null}>
      {/* Attribution tag — the left cluster (icon + agent name + folder +
          status) is a single button that jumps into the dispatched
          agent's own chat. Retry/Reply stay outside this button so the
          HTML doesn't nest buttons (which browsers ignore the inner
          click on). When the session record is missing — archived or
          already removed — the button is disabled and visually quiet,
          since switching to a non-existent session would land the user
          on an empty chat-view. */}
      <div style={{ display: "flex", alignItems: "center", gap: 5, marginBottom: 8 }}>
        <button
          type="button"
          onClick={openSession}
          disabled={!session}
          onMouseEnter={() => session && setHeaderHover(true)}
          onMouseLeave={() => setHeaderHover(false)}
          title={session ? `Open ${block.agent_name}'s session` : "Session no longer available"}
          style={{
            display: "inline-flex", alignItems: "center", gap: 5,
            padding: 0, background: "transparent", border: "none",
            cursor: session ? "pointer" : "default",
            fontFamily: "inherit", textAlign: "left",
            color: "inherit", outline: "none",
          }}
        >
          <span style={{ color: block.success ? "var(--c-dim)" : failColor, display: "flex" }}>
            {block.success ? <CheckCircle2 size={11} /> : <AlertCircle size={11} />}
          </span>
          <span style={{
            fontSize: 11.5, fontWeight: 500,
            color: headerHover ? "var(--c-high)" : "var(--c-med)",
            textDecoration: headerHover ? "underline" : "none",
            textDecorationThickness: 1,
            textUnderlineOffset: 2,
            transition: "color 0.12s",
          }}>{block.agent_name}</span>
          {folder && (
            <>
              <span style={{ color: "var(--c-ghost)", fontSize: 10 }}>·</span>
              <span style={{ display: "flex", alignItems: "center", gap: 2, fontSize: 11, color: "var(--c-dim)", fontFamily: "var(--font-mono)" }}>
                <FolderOpen size={9} style={{ opacity: 0.6 }} />{folder}
              </span>
            </>
          )}
          <span style={{ color: "var(--c-ghost)", fontSize: 10 }}>·</span>
          <span style={{ fontSize: 11, color: block.success ? "var(--c-ghost)" : failColor }}>
            {block.success ? "done" : "failed"}
          </span>
        </button>
        {/* Action cluster — Retry (failed dispatches) + Reply. Only on the
            staff/Fleet view; agent-individual views don't dispatch back. */}
        {staffSessionId && (
          <div style={{ marginLeft: "auto", display: "inline-flex", alignItems: "center", gap: 2 }}>
            {/* Retry — only when this dispatch actually failed AND we have
                a task body to re-send. Disabled in the brief "Retried"
                window so users don't fire duplicates. */}
            {!block.success && block.task?.trim() && (
              <button
                onClick={retryDispatch}
                disabled={retrying || retried}
                title={retried ? "Retried" : "Re-run the same task on this agent"}
                style={{
                  display: "inline-flex", alignItems: "center", gap: 4,
                  fontSize: 10.5, fontWeight: 500,
                  color: retried ? "var(--c-high)" : "var(--c-ghost)",
                  background: "transparent", border: "none",
                  cursor: retrying || retried ? "default" : "pointer",
                  padding: "3px 7px", borderRadius: 5,
                  transition: "color 0.12s, background 0.12s",
                }}
                onMouseEnter={e => {
                  if (retrying || retried) return;
                  e.currentTarget.style.background = "var(--c-srf)";
                  e.currentTarget.style.color = "var(--c-low)";
                }}
                onMouseLeave={e => {
                  if (retrying || retried) return;
                  e.currentTarget.style.background = "transparent";
                  e.currentTarget.style.color = "var(--c-ghost)";
                }}
              >
                <RotateCcw size={9} />
                <span>{retrying ? "Retrying…" : retried ? "Retried" : "Retry"}</span>
              </button>
            )}
            <button
              onClick={() => setReplyOpen(v => !v)}
              title={replyOpen ? "Cancel reply" : "Reply to this agent without leaving Fleetify"}
              style={{
                display: "inline-flex", alignItems: "center", gap: 4,
                fontSize: 10.5, fontWeight: 500,
                color: replyOpen ? "var(--c-high)" : "var(--c-ghost)",
                background: "transparent", border: "none", cursor: "pointer",
                padding: "3px 7px", borderRadius: 5,
                transition: "color 0.12s, background 0.12s",
              }}
              onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf)"; e.currentTarget.style.color = "var(--c-low)"; }}
              onMouseLeave={e => { e.currentTarget.style.background = "transparent"; e.currentTarget.style.color = replyOpen ? "var(--c-high)" : "var(--c-ghost)"; }}
            >
              <CornerDownLeft size={9} />
              <span>{replyOpen ? "Cancel" : "Reply"}</span>
            </button>
          </div>
        )}
      </div>

      {/* Full message — rendered as markdown, no container */}
      {block.summary && <MarkdownBody text={block.summary} />}

      {/* Inline reply composer */}
      {replyOpen && (
        <div style={{
          marginTop: 10,
          border: "1px solid var(--c-brd)", borderRadius: 8,
          background: "var(--c-srf)", overflow: "hidden",
        }}>
          <textarea
            ref={replyRef}
            value={replyText}
            onChange={e => setReplyText(e.target.value)}
            onKeyDown={e => {
              if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                e.preventDefault();
                sendReply();
              }
              if (e.key === "Escape") {
                // Claim the key so closing the box does nothing else: no
                // stop, no back to Fleet, no permission deny. React
                // handlers run before those window listeners.
                claimEscape(e.nativeEvent);
                setReplyOpen(false);
                setReplyText("");
              }
            }}
            placeholder={`Follow-up to ${block.agent_name}…`}
            rows={2}
            disabled={sending}
            style={{
              width: "100%", boxSizing: "border-box",
              padding: "9px 12px",
              background: "transparent", border: "none",
              color: "var(--c-high)", fontSize: 12.5,
              fontFamily: "inherit", resize: "vertical",
              outline: "none", minHeight: 50,
            }}
          />
          <div style={{
            display: "flex", alignItems: "center",
            padding: "5px 8px 6px",
            borderTop: "1px solid var(--c-brd)",
            gap: 6,
          }}>
            <span style={{ fontSize: 10, color: "var(--c-ghost)", flex: 1 }}>
              {formatShortcut(["Mod", "Enter"])} to send · Esc to cancel
            </span>
            <button
              onClick={sendReply}
              disabled={!replyText.trim() || sending}
              style={{
                display: "inline-flex", alignItems: "center", gap: 4,
                padding: "5px 10px", borderRadius: 5, border: "none",
                background: replyText.trim() && !sending ? "var(--c-high)" : "var(--c-srf2)",
                color: replyText.trim() && !sending ? "var(--c-srf)" : "var(--c-ghost)",
                fontSize: 11, fontWeight: 600,
                cursor: replyText.trim() && !sending ? "pointer" : "default",
                transition: "background 0.12s, color 0.12s",
              }}
            >
              <Send size={9} />
              {sending ? "Sending…" : "Send"}
            </button>
          </div>
        </div>
      )}
      </AgentRow>
    </div>
  );
}
