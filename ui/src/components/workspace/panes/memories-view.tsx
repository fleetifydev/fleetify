/**
 * The Memories pane: the active session's memory notes; list, add, remove.
 */
import { useState, useEffect, useRef, useCallback, useContext } from "react";
import { RefreshCw, X, Trash2, Layers, Plus } from "lucide-react";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { MONO, SANS } from "@/components/workspace/typography";
import { fetchSessionMemory, createSessionMemory, deleteSessionMemory, type SessionMemoryItem } from "@/lib/api";
import { TermActionBtn } from "./terminal-view";

/* ══════════════════════════════════════════════════════════
   PlanView — agent's running plan / scratch buffer.

   Reads as a single Markdown surface — the assistant fills it
   with structured scaffolding ("explore X, implement Y, verify Z")
   while it works. For now, local-state only; future iteration
   subscribes to the agent's `plan` tool events. Editable so the
   user can nudge the plan if the agent goes off-track.
   ══════════════════════════════════════════════════════════ */
// PlanView was a localStorage-backed scratchpad. The user asked for
// the Plan pane to go entirely; the dead function is removed so it
// doesn't accumulate references that quietly add the pane back.

/* ══════════════════════════════════════════════════════════
   MemoriesView — curated knowledge for this session.

   Backed by /api/sessions/:id/memory (existing endpoint). Memory
   items are persisted server-side and shared across sessions on
   the same project (the `from_other_session` flag is honoured so
   the user can tell which entries crossed over).

   Operations: list, add (title + content), delete. Edit lands in a
   follow-up — the API supports PATCH already, but inline editing
   needs a couple of dialogs we don't ship in this turn.
   ══════════════════════════════════════════════════════════ */
export function MemoriesView() {
  const requestClose = useContext(PaneCloseContext);
  const sessionId = usePaneSessionId();

  const [items, setItems] = useState<SessionMemoryItem[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const [composing, setComposing] = useState(false);
  const [draftTitle, setDraftTitle] = useState("");
  const [draftBody, setDraftBody]   = useState("");

  const reqIdRef = useRef(0);
  const refresh = useCallback(() => {
    if (!sessionId) { setItems([]); return; }
    const myId = ++reqIdRef.current;
    setLoading(true); setErr("");
    fetchSessionMemory(sessionId)
      .then(res => { if (myId === reqIdRef.current) { setItems(res); setLoading(false); } })
      .catch((e: Error) => { if (myId === reqIdRef.current) { setErr(e.message || "Load failed"); setLoading(false); } });
  }, [sessionId]);

  useEffect(() => { refresh(); }, [refresh]);

  const submit = async () => {
    if (!sessionId) return;
    const title = draftTitle.trim();
    const content = draftBody.trim();
    if (!title || !content) return;
    try {
      const created = await createSessionMemory(sessionId, { title, content });
      setItems(prev => [created, ...(prev ?? [])]);
      setDraftTitle(""); setDraftBody("");
      setComposing(false);
    } catch (e) {
      setErr(e instanceof Error ? e.message : "Save failed");
    }
  };

  const remove = async (id: string) => {
    if (!sessionId) return;
    setItems(prev => (prev ?? []).filter(x => x.id !== id));
    try { await deleteSessionMemory(sessionId, id); }
    catch { /* best-effort — refresh will resync */ refresh(); }
  };

  return (
    <div style={{
      display: "flex", flexDirection: "column",
      height: "100%", minHeight: 0,
      background: "var(--sidebar)",
    }}>
      <div style={{
        height: 44, flexShrink: 0,
        display: "flex", alignItems: "center",
        padding: "0 8px 2px 8px",
        gap: 4,
      }}>
        <span data-pane-handle="true" style={{ flex: 1, fontSize: 12.5, fontWeight: 600, color: "#e6e6e6", letterSpacing: 0.1, cursor: "grab" }}>Memories</span>
        {items && items.length > 0 && (
          <span style={{ fontSize: 11, color: "#9a9a9a", marginRight: 6 }}>
            {items.length}
          </span>
        )}
        <TermActionBtn title={composing ? "Cancel" : "New memory"} onClick={() => setComposing(c => !c)}>
          {composing ? <X size={13} /> : <Plus size={13} />}
        </TermActionBtn>
        <TermActionBtn title="Refresh" onClick={refresh} disabled={loading}>
          <RefreshCw size={13} />
        </TermActionBtn>
        <TermActionBtn title="Close memories pane" onClick={() => requestClose?.("memories")}>
          <X size={13} />
        </TermActionBtn>
      </div>

      {/* Compose strip — appears when user clicks +. Two short
          inputs (title + content). Submit on ⌘↵ or the explicit
          button. */}
      {composing && (
        <div style={{
          flexShrink: 0,
          margin: "0 10px 8px",
          padding: 8,
          background: "var(--c-srf)",
          border: "1px solid var(--c-brd)",
          borderRadius: 8,
          display: "flex", flexDirection: "column", gap: 6,
        }}>
          <input
            value={draftTitle}
            onChange={e => setDraftTitle(e.target.value)}
            placeholder="Title"
            autoFocus
            style={{
              padding: "5px 9px",
              background: "var(--c-srf2)",
              border: "1px solid var(--c-brd)",
              borderRadius: 5,
              color: "#e6e6e6", fontSize: 12, fontFamily: SANS, fontWeight: 500,
              outline: "none",
            }}
          />
          <textarea
            value={draftBody}
            onChange={e => setDraftBody(e.target.value)}
            onKeyDown={e => { if ((e.metaKey || e.ctrlKey) && e.key === "Enter") submit(); }}
            placeholder={`Content (${formatShortcut(["Mod", "Enter"])} to save)`}
            rows={3}
            style={{
              padding: "6px 9px",
              background: "var(--c-srf2)",
              border: "1px solid var(--c-brd)",
              borderRadius: 5,
              color: "#dcdcdc", fontSize: 12, fontFamily: MONO, lineHeight: 1.5,
              outline: "none", resize: "vertical",
            }}
          />
          <div style={{ display: "flex", justifyContent: "flex-end", gap: 6 }}>
            <button
              onClick={() => { setComposing(false); setDraftTitle(""); setDraftBody(""); }}
              style={{
                padding: "4px 10px", fontSize: 11, fontFamily: SANS,
                background: "transparent", border: "1px solid var(--c-brd)",
                borderRadius: 4, color: "#bdbdbd", cursor: "pointer", outline: "none",
              }}
            >Cancel</button>
            <button
              onClick={submit}
              disabled={!draftTitle.trim() || !draftBody.trim()}
              style={{
                padding: "4px 12px", fontSize: 11, fontFamily: SANS, fontWeight: 600,
                background: draftTitle.trim() && draftBody.trim()
                  ? "var(--c-fg)"
                  : "var(--c-srf2)",
                border: "1px solid " + (draftTitle.trim() && draftBody.trim()
                  ? "var(--c-fg)"
                  : "var(--c-brd)"),
                borderRadius: 4,
                color: draftTitle.trim() && draftBody.trim()
                  ? "var(--card)"
                  : "var(--c-dim)",
                cursor: draftTitle.trim() && draftBody.trim() ? "pointer" : "default",
                outline: "none",
              }}
            >Save</button>
          </div>
        </div>
      )}

      {/* Body */}
      <div className="scroll-subtle" style={{
        flex: 1, minHeight: 0, overflowY: "auto",
        padding: "0 10px 10px",
      }}>
        {!sessionId ? (
          <div style={{ padding: "60px 20px", display: "flex", flexDirection: "column", alignItems: "center", gap: 8 }}>
            <Layers size={20} color="#5a5a5a" />
            <span style={{ fontSize: 12.5, fontWeight: 600, color: "#c8c8c8", fontFamily: SANS }}>No session</span>
            <span style={{ fontSize: 11.5, color: "#7a7a7a", fontFamily: SANS, textAlign: "center" }}>
              Memories live per-session. Open a session to view its memory.
            </span>
          </div>
        ) : loading && !items ? (
          <div style={{ padding: 20, fontSize: 12, color: "#7a7a7a", textAlign: "center", fontFamily: SANS }}>Loading…</div>
        ) : err ? (
          <div style={{ padding: 20, fontSize: 11.5, color: "#ff8888", fontFamily: MONO }}>{err}</div>
        ) : items && items.length === 0 ? (
          <div style={{ padding: "60px 20px", display: "flex", flexDirection: "column", alignItems: "center", gap: 8, textAlign: "center" }}>
            <Layers size={20} color="#5a5a5a" />
            <span style={{ fontSize: 12.5, fontWeight: 600, color: "#c8c8c8", fontFamily: SANS }}>No memories yet</span>
            <span style={{ fontSize: 11.5, color: "#7a7a7a", fontFamily: SANS, maxWidth: 280, lineHeight: 1.5 }}>
              Memories are persistent notes the agent (or you) save during a session — visible across sessions on the same project.
            </span>
          </div>
        ) : (
          (items ?? []).map(m => <MemoryCard key={m.id} item={m} onRemove={() => remove(m.id)} />)
        )}
      </div>
    </div>
  );
}

function MemoryCard({ item, onRemove }: { item: SessionMemoryItem; onRemove: () => void }) {
  const [hovered, setHovered] = useState(false);
  return (
    <div
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      style={{
        marginTop: 6,
        padding: "8px 10px",
        background: "rgba(255,255,255,0.025)",
        border: "1px solid var(--c-brd)",
        borderRadius: 7,
        display: "flex", flexDirection: "column", gap: 4,
        position: "relative",
      }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
        <span style={{
          fontSize: 12, fontWeight: 600, color: "#e6e6e6",
          flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
        }}>{item.title}</span>
        {item.from_other_session && (
          <span
            title="Saved during a previous session on this project — Fleet pools memories across sessions per project."
            style={{
              fontSize: 9.5, color: "var(--c-dim)", fontFamily: MONO,
              padding: "1px 5px", borderRadius: 3,
              background: "var(--c-srf2)",
              border: "1px solid var(--c-brd)",
            }}
          >shared</span>
        )}
        {hovered && (
          <button
            onClick={onRemove}
            title="Delete"
            style={{
              width: 18, height: 18, borderRadius: 4,
              display: "inline-flex", alignItems: "center", justifyContent: "center",
              background: "none", border: "none", outline: "none",
              color: "#7a7a7a", cursor: "pointer",
            }}
            onMouseEnter={e => { e.currentTarget.style.color = "#ff8888"; }}
            onMouseLeave={e => { e.currentTarget.style.color = "#7a7a7a"; }}
          >
            <Trash2 size={11} />
          </button>
        )}
      </div>
      <span style={{
        fontSize: 11.5, fontFamily: MONO, color: "#bdbdbd",
        whiteSpace: "pre-wrap", wordBreak: "break-word",
        lineHeight: 1.5,
      }}>{item.content}</span>
      <span style={{
        fontSize: 10, color: "#6a6a6a", fontFamily: MONO,
        marginTop: 2,
      }}>{item.kind} · {new Date(item.created_at).toLocaleString()}</span>
    </div>
  );
}
