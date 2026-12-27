import { useState, useEffect, useRef, useCallback, useMemo } from "react";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import {
  Search, Square, Send,
  LayoutGrid, StopCircle, Plus, Zap, Repeat, Plug, Library,
  MessageSquareX, PanelLeft, Settings, Sun, Moon, Monitor,
  ChevronRight, Map as MapIcon, MessageSquare,
} from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { useFleetView } from "@/lib/fleet-nav";
import { AgentStatusIcon } from "@/components/layout/sidebar";
import { folderName } from "@/lib/utils";
import { wsManager } from "@/services/ws-manager";
import { useThemeStore } from "@/stores/theme-store";
import { formatShortcut, shortcutLabel } from "@/lib/keyboard-shortcuts";

// ─── Types ────────────────────────────────────────────────────────────────────

interface BaseCommand {
  id: string;
  title: string;
  description?: string;
  section: string;
  shortcut?: string;
  icon: React.ElementType;
  iconColor?: string;
  danger?: boolean;
  /** a session's row: its status ring stands in for the icon */
  status?: string;
  /** shown only once something is typed (per-agent stop / dispatch) */
  searchOnly?: boolean;
}

interface ActionCommand extends BaseCommand {
  kind: "action";
  execute: () => void;
}

interface DispatchCommand extends BaseCommand {
  kind: "dispatch";
  sessionId: string;
  agentName: string;
}

type Command = ActionCommand | DispatchCommand;

// ─── Props ────────────────────────────────────────────────────────────────────

interface Props {
  open: boolean;
  onClose: () => void;
  onAction: (action: string) => void;
}

// ─── Tiny fuzzy match — checks if all query chars appear in order ─────────────

function fuzzyMatch(text: string, query: string): boolean {
  if (!query) return true;
  const t = text.toLowerCase();
  const q = query.toLowerCase();
  // Fast path: substring
  if (t.includes(q)) return true;
  // Fuzzy path: chars in order
  let qi = 0;
  for (let i = 0; i < t.length && qi < q.length; i++) {
    if (t[i] === q[qi]) qi++;
  }
  return qi === q.length;
}

// ─── Component ────────────────────────────────────────────────────────────────

export function CommandPalette({ open, onClose, onAction }: Props) {
  const [query, setQuery]           = useState("");
  const [cursor, setCursor]         = useState(0);
  const [dispatchCmd, setDispatchCmd] = useState<DispatchCommand | null>(null);
  const [taskText, setTaskText]     = useState("");
  const [dispatching, setDispatching] = useState(false);

  const inputRef     = useRef<HTMLInputElement>(null);
  const taskInputRef = useRef<HTMLInputElement>(null);
  const listRef      = useRef<HTMLDivElement>(null);

  // Store state
  const {
    sessions,
    setActiveSession,
    setMainView,
    toggleSidebar,
    toggleFleetAutoMode,
    fleetAutoMode,
  } = useAppStore();

  const { mode, cycleMode } = useThemeStore();

  // ─── Build command list ───────────────────────────────────────────────────

  const staffSessionId = useAppStore(s => s.staffSessionId);
  const fleetView = useFleetView(v => v.view);
  const setFleetView = useFleetView(v => v.setView);

  const commands = useMemo((): Command[] => {
    const cmds: Command[] = [];
    const go = (view: "fleet" | "workflows" | "marketplace") => () => { setMainView(view); setActiveSession(null); onClose(); };

    // ── Sessions: the agents you can go to, those waiting on you first.
    // Fleet's own session is the Fleet page, and drafts aren't agents yet.
    const agents = sessions.filter(x =>
      x.id !== staffSessionId
      && !(x as typeof x & { archived_at?: string | null }).archived_at
      && (x.title || "").trim() !== "New chat");
    const waits = (x: typeof agents[number]) => x.status === "waiting" || x.status === "error";
    for (const session of [...agents.filter(waits), ...agents.filter(x => !waits(x))]) {
      const where = [folderName(session.project_path), session.worktree_branch].filter(Boolean).join(" · ");
      cmds.push({
        kind: "action",
        id: `open-${session.id}`,
        section: waits(session) ? "Waiting on you" : "Sessions",
        icon: Square,
        status: session.status,
        title: session.title || "Session",
        description: where,
        execute: () => { setMainView("fleet"); setActiveSession(session.id); onClose(); },
      });
    }
    // per agent, once you search: send it a task, stop it
    for (const session of agents) {
      cmds.push({
        kind: "dispatch",
        id: `dispatch-${session.id}`,
        section: "Agents",
        icon: Send,
        title: `Send a task to ${session.title}…`,
        description: "Straight to this agent",
        sessionId: session.id,
        agentName: session.title,
        searchOnly: true,
      });
      if (session.status === "running") {
        cmds.push({
          kind: "action",
          id: `stop-${session.id}`,
          section: "Agents",
          icon: Square,
          title: `Stop ${session.title}`,
          description: "Abort what it's running",
          danger: true,
          searchOnly: true,
          execute: () => { wsManager.abort(session.id); onClose(); },
        });
      }
    }

    // ── Go to: the sidebar's pages
    cmds.push({ kind: "action", id: "go-fleet", section: "Go to", icon: LayoutGrid, title: "Fleet", shortcut: formatShortcut(["Mod", "1"]), execute: go("fleet") });
    cmds.push({ kind: "action", id: "go-routines", section: "Go to", icon: Repeat, title: "Routines", shortcut: formatShortcut(["Mod", "2"]), execute: go("workflows") });
    cmds.push({ kind: "action", id: "go-plugins", section: "Go to", icon: Plug, title: "Plugins", execute: go("marketplace") });
    cmds.push({ kind: "action", id: "go-library", section: "Go to", icon: Library, title: "Library", execute: () => { onClose(); window.dispatchEvent(new Event("fleet:open-library")); } });
    cmds.push({ kind: "action", id: "open-settings", section: "Go to", icon: Settings, title: "Settings", shortcut: formatShortcut(["Mod", ","]), execute: () => { onClose(); onAction("settings"); } });

    // ── Create
    cmds.push({ kind: "action", id: "fleet-new-agent", section: "Create", icon: Plus, title: "New session", shortcut: shortcutLabel("new-draft"), description: "Start an agent on a task", execute: () => { onClose(); onAction("new-agent"); } });

    // ── View
    cmds.push({
      kind: "action", id: "view-switch", section: "View",
      icon: fleetView === "map" ? MessageSquare : MapIcon,
      title: fleetView === "map" ? "Chat view" : "Map view",
      description: fleetView === "map" ? "Talk to Fleet without the map" : "See the fleet as a map",
      execute: () => { setFleetView(fleetView === "map" ? "chat" : "map"); setMainView("fleet"); setActiveSession(null); onClose(); },
    });
    cmds.push({ kind: "action", id: "toggle-sidebar", section: "View", icon: PanelLeft, title: "Toggle sidebar", shortcut: formatShortcut(["Mod", "B"]), execute: () => { toggleSidebar(); onClose(); } });
    cmds.push({
      kind: "action", id: "toggle-theme", section: "View",
      icon: mode === "light" ? Sun : mode === "dark" ? Moon : Monitor,
      title: "Switch theme",
      description: `Now ${mode === "system" ? "System" : mode === "dark" ? "Dark" : "Light"} · System → Light → Dark`,
      execute: () => { cycleMode(); onClose(); },
    });

    // ── Fleet
    cmds.push({
      kind: "action", id: "toggle-auto-mode", section: "Fleet", icon: Zap,
      title: fleetAutoMode ? "Turn off Auto mode" : "Turn on Auto mode",
      description: "Fleet takes incoming tasks on its own",
      execute: () => { toggleFleetAutoMode(); onClose(); },
    });
    const runningSessions = agents.filter(x => x.status === "running");
    if (runningSessions.length > 0) {
      cmds.push({
        kind: "action", id: "stop-all", section: "Fleet", icon: StopCircle,
        title: "Stop all agents",
        description: `${runningSessions.length} running`,
        danger: true,
        execute: () => { for (const x of runningSessions) wsManager.abort(x.id); onClose(); },
      });
    }
    cmds.push({
      kind: "action", id: "clear-chat", section: "Fleet", icon: MessageSquareX,
      title: "Clear chat", description: "This conversation's history",
      execute: () => { window.dispatchEvent(new Event("fleet:clear-chat")); onClose(); },
    });

    return cmds;
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessions, fleetAutoMode, mode, staffSessionId, fleetView]);

  // ─── Filtered + sectioned list ────────────────────────────────────────────

  const filtered = useMemo(() => {
    if (!query.trim()) return commands.filter(c => !c.searchOnly);
    return commands.filter(c =>
      fuzzyMatch(c.title, query) ||
      (c.description ? fuzzyMatch(c.description, query) : false)
    );
  }, [commands, query]);

  const sections = useMemo(() => {
    const map = new Map<string, Command[]>();
    for (const cmd of filtered) {
      const list = map.get(cmd.section) ?? [];
      list.push(cmd);
      map.set(cmd.section, list);
    }
    return Array.from(map.entries()).map(([label, items]) => ({ label, items }));
  }, [filtered]);

  // Clamp cursor when filtered list changes
  useEffect(() => {
    setCursor(c => Math.min(c, Math.max(filtered.length - 1, 0)));
  }, [filtered.length]);

  // ─── Open / close reset ───────────────────────────────────────────────────

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setCursor(0);
    setDispatchCmd(null);
    setTaskText("");
    setDispatching(false);
    const t = setTimeout(() => inputRef.current?.focus(), 30);
    return () => clearTimeout(t);
  }, [open]);

  // Focus task input when dispatch mode activates
  useEffect(() => {
    if (!dispatchCmd) return;
    const t = setTimeout(() => taskInputRef.current?.focus(), 30);
    return () => clearTimeout(t);
  }, [dispatchCmd]);

  // Scroll highlighted row into view
  useEffect(() => {
    const list = listRef.current;
    if (!list) return;
    const active = list.querySelector<HTMLElement>(".cp-active");
    if (active) active.scrollIntoView({ block: "nearest" });
  }, [cursor]);

  // ─── Execute a command ────────────────────────────────────────────────────

  const executeCommand = useCallback((cmd: Command) => {
    if (cmd.kind === "dispatch") {
      setDispatchCmd(cmd);
      return;
    }
    cmd.execute();
  }, []);

  const handleDispatchSend = useCallback(async () => {
    if (!dispatchCmd || !taskText.trim()) return;
    setDispatching(true);
    try {
      await wsManager.send(dispatchCmd.sessionId, taskText.trim());
    } finally {
      setDispatching(false);
      setDispatchCmd(null);
      setTaskText("");
      onClose();
    }
  }, [dispatchCmd, taskText, onClose]);

  // ─── Global keyboard shortcuts ────────────────────────────────────────────

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      // Toggle open/close
      if ((e.metaKey || e.ctrlKey) && e.key === "k") {
        e.preventDefault();
        if (open) onClose(); else onAction("open");
        return;
      }
      if (!open) return;

      if (e.key === "Escape") {
        // Claim it: closing must not also stop a stream or deny a card.
        claimEscape(e);
        if (dispatchCmd) { setDispatchCmd(null); setTaskText(""); }
        else onClose();
        return;
      }

      if (dispatchCmd) {
        // In dispatch sub-input mode: Enter sends
        if (e.key === "Enter") { e.preventDefault(); handleDispatchSend(); }
        return;
      }

      if (e.key === "ArrowDown") {
        e.preventDefault();
        setCursor(c => Math.min(c + 1, filtered.length - 1));
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setCursor(c => Math.max(c - 1, 0));
      } else if (e.key === "Enter") {
        e.preventDefault();
        if (filtered[cursor]) executeCommand(filtered[cursor]);
      }
    };

    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [open, onClose, onAction, cursor, filtered, executeCommand, dispatchCmd, handleDispatchSend]);

  if (!open) return null;

  let globalIdx = -1;
  const k = (key: string) => <kbd className="fr-kbd">{key}</kbd>;

  // The map's palette (components/fleet/fleet-tools.tsx, .fr-pal in
  // globals.css), over the whole window: one line a row, a session's status
  // ring and where it runs, the keys at the row's end.
  return (
    <div className="cp-scrim" onMouseDown={e => { if (e.target === e.currentTarget) onClose(); }}>
      {/* aria-modal makes Escape-to-stop leave this Escape alone even though
          this listener runs after the chat's: it re-registers every time the
          palette opens. */}
      <div className="fr-pal cp-pal" role="dialog" aria-modal="true" aria-label="Command palette">
        <div className="fr-pal-in">
          <Search size={15} />
          <input ref={inputRef} value={query} spellCheck={false}
            onChange={e => { setQuery(e.target.value); setCursor(0); }}
            placeholder="Find a session or run a command…" />
          {k("esc")}
        </div>

        {/* sending a task to one agent: its own field under the search */}
        {dispatchCmd && (
          <div className="cp-dispatch">
            <Send size={13} />
            <span className="cp-dispatch-to">{dispatchCmd.agentName}</span>
            <input ref={taskInputRef} value={taskText} disabled={dispatching}
              onChange={e => setTaskText(e.target.value)}
              onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); void handleDispatchSend(); } }}
              placeholder={`A task for ${dispatchCmd.agentName}…`} />
            <button type="button" onClick={() => void handleDispatchSend()} disabled={!taskText.trim() || dispatching}>
              {dispatching ? "Sending…" : <>Send {k("↵")}</>}
            </button>
          </div>
        )}

        <div ref={listRef} className="fr-pal-list">
          {sections.length === 0 && <div className="fr-pal-empty">Nothing matches “{query}”</div>}
          {sections.map(({ label, items }) => (
            <div key={label} className="fr-pal-sec">
              <div className="fr-pal-h">{label}</div>
              {items.map(cmd => {
                const Icon = cmd.icon;
                globalIdx++;
                const idx = globalIdx;
                const on = !dispatchCmd && cursor === idx;
                return (
                  <button key={cmd.id} type="button"
                    className={`fr-pal-row${on ? " is-on cp-active" : ""}${cmd.danger ? " is-danger" : ""}`}
                    onMouseMove={() => { if (!dispatchCmd && cursor !== idx) setCursor(idx); }}
                    onClick={() => executeCommand(cmd)}>
                    <span className="fr-pal-ic">
                      {cmd.status ? <AgentStatusIcon status={cmd.status} size={12} /> : <Icon size={14} strokeWidth={1.75} />}
                    </span>
                    <span className="fr-pal-t">{cmd.title}</span>
                    <span className="fr-pal-sub">{cmd.description}</span>
                    {cmd.kind === "dispatch" ? (
                      <span className="fr-pal-key"><ChevronRight size={13} /></span>
                    ) : on && cmd.status ? (
                      <span className="fr-pal-hint">{k("↵")} open</span>
                    ) : cmd.shortcut ? (
                      <span className="fr-pal-key">{k(cmd.shortcut)}</span>
                    ) : null}
                  </button>
                );
              })}
            </div>
          ))}
        </div>

        <div className="fr-pal-foot">
          <span>{k("↑")}{k("↓")} move</span>
          <span>{k("↵")} {dispatchCmd ? "send" : "run"}</span>
          <span>{k("esc")} {dispatchCmd ? "back" : "close"}</span>
          <span className="r">
            {dispatchCmd ? `Sending to ${dispatchCmd.agentName}`
              : query.trim() ? `${filtered.length} result${filtered.length === 1 ? "" : "s"}`
              : "Type to send a task to an agent or stop one"}
          </span>
        </div>
      </div>
    </div>
  );
}

// ─── Hook ─────────────────────────────────────────────────────────────────────

/**
 * Convenience hook for imperative open/close/toggle of the command palette.
 * The palette state lives in App.tsx; this hook fires custom events that
 * bubble up to the App-level handler so no prop drilling is required from
 * deeply nested components.
 */
export function useCommandPalette() {
  const open   = useCallback(() => window.dispatchEvent(new CustomEvent("fleet:cmd-palette", { detail: { action: "open" } })), []);
  const close  = useCallback(() => window.dispatchEvent(new CustomEvent("fleet:cmd-palette", { detail: { action: "close" } })), []);
  const toggle = useCallback(() => window.dispatchEvent(new CustomEvent("fleet:cmd-palette", { detail: { action: "toggle" } })), []);
  return { open, close, toggle };
}
