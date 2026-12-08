/**
 * The Terminal pane, as Claude's: the shell fills the pane, with no bar of
 * its own; its "…" sits in the panel's tab bar (PaneSlotContext). With more
 * than one shell open, a slim strip above them switches between them. The
 * menu opens a new terminal, switches, renames, clears, copies the output,
 * sets the font size, restarts and closes. Outside the tabbed panel (a lone
 * pane) the "Terminal" picker in a header opens the same menu. For a session
 * that runs on a server, each shell is a terminal on that server.
 */
import { useState, useEffect, useRef, useContext, useCallback, useMemo } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronLeft, ChevronRight, ChevronDown, MoreHorizontal, Plus, RotateCw, X } from "lucide-react";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { useActiveCwd } from "@/components/workspace/use-active-cwd";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { PaneHeader, PaneSlotContext } from "@/components/workspace/panes/pane-kit";
import { XtermShell, type XtermApi } from "@/components/workspace/xterm-shell";
import { useRunServer } from "@/components/workspace/use-run-server";
import { remoteTerminalSpawn } from "@/components/remote/remote-terminal-dialog";

interface Term { id: string; label: string; gen: number; exited?: boolean }
const FONT_KEY = "fleet:term-font";
const FONTS = [11, 12, 13, 14, 15, 16];
const readFont = () => { const n = Number(localStorage.getItem(FONT_KEY)); return FONTS.includes(n) ? n : 13; };

type Item = { label: string; run?: () => void; on?: boolean; note?: string; keys?: string; disabled?: boolean; danger?: boolean; page?: Item[] } | "sep";

/** A menu at a point, with pages; Escape steps back or closes, and is claimed so the chat beside keeps streaming. */
function TermMenu({ at, items, onClose }: { at: { top: number; left?: number; right?: number }; items: Item[]; onClose: () => void }) {
  const [stack, setStack] = useState<{ title: string; items: Item[] }[]>([]);
  const box = useRef<HTMLDivElement>(null);
  const depth = useRef(0);
  depth.current = stack.length;
  useEffect(() => {
    const down = (e: MouseEvent) => { if (box.current && !box.current.contains(e.target as Node)) onClose(); };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      claimEscape(e);
      if (depth.current) setStack(s => s.slice(0, -1)); else onClose();
    };
    document.addEventListener("mousedown", down);
    document.addEventListener("keydown", key);
    return () => { document.removeEventListener("mousedown", down); document.removeEventListener("keydown", key); };
  }, [onClose]);
  const page = stack[stack.length - 1];
  const list = page ? page.items : items;
  return createPortal(
    <div ref={box} role="menu" className="ctx-menu chat-panel-menu tm-menu" style={{ top: at.top, left: at.left, right: at.right }} onClick={e => e.stopPropagation()}>
      {page && (
        <>
          <button type="button" className="ctx-row tm-menu__back" onClick={() => setStack(s => s.slice(0, -1))}>
            <ChevronLeft size={14} /><span className="ctx-row__label">{page.title}</span>
          </button>
          <div className="ctx-sep" role="separator" />
        </>
      )}
      {list.map((it, i) => it === "sep"
        ? <div key={`s${i}`} className="ctx-sep" role="separator" />
        : (
          <button key={`${it.label}${i}`} type="button" role="menuitem" className={`ctx-row${it.danger ? " is-danger" : ""}`} disabled={it.disabled}
            onMouseDown={e => e.preventDefault()}
            onClick={() => { if (it.page) { const sub = it.page; setStack(s => [...s, { title: it.label, items: sub }]); return; } onClose(); it.run?.(); }}>
            <span className="ctx-row__label">{it.label}</span>
            {it.on && <Check size={15} className="tm-menu__tick" />}
            {it.note && <span className="ctx-row__note">{it.note}</span>}
            {it.keys && <span className="tm-menu__keys">{it.keys}</span>}
            {it.page && <ChevronRight size={14} className="tm-menu__chev" />}
          </button>
        ))}
    </div>,
    document.body,
  );
}

/** Exported for tests. */
export function TerminalView() {
  const requestClose = useContext(PaneCloseContext);
  const slot = useContext(PaneSlotContext);
  // The shell opens where the agent works: the session's worktree, else its folder, else $HOME.
  const activeCwd = useActiveCwd();
  // A session that runs on a server: its shells open on the server, in
  // place of a local shell in a folder that isn't on this machine.
  const runServer = useRunServer();
  const serverSpawn = useMemo(
    () => (runServer ? remoteTerminalSpawn({ connectionId: runServer.connectionId, server: runServer.name, purpose: "shell" }) : undefined),
    [runServer],
  );

  // One entry per shell. Only the active one shows; the others stay mounted, hidden, so their PTY and scrollback survive.
  const [terms, setTerms] = useState<Term[]>([{ id: "t1", label: "Terminal 1", gen: 0 }]);
  const [activeId, setActiveId] = useState("t1");
  const [menuAt, setMenuAt] = useState<{ top: number; left?: number; right?: number } | null>(null);
  const [renaming, setRenaming] = useState<{ id: string; value: string } | null>(null);
  const [font, setFont] = useState(readFont);
  const renameRef = useRef<HTMLInputElement>(null);
  const apis = useRef<Record<string, React.MutableRefObject<XtermApi | null>>>({});
  const apiOf = (id: string) => (apis.current[id] ??= { current: null });
  useEffect(() => { if (renaming) { renameRef.current?.focus(); renameRef.current?.select(); } }, [renaming]);

  const active = terms.find(t => t.id === activeId) ?? terms[0]!;
  const focusActive = useCallback((id?: string) => { requestAnimationFrame(() => apis.current[id ?? activeId]?.current?.focus()); }, [activeId]);

  const addTerminal = () => {
    const id = `t${Date.now()}`;
    setTerms(t => {
      let n = t.length + 1;
      while (t.some(x => x.label === `Terminal ${n}`)) n++;
      return [...t, { id, label: `Terminal ${n}`, gen: 0 }];
    });
    setActiveId(id);
    focusActive(id);
  };
  const closeTerminal = (id: string) => {
    setTerms(t => {
      const next = t.filter(x => x.id !== id);
      if (next.length === 0) {
        // the last shell closed takes the Terminal view with it
        requestClose?.("terminal");
        return [{ id: "t1", label: "Terminal 1", gen: 0 }];
      }
      if (id === activeId) {
        const i = t.findIndex(x => x.id === id);
        const cur = next[Math.min(i, next.length - 1)];
        if (cur) setActiveId(cur.id);
      }
      return next;
    });
    delete apis.current[id];
  };
  const restart = (id: string) => setTerms(t => t.map(x => (x.id === id ? { ...x, gen: x.gen + 1, exited: false } : x)));
  const commitRename = () => {
    if (!renaming) return;
    const v = renaming.value.trim();
    if (v) setTerms(list => list.map(x => (x.id === renaming.id ? { ...x, label: v } : x)));
    setRenaming(null);
  };
  const pickFont = (n: number) => { setFont(n); try { localStorage.setItem(FONT_KEY, String(n)); } catch { /* private mode */ } };
  const api = () => apis.current[activeId]?.current;

  const openMenu = (e: React.MouseEvent<HTMLElement>, align: "left" | "right") => {
    if (menuAt) { setMenuAt(null); return; }
    const r = e.currentTarget.getBoundingClientRect();
    setMenuAt(align === "right" ? { top: r.bottom + 6, right: window.innerWidth - r.right } : { top: r.bottom + 6, left: r.left });
  };

  const items: Item[] = [
    { label: "New terminal", keys: "⌃⇧`", run: addTerminal },
    ...(terms.length > 1
      ? (["sep" as const, ...terms.map<Item>(t => ({ label: t.label, on: t.id === activeId, run: () => { setActiveId(t.id); focusActive(t.id); } }))])
      : []),
    "sep",
    { label: "Rename terminal", run: () => setRenaming({ id: active.id, value: active.label }) },
    { label: "Clear", keys: "⌘K", run: () => { api()?.clear(); focusActive(); } },
    { label: "Select all", run: () => { api()?.selectAll(); focusActive(); } },
    { label: "Copy all output", run: () => { const t = api()?.text(); if (t) void navigator.clipboard?.writeText(t).catch(() => {}); } },
    "sep",
    { label: "Font size", note: `${font} pt`, page: FONTS.map(n => ({ label: `${n} pt${n === 13 ? " (default)" : ""}`, on: font === n, run: () => pickFont(n) })) },
    { label: "Restart terminal", run: () => restart(active.id) },
    { label: "Reveal folder in Finder", disabled: !activeCwd || !!runServer, run: () => { if (activeCwd && !runServer) void window.electronAPI?.showItemInFolder?.(activeCwd).catch(() => {}); } },
    "sep",
    { label: terms.length > 1 ? "Close terminal" : "Close", danger: true, run: () => closeTerminal(active.id) },
  ];

  const onKey = (e: React.KeyboardEvent) => {
    // ⌃⇧` opens another terminal, as in VS Code
    if (e.ctrlKey && e.shiftKey && (e.key === "`" || e.key === "~" || e.code === "Backquote")) { e.preventDefault(); e.stopPropagation(); addTerminal(); }
  };

  const renameField = (cls: string) => (
    <input ref={renameRef} className={cls} value={renaming?.value ?? ""} aria-label="Terminal name"
      onChange={e => setRenaming(r => (r ? { ...r, value: e.target.value } : r))}
      onBlur={commitRename}
      onKeyDown={e => {
        if (e.key === "Enter") { e.preventDefault(); e.currentTarget.blur(); }
        else if (e.key === "Escape") { e.preventDefault(); setRenaming(null); focusActive(); }
      }} />
  );

  // In the tabbed panel: the "…" goes to the tab bar; the strip shows only with two shells or more (or while renaming).
  const inTabs = !!slot;
  const showStrip = inTabs && (terms.length > 1 || !!renaming);

  return (
    <div className={`pk-tw-term tm${inTabs ? " is-tabs" : ""}`} onKeyDownCapture={onKey}>
      {slot && createPortal(
        <button type="button" className={`chat-head-btn${menuAt ? " is-on" : ""}`} title="Terminal options" aria-label="Terminal options" aria-haspopup="menu"
          onClick={e => openMenu(e, "right")}>
          <MoreHorizontal size={16} strokeWidth={1.75} />
        </button>,
        slot,
      )}

      {!inTabs && (
        <PaneHeader title={null} view="terminal" lead={
          <div className="pk-tw-lead">
            {renaming ? renameField("pk-tw-rename") : (
              <button type="button" className={`pk-tw-picker${menuAt ? " is-open" : ""}`} aria-expanded={!!menuAt} onClick={e => openMenu(e, "left")}>
                <span className="pk-tw-picker__label">{terms.length > 1 ? active.label : "Terminal"}</span>
                <ChevronDown size={12} className="pk-tw-picker__chev" />
              </button>
            )}
            <button type="button" className="pk-btn" title="New terminal" aria-label="New terminal" onMouseDown={e => e.preventDefault()} onClick={addTerminal}>
              <Plus size={14} />
            </button>
          </div>
        } />
      )}

      {showStrip && (
        <div className="tm-strip" role="tablist" aria-label="Terminals">
          {terms.map(t => (
            renaming?.id === t.id
              ? <span key={t.id} className="tm-chip is-on is-editing">{renameField("tm-chip__input")}</span>
              : (
                <div key={t.id} role="tab" tabIndex={0} aria-selected={t.id === activeId} className={`tm-chip${t.id === activeId ? " is-on" : ""}`}
                  title="Double-click to rename"
                  onClick={() => { setActiveId(t.id); focusActive(t.id); }}
                  onDoubleClick={() => setRenaming({ id: t.id, value: t.label })}
                  onKeyDown={e => { if (e.key === "Enter") { setActiveId(t.id); focusActive(t.id); } }}>
                  <span className={`tm-chip__dot${t.exited ? " is-off" : ""}`} />
                  <span className="tm-chip__label">{t.label}</span>
                  {terms.length > 1 && (
                    <button type="button" className="tm-chip__x" title="Close terminal" aria-label={`Close ${t.label}`}
                      onMouseDown={e => e.preventDefault()} onClick={e => { e.stopPropagation(); closeTerminal(t.id); }}>
                      <X size={11} />
                    </button>
                  )}
                </div>
              )
          ))}
          <button type="button" className="tm-strip__add" title="New terminal (⌃⇧`)" aria-label="New terminal" onMouseDown={e => e.preventDefault()} onClick={addTerminal}>
            <Plus size={13} />
          </button>
        </div>
      )}

      <div className="pk-tw-shells">
        {terms.map(t => (
          <div key={`${t.id}:${t.gen}`} className="pk-tw-shell" style={{ display: t.id === activeId ? "block" : "none" }}>
            <XtermShell key={serverSpawn && runServer ? `server:${runServer.connectionId}` : "local"}
              cwd={serverSpawn ? undefined : activeCwd} spawn={serverSpawn} fontSize={font} apiRef={apiOf(t.id)}
              onExit={() => setTerms(list => list.map(x => (x.id === t.id ? { ...x, exited: true } : x)))} />
            {t.exited && (
              <button type="button" className="tm-restart" onClick={() => { restart(t.id); focusActive(t.id); }}>
                <RotateCw size={13} strokeWidth={2} /> Restart terminal
              </button>
            )}
          </div>
        ))}
      </div>

      {menuAt && <TermMenu at={menuAt} items={items} onClose={() => setMenuAt(null)} />}
    </div>
  );
}

export function TermActionBtn({
  title, onClick, disabled, children,
}: {
  title: string;
  onClick?: () => void;
  disabled?: boolean;
  children: React.ReactNode;
}) {
  // the pane kit's icon button (pane-kit.tsx PaneBtn), kept under this name for the panes that import it
  return (
    <button type="button" className="pk-btn" title={title} aria-label={title} disabled={disabled}
      onClick={disabled ? undefined : onClick} onMouseDown={e => e.preventDefault()}>
      {children}
    </button>
  );
}
