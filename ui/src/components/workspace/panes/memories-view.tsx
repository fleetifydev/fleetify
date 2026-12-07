/**
 * The Memories pane: the active session's memory notes; list, add, remove.
 */
import { useState, useEffect, useRef, useCallback, useMemo } from "react";
import { RefreshCw, Trash2, Layers, Plus, X } from "lucide-react";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { formatAgo } from "@/lib/format";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { fetchSessionMemory, createSessionMemory, deleteSessionMemory, type SessionMemoryItem } from "@/lib/api";
import { Spinner } from "@/components/ui/spinner";
import { PaneHeader, PaneBtn, PaneToolbar, PaneEmpty, PaneSearch } from "./pane-kit";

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

   Operations: list, filter, add (title + content), delete. Edit lands
   in a follow-up — the API supports PATCH already, but inline editing
   needs a couple of dialogs we don't ship in this turn.
   ══════════════════════════════════════════════════════════ */
export function MemoriesView() {
  const sessionId = usePaneSessionId();

  const [items, setItems] = useState<SessionMemoryItem[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const [composing, setComposing] = useState(false);
  const [draftTitle, setDraftTitle] = useState("");
  const [draftBody, setDraftBody]   = useState("");
  const [query, setQuery] = useState("");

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

  const cancelCompose = () => { setComposing(false); setDraftTitle(""); setDraftBody(""); };

  const total = items?.length ?? 0;
  const q = query.trim().toLowerCase();
  const shown = useMemo(
    () => !q ? (items ?? []) : (items ?? []).filter(m =>
      m.title.toLowerCase().includes(q) || m.content.toLowerCase().includes(q)),
    [items, q],
  );
  const note = total === 0 ? "" : q ? `${shown.length} of ${total}` : String(total);
  const canSave = !!draftTitle.trim() && !!draftBody.trim();

  return (
    <div className="pk-tm-pane">
      <PaneHeader title="Memories" note={note} view="memories">
        {sessionId && (
          <PaneBtn title={composing ? "Cancel" : "New memory"} active={composing} onClick={() => composing ? cancelCompose() : setComposing(true)}>
            {composing ? <X size={14} /> : <Plus size={14} />}
          </PaneBtn>
        )}
        <PaneBtn title="Refresh" onClick={refresh} disabled={loading}>
          <RefreshCw size={13} />
        </PaneBtn>
      </PaneHeader>

      {/* The filter, once there is something to filter. */}
      {sessionId && total > 0 && (
        <PaneToolbar>
          <PaneSearch value={query} onChange={setQuery} placeholder="Filter memories" />
        </PaneToolbar>
      )}

      {/* Compose — appears when the user clicks +. A title and the
          note itself, the details panel's rules field look. Save on
          ⌘↵ or the explicit button; Esc cancels. */}
      {composing && sessionId && (
        <div className="pk-tm-compose" onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); cancelCompose(); } }}>
          <input
            value={draftTitle}
            onChange={e => setDraftTitle(e.target.value)}
            placeholder="Title"
            autoFocus
            spellCheck={false}
          />
          <textarea
            value={draftBody}
            onChange={e => setDraftBody(e.target.value)}
            onKeyDown={e => { if ((e.metaKey || e.ctrlKey) && e.key === "Enter") submit(); }}
            placeholder={`What should be remembered (${formatShortcut(["Mod", "Enter"])} to save)`}
            rows={3}
          />
          <div className="pk-tm-compose__bar">
            <button type="button" className="sd-btn" onClick={cancelCompose}>Cancel</button>
            <button type="button" className="sd-btn is-primary" onClick={submit} disabled={!canSave}>Save</button>
          </div>
        </div>
      )}

      {/* Body */}
      <div className="pk-tm-body scroll-subtle">
        {!sessionId ? (
          <PaneEmpty
            icon={<Layers size={18} />}
            title="No session"
            text="Memories live per session. Open a session to see its memory."
          />
        ) : loading && !items ? (
          <div className="pk-tm-note"><Spinner size={12} /> Loading…</div>
        ) : err ? (
          <div className="pk-tm-note pk-tm-err">{err}</div>
        ) : items && items.length === 0 ? (
          <PaneEmpty
            icon={<Layers size={18} />}
            title="No memories yet"
            text="Memories are lasting notes the agent (or you) save during a session, visible across sessions on the same project."
            action={!composing && <button type="button" className="sd-btn" onClick={() => setComposing(true)}>New memory</button>}
          />
        ) : q && shown.length === 0 ? (
          <div className="pk-tm-note">No memories match “{query.trim()}”</div>
        ) : (
          <div className="pk-tm-list">
            {shown.map(m => <MemoryCard key={m.id} item={m} onRemove={() => remove(m.id)} />)}
          </div>
        )}
      </div>
    </div>
  );
}

function MemoryCard({ item, onRemove }: { item: SessionMemoryItem; onRemove: () => void }) {
  return (
    <div className="pk-tm-mem">
      <div className="pk-tm-mem__l1">
        <span className="pk-tm-mem__title" title={item.title}>{item.title}</span>
        {item.from_other_session && (
          <span
            className="pk-pill"
            title="Saved during a previous session on this project — Fleet pools memories across sessions per project."
          >shared</span>
        )}
        <button type="button" className="pk-tm-mem__del" onClick={onRemove} title="Delete" aria-label="Delete">
          <Trash2 size={13} />
        </button>
      </div>
      <span className="pk-tm-mem__text">{item.content}</span>
      <span className="pk-tm-mem__meta">{item.kind} · <span title={new Date(item.created_at).toLocaleString()}>{formatAgo(Date.now() - new Date(item.created_at).getTime(), { suffix: true })}</span></span>
    </div>
  );
}
