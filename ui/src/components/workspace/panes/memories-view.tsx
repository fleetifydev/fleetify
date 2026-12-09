/**
 * The Memories pane: everything the session's agent remembers, in one place.
 *
 *  - Saved in Fleetify: the notes Fleetify keeps for the project (the agent's `remember`, and
 *    the user's own), shared by the project's sessions. Add, edit in place, delete.
 *  - Claude's memory: Claude Code's own notes for the project
 *    (`~/.claude/projects/<project>/memory/*.md`, indexed by MEMORY.md). Read, edit, delete.
 *  - Instructions: the CLAUDE.md / AGENTS.md files the agent reads, the project's and the user's.
 *
 * One quiet card each; a card opens in place to read it whole or edit it.
 */
import { useState, useEffect, useRef, useCallback, useMemo, useContext } from "react";
import { createPortal } from "react-dom";
import { ChevronRight, Layers, Pencil, Plus, RefreshCw, Trash2 } from "lucide-react";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { formatAgo } from "@/lib/format";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import {
  fetchSessionMemory, createSessionMemory, updateSessionMemory, deleteSessionMemory, fetchAgentMemory,
  readAgentMemoryFile, saveAgentMemoryFile, deleteAgentMemoryFile,
  type SessionMemoryItem, type AgentMemory, type AgentMemoryEntry, type AgentInstructionFile,
} from "@/lib/api";
import { MarkdownBody } from "@/components/chat/message/markdown-body";
import { Collapse } from "@/components/ui/collapse";
import { Spinner } from "@/components/ui/spinner";
import { PaneHeader, PaneBtn, PaneEmpty, PaneSearch, PaneSlotContext } from "./pane-kit";

const ago = (ms: number | null | undefined) => (ms ? formatAgo(Date.now() - ms, { suffix: true }) : "");
const tilde = (p: string) => p.replace(/^\/Users\/[^/]+/, "~");
const has = (q: string, ...xs: (string | null | undefined)[]) => !q || xs.some(x => x?.toLowerCase().includes(q));

export function MemoriesView() {
  const sessionId = usePaneSessionId();
  const slot = useContext(PaneSlotContext);
  const [notes, setNotes] = useState<SessionMemoryItem[] | null>(null);
  const [agent, setAgent] = useState<AgentMemory | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const [composing, setComposing] = useState(false);
  const [query, setQuery] = useState("");

  const req = useRef(0);
  const refresh = useCallback(() => {
    if (!sessionId) { setNotes([]); setAgent(null); return; }
    const id = ++req.current;
    setLoading(true); setErr("");
    Promise.allSettled([fetchSessionMemory(sessionId), fetchAgentMemory(sessionId)]).then(([n, a]) => {
      if (id !== req.current) return;
      if (n.status === "fulfilled") setNotes(n.value); else { setNotes([]); setErr(n.reason?.message || "Couldn’t load memories"); }
      setAgent(a.status === "fulfilled" ? a.value : null);
      setLoading(false);
    });
  }, [sessionId]);
  useEffect(() => { refresh(); }, [refresh]);

  // Fleetify's notes
  const addNote = async (title: string, content: string) => {
    if (!sessionId) return false;
    try {
      const created = await createSessionMemory(sessionId, { title, content });
      setNotes(prev => [created, ...(prev ?? [])]);
      setComposing(false);
      return true;
    } catch (e) { setErr(e instanceof Error ? e.message : "Save failed"); return false; }
  };
  const editNote = async (id: string, title: string, content: string) => {
    if (!sessionId) return false;
    try {
      const updated = await updateSessionMemory(sessionId, id, { title, content });
      setNotes(prev => (prev ?? []).map(n => (n.id === id ? { ...n, ...updated } : n)));
      return true;
    } catch (e) { setErr(e instanceof Error ? e.message : "Save failed"); return false; }
  };
  const removeNote = async (id: string) => {
    if (!sessionId) return;
    setNotes(prev => (prev ?? []).filter(x => x.id !== id));
    try { await deleteSessionMemory(sessionId, id); } catch { refresh(); }
  };

  // Claude's notes and the instruction files are files, read, saved and
  // deleted through the session, which keeps each inside its folder
  const saveEntryBody = async (e: AgentMemoryEntry, body: string) => {
    if (e.truncated) { setErr("Too long to edit here"); return false; }
    if (!sessionId) return false;
    const raw = await readAgentMemoryFile(sessionId, e.path);
    if (raw.content == null) { setErr(raw.error || "Couldn’t read the note"); return false; }
    const front = /^---\r?\n[\s\S]*?\r?\n---\r?\n?/.exec(raw.content)?.[0] ?? "";
    const ok = await saveAgentMemoryFile(sessionId, e.path, `${front}${front && !front.endsWith("\n") ? "\n" : ""}${body.trimEnd()}\n`);
    if (!ok) { setErr("Couldn’t save the note"); return false; }
    setAgent(a => a && { ...a, entries: a.entries.map(x => (x.path === e.path ? { ...x, body: body.trim(), modified: Date.now() } : x)) });
    return true;
  };
  // Deletions that touch the same MEMORY.md run one after another, each
  // reading the index only once the one before has saved it.
  const indexQueue = useRef(new Map<string, Promise<void>>());
  const removeEntry = (e: AgentMemoryEntry) => {
    const key = e.index_path ?? e.path;
    const prev = indexQueue.current.get(key) ?? Promise.resolve();
    const run = prev.then(() => removeEntryNow(e));
    indexQueue.current.set(key, run);
    void run.finally(() => { if (indexQueue.current.get(key) === run) indexQueue.current.delete(key); });
    return run;
  };
  const removeEntryNow = async (e: AgentMemoryEntry) => {
    // The note's own MEMORY.md is read whole from disk first (the pane holds
    // it cut when it is long): if it can't be read, nothing is deleted.
    if (!sessionId) return;
    const indexPath = e.index_path ?? null;
    let indexText: string | null = null;
    if (indexPath) {
      const raw = await readAgentMemoryFile(sessionId, indexPath);
      if (raw.content == null) { setErr(raw.error || "Couldn’t read MEMORY.md, so nothing was deleted"); return; }
      indexText = raw.content;
    }
    if (!(await deleteAgentMemoryFile(sessionId, e.path))) { setErr("Couldn’t delete the note"); return; }
    setAgent(a => a && { ...a, entries: a.entries.filter(x => x.path !== e.path) });
    // and its line in the index
    if (indexPath && indexText != null) {
      const kept = indexText.split("\n").filter(l => !l.includes(`(${e.file})`)).join("\n");
      if (kept !== indexText && !(await saveAgentMemoryFile(sessionId, indexPath, kept))) {
        setErr("The note was deleted, but its line in MEMORY.md couldn’t be removed");
      }
    }
  };
  const saveInstruction = async (f: AgentInstructionFile, content: string) => {
    if (f.truncated) { setErr("Too long to edit here"); return false; }
    if (!sessionId) return false;
    const ok = await saveAgentMemoryFile(sessionId, f.path, content);
    if (!ok) { setErr("Couldn’t save the file"); return false; }
    setAgent(a => a && { ...a, instructions: a.instructions.map(x => (x.path === f.path ? { ...x, content, modified: Date.now() } : x)) });
    return true;
  };

  const q = query.trim().toLowerCase();
  const shownNotes = useMemo(() => (notes ?? []).filter(n => has(q, n.title, n.content)), [notes, q]);
  const shownEntries = useMemo(() => (agent?.entries ?? []).filter(e => has(q, e.name, e.description, e.body, e.type)), [agent, q]);
  const shownFiles = useMemo(() => (agent?.instructions ?? []).filter(f => has(q, f.path, f.content)), [agent, q]);
  const total = (notes?.length ?? 0) + (agent?.entries.length ?? 0) + (agent?.instructions.length ?? 0);
  const nothing = notes != null && total === 0;

  const tools = sessionId && (
    <>
      <button type="button" className={`chat-head-btn${composing ? " is-on" : ""}`} title="New memory" aria-label="New memory"
        onClick={() => setComposing(c => !c)} onMouseDown={e => e.preventDefault()}>
        <Plus size={16} strokeWidth={1.75} />
      </button>
      <button type="button" className="chat-head-btn" title="Refresh" aria-label="Refresh" disabled={loading}
        onClick={refresh} onMouseDown={e => e.preventDefault()}>
        <RefreshCw size={14} strokeWidth={1.75} className={loading ? "mm-spin" : undefined} />
      </button>
    </>
  );

  return (
    <div className="pk-tm-pane mm">
      {slot && tools && createPortal(tools, slot)}
      {!slot && (
        <PaneHeader title="Memories" note={total ? String(total) : undefined} view="memories">
          {sessionId && <PaneBtn title="New memory" active={composing} onClick={() => setComposing(c => !c)}><Plus size={14} /></PaneBtn>}
          <PaneBtn title="Refresh" onClick={refresh} disabled={loading}><RefreshCw size={13} /></PaneBtn>
        </PaneHeader>
      )}

      <div className="pk-tm-body scroll-subtle">
        {!sessionId ? (
          <PaneEmpty icon={<Layers size={18} />} title="No session" text="Open a session to see what its agent remembers." />
        ) : loading && notes == null ? (
          <div className="pk-tm-note"><Spinner size={12} /> Loading…</div>
        ) : (
          <div className="mm-list">
            {total > 4 && (
              <div className="mm-search"><PaneSearch value={query} onChange={setQuery} placeholder="Search memories" /></div>
            )}
            {err && <div className="mm-err">{err}</div>}

            {composing && (
              <NoteEditor title="" content="" autoFocus onCancel={() => setComposing(false)} onSave={addNote} />
            )}

            {nothing && !composing ? (
              <PaneEmpty
                icon={<Layers size={18} />}
                title="Nothing remembered yet"
                text="Notes the agent saves, its own memory files and the project's CLAUDE.md or AGENTS.md show up here."
                action={<button type="button" className="sd-btn" onClick={() => setComposing(true)}>New memory</button>}
              />
            ) : (
              <>
                {shownNotes.length > 0 && (
                  <Section title="Saved in Fleetify" count={shownNotes.length}
                    hint="Shared by this project’s sessions. The agent saves here with remember, and you can too.">
                    {shownNotes.map(n => (
                      <NoteCard key={n.id} item={n} onSave={(t, c) => editNote(n.id, t, c)} onRemove={() => removeNote(n.id)} />
                    ))}
                  </Section>
                )}
                {shownEntries.length > 0 && (
                  <Section title="Claude’s memory" count={shownEntries.length}
                    hint={agent?.memory_dir ? tilde(agent.memory_dir) : undefined}>
                    {shownEntries.map(e => (
                      <EntryCard key={e.path} entry={e} onSave={b => saveEntryBody(e, b)} onRemove={() => removeEntry(e)} />
                    ))}
                  </Section>
                )}
                {shownFiles.length > 0 && (
                  <Section title="Instructions" count={shownFiles.length} hint="The files the agent reads before it starts.">
                    {shownFiles.map(f => <FileCard key={f.path} file={f} onSave={c => saveInstruction(f, c)} />)}
                  </Section>
                )}
                {q && !shownNotes.length && !shownEntries.length && !shownFiles.length && (
                  <div className="pk-tm-note">Nothing matches “{query.trim()}”</div>
                )}
              </>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

function Section({ title, count, hint, children }: { title: string; count: number; hint?: string; children: React.ReactNode }) {
  return (
    <section className="mm-sec">
      <div className="mm-cap"><span>{title}</span><span className="mm-cap__n">{count}</span></div>
      {hint && <div className="mm-hint" title={hint}>{hint}</div>}
      <div className="mm-cards">{children}</div>
    </section>
  );
}

/** A card's own frame: a head that folds it open, quiet actions on hover. */
function Card({ head, sub, chips, open, onToggle, actions, children }: {
  head: React.ReactNode; sub?: React.ReactNode; chips?: React.ReactNode; open: boolean; onToggle: () => void;
  actions?: React.ReactNode; children?: React.ReactNode;
}) {
  return (
    <div className={`mm-card${open ? " is-open" : ""}`}>
      <div className="mm-card__row">
        <div role="button" tabIndex={0} className="mm-card__head" aria-expanded={open} onClick={onToggle}
          onKeyDown={e => { if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); onToggle(); } }}>
          <ChevronRight size={13} className="mm-card__chev" />
          <span className="mm-card__text">
            <span className="mm-card__title"><span className="mm-card__name">{head}</span>{chips}</span>
            {sub && <span className="mm-card__sub">{sub}</span>}
          </span>
        </div>
        {actions && <span className="mm-card__actions">{actions}</span>}
      </div>
      <Collapse open={open}><div className="mm-card__body">{children}</div></Collapse>
    </div>
  );
}

/** Delete, asked once: the first click turns it red and says so, the second deletes. */
function DeleteBtn({ onConfirm }: { onConfirm: () => void }) {
  const [armed, setArmed] = useState(false);
  useEffect(() => { if (!armed) return; const t = window.setTimeout(() => setArmed(false), 2500); return () => window.clearTimeout(t); }, [armed]);
  return (
    <button type="button" className={`mm-act${armed ? " is-armed" : ""}`} title={armed ? "Click again to delete" : "Delete"} aria-label="Delete"
      onClick={() => (armed ? onConfirm() : setArmed(true))} onMouseDown={e => e.preventDefault()}>
      <Trash2 size={13} />{armed && <span>Delete</span>}
    </button>
  );
}
function EditBtn({ onClick }: { onClick: () => void }) {
  return (
    <button type="button" className="mm-act" title="Edit" aria-label="Edit" onClick={onClick} onMouseDown={e => e.preventDefault()}>
      <Pencil size={12.5} />
    </button>
  );
}

function NoteCard({ item, onSave, onRemove }: { item: SessionMemoryItem; onSave: (t: string, c: string) => Promise<boolean>; onRemove: () => void }) {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  const created = new Date(item.created_at).getTime();
  const who = item.created_by === "agent" ? "Agent" : item.created_by === "user" ? "You" : item.created_by || "";
  if (editing) {
    return <NoteEditor title={item.title} content={item.content} autoFocus onCancel={() => setEditing(false)}
      onSave={async (t, c) => { const ok = await onSave(t, c); if (ok) setEditing(false); return ok; }} />;
  }
  return (
    <Card open={open} onToggle={() => setOpen(o => !o)}
      head={item.title}
      chips={item.from_other_session ? <span className="mm-chip" title="Saved by another session on this project">Other session</span> : null}
      sub={<>{!open && <span className="mm-card__peek">{item.content}</span>}<span className="mm-card__meta">{[who, ago(created)].filter(Boolean).join(" · ")}</span></>}
      actions={<><EditBtn onClick={() => setEditing(true)} /><DeleteBtn onConfirm={onRemove} /></>}>
      <div className="mm-text">{item.content}</div>
    </Card>
  );
}

/** Said in place of Edit for a file longer than the pane is sent: editing the cut text would lose the rest. */
const TOO_LONG = "Too long to edit here. Open the file to change it.";

function EntryCard({ entry: e, onSave, onRemove }: { entry: AgentMemoryEntry; onSave: (body: string) => Promise<boolean>; onRemove: () => void }) {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  return (
    <Card open={open || editing} onToggle={() => { if (!editing) setOpen(o => !o); }}
      head={e.description || e.name}
      chips={e.type ? <span className={`mm-chip is-${e.type}`}>{e.type}</span> : null}
      sub={<span className="mm-card__meta">{e.file}{e.modified ? ` · ${ago(e.modified)}` : ""}</span>}
      actions={<>{!e.truncated && <EditBtn onClick={() => { setEditing(true); setOpen(true); }} />}<DeleteBtn onConfirm={onRemove} /></>}>
      {editing ? (
        <TextEditor value={e.body} rows={10} onCancel={() => setEditing(false)}
          onSave={async v => { const ok = await onSave(v); if (ok) setEditing(false); return ok; }} />
      ) : (
        <div className="mm-md"><MarkdownBody text={e.body || "_Empty_"} /></div>
      )}
      {!editing && <div className="mm-path">{tilde(e.path)}{e.truncated && <> · {TOO_LONG}</>}</div>}
    </Card>
  );
}

function FileCard({ file: f, onSave }: { file: AgentInstructionFile; onSave: (c: string) => Promise<boolean> }) {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  const base = f.path.split(/[\\/]/).pop() || f.path;
  const name = /[\\/]\.claude[\\/]CLAUDE\.md$/.test(f.path) && f.scope === "project" ? ".claude/CLAUDE.md" : base;
  const lines = f.content ? f.content.split("\n").length : 0;
  return (
    <Card open={open || editing} onToggle={() => { if (!editing) setOpen(o => !o); }}
      head={name}
      chips={<span className={`mm-chip is-${f.scope}`}>{f.scope === "user" ? "All projects" : "This project"}</span>}
      sub={<span className="mm-card__meta">{tilde(f.path)} · {lines} {lines === 1 ? "line" : "lines"}{f.modified ? ` · ${ago(f.modified)}` : ""}</span>}
      actions={f.truncated ? undefined : <EditBtn onClick={() => { setEditing(true); setOpen(true); }} />}>
      {editing ? (
        <TextEditor value={f.content} rows={16} mono onCancel={() => setEditing(false)}
          onSave={async v => { const ok = await onSave(v); if (ok) setEditing(false); return ok; }} />
      ) : (
        <div className="mm-md"><MarkdownBody text={f.content || "_Empty_"} /></div>
      )}
      {!editing && f.truncated && <div className="mm-path">{TOO_LONG}</div>}
    </Card>
  );
}

/** A title and a note: a new memory, or one being edited. ⌘↵ saves, Esc cancels. */
function NoteEditor({ title, content, autoFocus, onCancel, onSave }: {
  title: string; content: string; autoFocus?: boolean; onCancel: () => void; onSave: (t: string, c: string) => Promise<boolean>;
}) {
  const [t, setT] = useState(title);
  const [c, setC] = useState(content);
  const [busy, setBusy] = useState(false);
  const can = !!t.trim() && !!c.trim() && !busy;
  const save = async () => { if (!can) return; setBusy(true); await onSave(t.trim(), c.trim()); setBusy(false); };
  return (
    <div className="mm-edit" onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); onCancel(); } }}>
      <input className="mm-edit__title" value={t} onChange={e => setT(e.target.value)} placeholder="Title" autoFocus={autoFocus} spellCheck={false} />
      <textarea className="mm-edit__text" value={c} onChange={e => setC(e.target.value)} rows={4}
        placeholder="What should the agent remember?"
        onKeyDown={e => { if ((e.metaKey || e.ctrlKey) && e.key === "Enter") { e.preventDefault(); void save(); } }} />
      <div className="mm-edit__bar">
        <span className="mm-edit__hint">{formatShortcut(["Mod", "Enter"])} to save</span>
        <button type="button" className="sd-btn" onClick={onCancel}>Cancel</button>
        <button type="button" className="sd-btn is-primary" onClick={save} disabled={!can}>{busy ? "Saving…" : "Save"}</button>
      </div>
    </div>
  );
}

/** A file's text being edited in place. */
function TextEditor({ value, rows, mono, onCancel, onSave }: {
  value: string; rows: number; mono?: boolean; onCancel: () => void; onSave: (v: string) => Promise<boolean>;
}) {
  const [v, setV] = useState(value);
  const [busy, setBusy] = useState(false);
  const save = async () => { if (busy) return; setBusy(true); await onSave(v); setBusy(false); };
  return (
    <div className="mm-edit is-file" onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); onCancel(); } }}>
      <textarea className={`mm-edit__text${mono ? " is-mono" : ""}`} value={v} autoFocus rows={rows} spellCheck={false}
        onChange={e => setV(e.target.value)}
        onKeyDown={e => { if ((e.metaKey || e.ctrlKey) && e.key === "Enter") { e.preventDefault(); void save(); } }} />
      <div className="mm-edit__bar">
        <span className="mm-edit__hint">{formatShortcut(["Mod", "Enter"])} to save</span>
        <button type="button" className="sd-btn" onClick={onCancel}>Cancel</button>
        <button type="button" className="sd-btn is-primary" onClick={save} disabled={busy || v === value}>{busy ? "Saving…" : "Save"}</button>
      </div>
    </div>
  );
}
