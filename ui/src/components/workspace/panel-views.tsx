/**
 * The workspace panel's views, as one list: the chat header's panel menu and
 * the empty panel's launcher both show it, as Claude's side pane does, each
 * row with what its view has going on (the branch's diff, a dev server, the
 * sub-agents at work) and its key.
 */
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useAppStore, type WorkspaceView } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { useDevServerStore } from "@/stores/dev-server-store";
import { useGitContext } from "@/lib/git-context";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { useBrowserPage } from "@/lib/browser-page";
import { usePaneSessionId, useIsInPane } from "@/components/chat/pane-session-context";
import { isViewSelectable } from "@/components/workspace/view-gate";
import { FileDiff, Globe, FolderOpen, Terminal as TerminalIcon, ListTodo, Layers, Sparkles, Check, Plus, MessagesSquare } from "lucide-react";
import { claimEscape } from "@/hooks/use-escape-to-stop";

export interface PanelView {
  id: WorkspaceView;
  label: string;
  Icon: React.ComponentType<{ size: number; strokeWidth?: number }>;
  /** platform-neutral key tokens, drawn per OS by formatShortcut() */
  shortcut?: string[];
}

/** Claude's order: what changed first, then what runs, then the folder. The Agent view joins on Fleet's map. */
export const PANEL_VIEWS: PanelView[] = [
  { id: "diff",     label: "Changes",  Icon: FileDiff,     shortcut: ["Shift", "Mod", "D"] },
  { id: "browser",  label: "Browser",  Icon: Globe,        shortcut: ["Shift", "Mod", "P"] },
  { id: "files",    label: "Files",    Icon: FolderOpen,   shortcut: ["Shift", "Mod", "F"] },
  { id: "terminal", label: "Terminal", Icon: TerminalIcon, shortcut: ["Ctrl", "`"] },
  { id: "tasks",    label: "Tasks",    Icon: ListTodo },
  { id: "memories", label: "Memories", Icon: Layers },
  { id: "side",     label: "Side chat", Icon: MessagesSquare, shortcut: ["Mod", ";"] },
];
export const AGENT_VIEW: PanelView = { id: "process", label: "Agent", Icon: Sparkles };

/** What each view has going on for `sessionId`: the diff against the base, the dev server, the sub-agents at work. */
export function usePanelNotes(sessionId: string | null): Partial<Record<WorkspaceView, React.ReactNode>> {
  const session = useAppStore(s => (sessionId ? s.sessions.find(x => x.id === sessionId) : undefined));
  const folder = session ? (session.worktree_path || session.project_path || null) : null;
  const streaming = useChatStore(s => (sessionId ? s.sessions[sessionId]?.isStreaming ?? false : false));
  const msgCount = useChatStore(s => (sessionId ? s.sessions[sessionId]?.messages.length ?? 0 : 0));
  const running = useChatStore(s => {
    const tasks = sessionId ? s.sessions[sessionId]?.subagentTasks : undefined;
    return tasks ? Object.values(tasks).filter(t => t.status === "running").length : 0;
  });
  const dev = useDevServerStore(s => (folder ? (s.byCwd[folder]?.manual ?? s.byCwd[folder]?.detected ?? null) : null));
  const git = useGitContext(folder, streaming ? -1 : msgCount);
  const notes: Partial<Record<WorkspaceView, React.ReactNode>> = {};
  if (git && (git.plus || git.minus)) notes.diff = <>
    {git.plus > 0 && <span className="pv-add">+{git.plus.toLocaleString()}</span>}
    {git.minus > 0 && <span className="pv-del">−{git.minus.toLocaleString()}</span>}
  </>;
  if (dev) notes.browser = dev.replace(/^https?:\/\//, "").replace(/\/$/, "");
  // the project's own name: a worktree's folder is named after the session's id
  const named = session?.project_path || folder;
  if (named) notes.files = named.replace(/\/+$/, "").split("/").pop();
  if (running) notes.tasks = `${running} running`;
  return notes;
}

/** The rows the panel menu and the launcher show for the session in view. */
export function usePanelRows(sessionId: string | null, withAgent = false) {
  const staffSessionId = useAppStore(s => s.staffSessionId);
  const notes = usePanelNotes(sessionId);
  const views = withAgent ? [...PANEL_VIEWS, AGENT_VIEW] : PANEL_VIEWS;
  return views.filter(v => isViewSelectable(v.id, sessionId, staffSessionId)).map(v => ({ ...v, note: notes[v.id] }));
}

/** One row: the icon, the label with its note, a tick when open, the key. */
export function PanelRow({ view, note, active, onPick, big }: { view: PanelView; note?: React.ReactNode; active?: boolean; onPick: () => void; big?: boolean }) {
  const { Icon } = view;
  return (
    <button type="button" role="menuitemcheckbox" aria-checked={!!active} className={big ? "pv-row" : "ctx-row pv-menu-row"}
      onClick={onPick} onMouseDown={(e) => e.preventDefault()}>
      <Icon size={big ? 17 : 15} strokeWidth={1.75} />
      <span className="pv-row__label">{view.label}{note != null && <span className="pv-row__note">{note}</span>}</span>
      {active && <Check size={14} className="ctx-row__tick" />}
      {view.shortcut && <kbd className="pv-row__key">{formatShortcut(view.shortcut)}</kbd>}
    </button>
  );
}

/** The empty panel: every view, ready to open, as Claude's side pane shows them. */
export function PanelLauncher() {
  const inPane = useIsInPane();
  const sid = usePaneSessionId();
  const activeId = useAppStore(s => s.activeSessionId);
  const sessionId = inPane ? sid : activeId;
  const rows = usePanelRows(sessionId ?? null);
  const open = (v: WorkspaceView) => {
    const st = useAppStore.getState();
    if (inPane && sid) st.paneAddWorkspaceView(sid, v);
    else st.addWorkspaceView(v);
  };
  return (
    <div className="pv-launch">
      <div className="pv-launch__list" role="menu" aria-label="Open in the panel">
        <div className="pv-launch__cap">Open in the panel</div>
        {rows.map(r => (
          <span key={r.id} className="pv-launch__item">
            {(r.id === "files" || r.id === "tasks") && <span className="pv-launch__sep" role="separator" />}
            <PanelRow view={r} note={r.note} onPick={() => open(r.id)} big />
          </span>
        ))}
      </div>
    </div>
  );
}

/** A pane header's "+": every view, to open another one beside this, the open ones ticked (a second click closes one). */
export function AddViewButton() {
  const inPane = useIsInPane();
  const sid = usePaneSessionId();
  const activeId = useAppStore(s => s.activeSessionId);
  const sessionId = inPane ? sid : activeId;
  const openViews = useAppStore(s => (inPane && sid ? s.paneWorkspaceViews[sid] ?? [] : s.openWorkspaceViews));
  const rows = usePanelRows(sessionId ?? null);
  const [at, setAt] = useState<{ top: number; right: number } | null>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  // the menu drops over the view in front, where a Browser page would cover it (the native webview paints above
  // the DOM): the page is tucked away while it is open (browser-page.ts)
  useEffect(() => {
    if (!at) return;
    useBrowserPage.getState().setOverlay(true);
    return () => useBrowserPage.getState().setOverlay(false);
  }, [at]);
  useEffect(() => {
    if (!at) return;
    const click = (e: MouseEvent) => { const t = e.target as Node; if (!btn.current?.contains(t) && !menu.current?.contains(t)) setAt(null); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { claimEscape(e); setAt(null); } };
    document.addEventListener("mousedown", click);
    document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", click); document.removeEventListener("keydown", esc); };
  }, [at]);
  const pick = (v: WorkspaceView) => {
    const st = useAppStore.getState();
    const isOpen = openViews.includes(v);
    if (inPane && sid) {
      if (isOpen) st.paneRemoveWorkspaceView(sid, v);
      else st.paneAddWorkspaceView(sid, v);
    } else if (isOpen) st.removeWorkspaceView(v);
    else st.addWorkspaceView(v);
    setAt(null);
  };
  return (
    <>
      <button ref={btn} type="button" className={`pk-btn${at ? " is-on" : ""}`} title="Open another view" aria-label="Open another view" aria-haspopup="menu"
        onMouseDown={e => e.preventDefault()}
        onClick={(e) => { if (at) { setAt(null); return; } const r = e.currentTarget.getBoundingClientRect(); setAt({ top: r.bottom + 4, right: window.innerWidth - r.right }); }}>
        <Plus size={14} />
      </button>
      {at && createPortal(
        <div ref={menu} role="menu" className="ctx-menu chat-panel-menu" style={{ top: at.top, right: at.right }}>
          {rows.map(r => <PanelRow key={r.id} view={r} note={r.note} active={openViews.includes(r.id)} onPick={() => pick(r.id)} />)}
        </div>,
        document.body,
      )}
    </>
  );
}
