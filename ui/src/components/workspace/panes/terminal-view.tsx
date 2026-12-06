/**
 * The Terminal pane: tabs of shell sessions in the active folder, with
 * rename, close and the session picker. For a session that runs on a
 * server, each shell is a terminal on that server.
 */
import { useState, useEffect, useRef, useContext, useMemo } from "react";
import { ChevronDown, X, Trash2, Check, Plus } from "lucide-react";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { useActiveCwd } from "@/components/workspace/use-active-cwd";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { SANS } from "@/components/workspace/typography";
import { XtermShell } from "@/components/workspace/xterm-shell";
import { useRunServer } from "@/components/workspace/use-run-server";
import { remoteTerminalSpawn } from "@/components/remote/remote-terminal-dialog";

/* ══════════════════════════════════════════════════════════
   TerminalView — agent-side terminal surface.

   Layout:

     ┌──────────────────────────────────────────────────────┐
     │ [Terminal] [+]              [×]│[⊟] [×]              │  44px tab/action bar
     ├──────────────────────────────────────────────────────┤
     │                                                      │
     │   $ command output …                                 │
     │                                                      │  flex:1 scroll surface
     │                                                      │
     └──────────────────────────────────────────────────────┘

   Tab bar mirrors the left sidebar's 44px header height for visual
   parity, so the chat-header / sidebar-header / panel-tab-strip all
   sit on the same row across the window. Tab pill uses the same
   --c-srf surface tokens the rest of the app uses for "active" chips,
   so theming follows automatically.

   Rendering of actual terminal output lands later — this iteration
   nails the chrome (tabs, actions, frame) and mounts a placeholder
   stream so the surface reads correctly at first paint.
   ══════════════════════════════════════════════════════════ */
/** Exported for tests. */
export function TerminalView() {
  const requestClose = useContext(PaneCloseContext);

  // Resolve the cwd the shell should open in. Preference order:
  //   1. The active session's worktree path  (per-PR isolated checkout)
  //   2. The active session's project path   (the repo root the user picked)
  //   3. undefined → main.cjs falls back to $HOME
  // This is what makes the terminal "open in the right place" — the
  // shell lands in the same directory the agent is editing in.
  const activeCwd = useActiveCwd();
  // A session that runs on a server: its shells open on the server, in
  // place of a local shell in a folder that isn't on this machine.
  const runServer = useRunServer();
  const serverSpawn = useMemo(
    () => (runServer ? remoteTerminalSpawn({ connectionId: runServer.connectionId, server: runServer.name, purpose: "shell" }) : undefined),
    [runServer],
  );

  // Session list — one entry per terminal. Only the active one is
  // visible at a time; the others stay mounted but hidden (display:
  // none) so their PTY + scrollback survive across switches. The
  // "Terminal N" pill in the header opens a dropdown to switch.
  const [terms, setTerms] = useState<{ id: string; label: string }[]>([
    { id: "t1", label: "Terminal 1" },
  ]);
  const [activeTermId, setActiveTermId] = useState("t1");
  const [pickerOpen, setPickerOpen] = useState(false);
  const pickerRef = useRef<HTMLDivElement>(null);
  // Inline rename state — when set, the trigger swaps to an <input>
  // bound to the named terminal. Enter/blur commits, Escape cancels.
  // Used because Electron's window.prompt is gated by default in the
  // renderer's contextIsolation settings and was no-op'ing here.
  const [renaming, setRenaming] = useState<{ id: string; value: string } | null>(null);
  const renameInputRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (renaming) renameInputRef.current?.focus();
  }, [renaming]);

  useEffect(() => {
    if (!pickerOpen) return;
    const onDoc = (e: MouseEvent) => {
      if (pickerRef.current && !pickerRef.current.contains(e.target as Node)) setPickerOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // Claim the key so closing the picker does nothing else: the chat
      // beside it keeps streaming. This document listener runs before its
      // window one.
      claimEscape(e);
      setPickerOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDoc);
      document.removeEventListener("keydown", onKey);
    };
  }, [pickerOpen]);

  const addTerminal = () => {
    const id = `t${Date.now()}`;
    setTerms(t => [...t, { id, label: `Terminal ${t.length + 1}` }]);
    setActiveTermId(id);
    setPickerOpen(false);
  };
  const closeTerminal = (id: string) => {
    setTerms(t => {
      const next = t.filter(x => x.id !== id);
      if (next.length === 0) {
        // Last terminal closed → drop the Terminal pane out of the
        // workspace grid. requestClose animates the pane removal.
        requestClose?.("terminal");
        return [{ id: "t1", label: "Terminal 1" }];
      }
      // If the active one is gone, fall back to the last remaining.
      if (id === activeTermId) {
        const cur = next[next.length - 1];
        if (cur) setActiveTermId(cur.id);
      }
      return next;
    });
  };

  const activeTerm = terms.find(t => t.id === activeTermId) ?? terms[0];

  return (
    <div style={{
      display: "flex", flexDirection: "column",
      height: "100%", minHeight: 0,
      background: "var(--sidebar)",
    }}>
      {/* ── Single toolbar — Cursor / VS Code terminal-strip shape.
          Left: drag handle + "Terminal N ⌄" picker + thin separator + "+"
          Right: "×" to drop the pane out of the workspace grid.
          No separate "Terminals" header row above this — the picker
          itself names the active session. */}
      <div ref={pickerRef} style={{
        height: 36, flexShrink: 0,
        display: "flex", alignItems: "center",
        padding: "0 8px 0 2px",
        gap: 1,
        position: "relative",
      }}>
        <div data-pane-handle="true" style={{
          width: 4, alignSelf: "stretch",
          cursor: "grab", flexShrink: 0,
        }} title="Drag to rearrange" />

        {renaming ? (
          <input
            ref={renameInputRef}
            value={renaming.value}
            onChange={e => setRenaming(r => r ? { ...r, value: e.target.value } : r)}
            onBlur={() => {
              const v = renaming.value.trim();
              if (v) setTerms(list => list.map(x => x.id === renaming.id ? { ...x, label: v } : x));
              setRenaming(null);
            }}
            onKeyDown={e => {
              if (e.key === "Enter") { e.preventDefault(); (e.currentTarget as HTMLInputElement).blur(); }
              else if (e.key === "Escape") { e.preventDefault(); setRenaming(null); }
            }}
            style={{
              padding: "3px 8px",
              background: "var(--c-srf)",
              border: "1px solid var(--c-brd2)", outline: "none", borderRadius: 5,
              color: "#e0e0e0",
              fontSize: 11.5, fontWeight: 500,
              fontFamily: SANS, letterSpacing: 0.1,
              width: 160,
            }}
          />
        ) : (
          <button
            onClick={() => setPickerOpen(o => !o)}
            style={{
              display: "inline-flex", alignItems: "center", gap: 4,
              padding: "3px 6px 3px 8px",
              background: pickerOpen ? "var(--c-srf2)" : "transparent",
              border: "none", outline: "none", borderRadius: 5,
              color: "#e0e0e0",
              cursor: "pointer",
              fontSize: 11.5, fontWeight: 500,
              fontFamily: SANS, letterSpacing: 0.1,
              transition: "background 0.1s",
            }}
            onMouseEnter={e => { if (!pickerOpen) e.currentTarget.style.background = "var(--c-srf)"; }}
            onMouseLeave={e => { if (!pickerOpen) e.currentTarget.style.background = "transparent"; }}
          >
            {/* Single-terminal case → just "Terminal". The numbered
                label only earns its keep when there are siblings. */}
            <span>{terms.length > 1 ? (activeTerm?.label ?? "Terminal") : "Terminal"}</span>
            <ChevronDown
              size={10}
              style={{
                color: "#9a9a9a",
                transform: pickerOpen ? "rotate(180deg)" : "none",
                transition: "transform 0.14s",
              }}
            />
          </button>
        )}

        <span aria-hidden style={{ width: 1, height: 12, background: "var(--c-brd)", margin: "0 2px" }} />

        <button
          onClick={addTerminal}
          title="New terminal"
          onMouseDown={e => e.preventDefault()}
          style={{
            width: 18, height: 18, borderRadius: 4,
            display: "inline-flex", alignItems: "center", justifyContent: "center",
            background: "none", border: "none", outline: "none",
            color: "#8D8D8D", cursor: "pointer",
            transition: "background 0.1s, color 0.1s",
          }}
          onMouseEnter={e => { e.currentTarget.style.background = "var(--c-brd)"; e.currentTarget.style.color = "#e0e0e0"; }}
          onMouseLeave={e => { e.currentTarget.style.background = "none"; e.currentTarget.style.color = "#8D8D8D"; }}
        >
          <Plus size={11} />
        </button>

        <div style={{ flex: 1 }} />

        <TermActionBtn
          title="Close terminal pane"
          onClick={() => requestClose?.("terminal")}
        >
          <X size={13} />
        </TermActionBtn>

        {pickerOpen && (
          <div style={{
            position: "absolute", left: 12, top: "calc(100% + 2px)",
            zIndex: 30, minWidth: 180,
            background: "var(--popover, #161616)",
            border: "1px solid var(--c-brd)",
            borderRadius: 7,
            padding: 3,
            boxShadow: "0 8px 24px rgba(0,0,0,0.42)",
            fontFamily: SANS,
          }}>
            {/* "Terminals" caption + the session list — only meaningful
                when there are 2+ to switch between, so we hide the
                whole strip in the single-terminal case. The action
                buttons below stay reachable either way. */}
            {terms.length > 1 && (
              <div style={{
                padding: "4px 8px 3px",
                fontSize: 10.5, color: "#7a7a7a", fontWeight: 500,
              }}>Terminals</div>
            )}

            {terms.length > 1 && terms.map(t => {
              const active = t.id === activeTermId;
              return (
                <div
                  key={t.id}
                  onClick={() => { setActiveTermId(t.id); setPickerOpen(false); }}
                  style={{
                    display: "flex", alignItems: "center", gap: 6,
                    padding: "4px 8px",
                    background: "transparent",
                    borderRadius: 4,
                    cursor: "pointer",
                    fontSize: 11.5, fontWeight: 400,
                    color: "#d0d0d0",
                  }}
                  onMouseEnter={e => { (e.currentTarget as HTMLElement).style.background = "var(--c-srf)"; }}
                  onMouseLeave={e => { (e.currentTarget as HTMLElement).style.background = "transparent"; }}
                >
                  <span style={{ flex: 1 }}>{t.label}</span>
                  {active ? (
                    <Check size={10} style={{ color: "#9a9a9a", flexShrink: 0 }} />
                  ) : (
                    <button
                      onClick={e => { e.stopPropagation(); closeTerminal(t.id); }}
                      onMouseDown={e => e.preventDefault()}
                      title="Close terminal"
                      style={{
                        width: 16, height: 16, borderRadius: 3,
                        display: "inline-flex", alignItems: "center", justifyContent: "center",
                        background: "none", border: "none", outline: "none",
                        color: "#8D8D8D", cursor: "pointer",
                        flexShrink: 0,
                      }}
                      onMouseEnter={e => { e.currentTarget.style.color = "#f87171"; }}
                      onMouseLeave={e => { e.currentTarget.style.color = "#8D8D8D"; }}
                    >
                      <Trash2 size={10} />
                    </button>
                  )}
                </div>
              );
            })}

            {terms.length > 1 && (
              <div style={{ height: 1, background: "var(--c-brd)", margin: "3px 0" }} />
            )}

            <button
              onClick={() => { addTerminal(); setPickerOpen(false); }}
              onMouseDown={e => e.preventDefault()}
              style={pickerActionStyle}
              onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf)"; }}
              onMouseLeave={e => { e.currentTarget.style.background = "transparent"; }}
            >
              New terminal
            </button>
            <button
              onClick={() => {
                const cur = activeTerm;
                if (!cur) return;
                // Inline rename via trigger swap — avoids window.prompt
                // which is gated in Electron's renderer by default.
                setPickerOpen(false);
                setRenaming({ id: cur.id, value: cur.label });
              }}
              onMouseDown={e => e.preventDefault()}
              style={pickerActionStyle}
              onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf)"; }}
              onMouseLeave={e => { e.currentTarget.style.background = "transparent"; }}
            >
              Rename terminal
            </button>
          </div>
        )}
      </div>

      {/* ── Live shells ──
          One XtermShell per session, kept mounted so PTY + scrollback
          survive across switches. display:none hides the inactive ones
          without tearing them down. */}
      <div style={{ flex: 1, minHeight: 0, position: "relative", background: "var(--sidebar)" }}>
        {terms.map(t => (
          <div
            key={t.id}
            style={{
              position: "absolute", inset: 0,
              display: t.id === activeTermId ? "block" : "none",
            }}
          >
            {serverSpawn && runServer
              ? <XtermShell key={`server:${runServer.connectionId}`} spawn={serverSpawn} />
              : <XtermShell key="local" cwd={activeCwd} />}
          </div>
        ))}
      </div>
    </div>
  );
}

/* Bottom-row action button style for the terminal picker dropdown
   ("New terminal" / "Rename terminal"). Mirrors the menu-item idiom
   the rest of the dropdown uses but is full-width and left-aligned
   so it reads as a command rather than a list entry. */
const pickerActionStyle: React.CSSProperties = {
  display: "block",
  width: "100%",
  padding: "4px 8px",
  background: "transparent",
  border: "none", outline: "none", borderRadius: 4,
  color: "#d8d8d8",
  fontSize: 11.5, fontWeight: 500,
  fontFamily: SANS, letterSpacing: 0.1,
  cursor: "pointer", textAlign: "left",
};

export function TermActionBtn({
  title, onClick, disabled, children,
}: {
  title: string;
  onClick?: () => void;
  disabled?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      onClick={disabled ? undefined : onClick}
      title={title}
      onMouseDown={e => e.preventDefault()}
      style={{
        width: 22, height: 22, borderRadius: 5,
        display: "inline-flex", alignItems: "center", justifyContent: "center",
        background: "none", border: "none", outline: "none",
        color: "#8D8D8D",
        cursor: disabled ? "default" : "pointer",
        opacity: disabled ? 0.4 : 1,
      }}
      onMouseEnter={e => { if (!disabled) { e.currentTarget.style.background = "var(--c-brd)"; e.currentTarget.style.color = "#e0e0e0"; } }}
      onMouseLeave={e => { e.currentTarget.style.background = "none"; e.currentTarget.style.color = "#8D8D8D"; }}
    >
      {children}
    </button>
  );
}
