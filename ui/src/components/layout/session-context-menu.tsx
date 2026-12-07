/**
 * Right-click menu for a session row (the sidebar's, the Fleet panel's).
 *
 * The account menu's rows on the chat input's surface: 30pt rows in words
 * with the key that does the same at
 * their end, hairline separators, the destructive row last in red. Submenus
 * (Open in, Export) open in place, as the account menu's Appearance does.
 * While it is open the letters work: P pins, R renames, F forks, A archives,
 * D deletes, S stops.
 *
 * Every action prop is optional. A surface wires the ones it can drive
 * correctly and omits the rest; those rows simply do not appear.
 */
import { useEffect, useState } from "react";
import { ChevronLeft, ChevronRight, Check } from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { exportChat } from "@/lib/export-chat";
import { apiFetch } from "@/lib/api";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import type { Session } from "@/types/session";

interface DetectedEditor { id: string; label: string }

/** Elements that take typing. */
const FIELD = "input, textarea, select, [contenteditable]:not([contenteditable='false'])";

export function SessionContextMenu({ x, y, menuRef, session, onClose, onOpen, onPin, onFork, onStop, onRestart, onReset, onDelete, onArchive, nested, onRename, onOpenPR, onFeedback, onClear }: {
  x: number; y: number; menuRef: React.RefObject<HTMLDivElement | null>;
  session: Session; onClose: () => void;
  onOpen?: () => void;
  onPin?: () => void; onFork?: () => void;
  onStop?: () => void; onRestart?: () => void; onReset?: () => void; onDelete?: () => void;
  onArchive?: () => void;
  /** the session's nested sessions and sub-agents: how many, whether they
   *  show, and the switch */
  nested?: { count: number; hidden: boolean; toggle: () => void };
  /** rename in place (the chat header's title) instead of asking in a prompt */
  onRename?: () => void;
  /** the session's pull request, when it has one */
  onOpenPR?: () => void;
  onFeedback?: () => void;
  /** clear the chat's messages (not offered on a conversation mirrored from a terminal) */
  onClear?: () => void;
}) {
  const updateSession = useAppStore(s => s.updateSession);
  const [page, setPage] = useState<"main" | "open" | "export">("main");
  const [editors, setEditors] = useState<DetectedEditor[] | null>(null);

  const folder = session.worktree_path || session.project_path;
  useEffect(() => {
    if (page !== "open" || editors) return;
    window.fleetify?.detectEditors?.()
      .then(r => setEditors(r.editors ?? []))
      .catch(() => setEditors([]));
  }, [page, editors]);

  const doRename = onRename ?? (() => {
    const n = prompt("Rename:", session.title);
    if (n) {
      apiFetch(`/api/sessions/${session.id}`, { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ title: n }) })
        .then(() => updateSession(session.id, { title: n }));
    }
  });
  const doExport = (format: "md" | "json") => {
    const msgs = useChatStore.getState().sessions[session.id]?.messages ?? [];
    exportChat({ title: session.title, sessionId: session.id, messages: msgs, format });
  };
  const isActive = ["running", "waiting", "starting"].includes(session.status);
  const run = (fn?: () => void) => () => { onClose(); fn?.(); };

  // the letters, while the menu is open. On document, with the Escape that closes it claimed: that Escape
  // must not also stop a stream or deny a permission card (those listen on window, which runs after).
  useEffect(() => {
    const keys: Record<string, (() => void) | undefined> = {
      p: onPin, r: doRename, f: onFork, a: onArchive, d: onDelete, s: isActive ? onStop : undefined, g: onOpenPR,
    };
    const onKey = (e: KeyboardEvent) => {
      // a key the IME is composing with is the IME's
      if (e.metaKey || e.ctrlKey || e.altKey || e.isComposing) return;
      if (e.key === "Escape") { claimEscape(e); if (page !== "main") setPage("main"); else onClose(); return; }
      // A letter typed in a field is the field's. The chat title's chevron opens the menu without taking
      // focus, so the composer can still have it: typing "add…" there must not archive the session.
      if (e.target instanceof Element && e.target.closest(FIELD)) return;
      const fn = page === "main" ? keys[e.key.toLowerCase()] : undefined;
      if (fn) { e.preventDefault(); onClose(); fn(); }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [page, onPin, onFork, onArchive, onDelete, onStop, isActive, onClose, onOpenPR, onRename]);

  // flip up near the window's bottom, left near its right edge
  const winH = typeof window !== "undefined" ? window.innerHeight : 800;
  const winW = typeof window !== "undefined" ? window.innerWidth : 1200;
  const menuH = 330;
  const top = Math.max(8, y + menuH > winH - 12 ? y - menuH : y);
  const left = Math.min(x, winW - 248);

  const row = (label: string, onClick: () => void, key?: string, extra?: { danger?: boolean; sub?: boolean; end?: React.ReactNode }) => (
    <button type="button" role="menuitem" className={`ctx-row${extra?.danger ? " is-danger" : ""}`} onClick={onClick}>
      <span className="ctx-row__label">{label}</span>
      {extra?.end}
      {key && <kbd className="ctx-row__key">{key}</kbd>}
      {extra?.sub && <ChevronRight size={14} className="ctx-row__chev" />}
    </button>
  );
  const sep = <div className="ctx-sep" role="separator" />;
  const back = (label: string) => (
    <button type="button" className="ctx-row ctx-row--back" onClick={() => setPage("main")}>
      <ChevronLeft size={15} /><span className="ctx-row__label">{label}</span>
    </button>
  );

  return (
    <div ref={menuRef} role="menu" className="ctx-menu" style={{ left, top }} onContextMenu={e => e.preventDefault()}>
      {page === "open" ? (
        <div className="ctx-page" key="open">
          {back("Open in")}
          {sep}
          {row("Finder", run(() => { if (folder) void window.electronAPI?.openPath?.(folder); }))}
          {editors === null
            ? <div className="ctx-note">Looking for editors…</div>
            : editors.map(ed => <span key={ed.id}>{row(ed.label, run(() => { if (folder) void window.fleetify?.openInEditor?.(ed.id, folder); }))}</span>)}
        </div>
      ) : page === "export" ? (
        <div className="ctx-page" key="export">
          {back("Export")}
          {sep}
          {row("Markdown", run(() => doExport("md")))}
          {row("JSON", run(() => doExport("json")))}
        </div>
      ) : (
        <div className="ctx-page" key="main">
          {onOpenPR && row("Open PR", run(onOpenPR), "G")}
          {onOpen && row("Open chat", run(onOpen))}
          {folder && row("Open in", () => setPage("open"), undefined, { sub: true })}
          {(onOpen || folder || onOpenPR) && sep}
          {onPin && row(session.pinned ? "Unpin" : "Pin", run(onPin), "P")}
          {row("Rename", run(doRename), "R")}
          {onFork && row("Fork", run(onFork), "F")}
          {nested && nested.count > 0 && row(nested.hidden ? "Show nested sessions" : "Hide nested sessions", run(nested.toggle), undefined,
            { end: <span className="ctx-row__note">{nested.count}</span> })}
          {row("Export", () => setPage("export"), undefined, { sub: true })}
          {onFeedback && row("Send feedback", run(onFeedback))}
          {(onStop || onRestart || onReset || onClear) && sep}
          {onClear && row("Clear chat", run(onClear))}
          {isActive && onStop && row("Stop agent", run(onStop), "S")}
          {onRestart && row("Restart agent", run(onRestart))}
          {onReset && row("Reset session", run(onReset))}
          {(onArchive || onDelete) && sep}
          {onArchive && row("Archive", run(onArchive), "A")}
          {onDelete && row("Delete", run(onDelete), "D", { danger: true })}
        </div>
      )}
    </div>
  );
}

/** A radio row for the list menu's pages: the label and a tick on the chosen one. */
export function CtxRadio({ label, on, onClick }: { label: string; on: boolean; onClick: () => void }) {
  return (
    <button type="button" role="menuitemradio" aria-checked={on} className="ctx-row" onClick={onClick}>
      <span className="ctx-row__label">{label}</span>
      {on && <Check size={14} className="ctx-row__tick" />}
    </button>
  );
}
