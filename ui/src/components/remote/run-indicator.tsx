/**
 * RunIndicator: the chat header's mark for a session whose agent runs on a
 * saved server. A dot coloured by the connection's state, and the server's
 * name; the tooltip says where the connection stands.
 *
 * Its menu connects a server that isn't connected, opens the sign-in ssh
 * waits on, opens a terminal on the server, and opens Settings → Remote.
 * Under them, a line says which of Fleetify's own tools an agent there
 * goes without. A session whose server was removed shows nothing here: its
 * next turn says so, with a way out.
 */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ChevronDown } from "lucide-react";
import { RemoteTerminalDialog } from "@/components/remote/remote-terminal-dialog";
import { DOT_COLORS, pillFor } from "@/components/remote/status";
import { connectServer, type ConnState } from "@/lib/remote-api";
import { serverOf } from "@/lib/remote-run";
import { useRemoteStore } from "@/stores/remote-store";
import type { Session } from "@/types/session";

const SIDECARS_NOTE = "On a server, agents don't get Fleetify's memory, dispatch or browser tools.";

const openSettings = () =>
  window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "Remote" } }));

/** Where the connection to `server` stands, for the tooltip. */
function tooltip(state: ConnState, server: string): string {
  switch (state.kind) {
    case "connected":
      return state.latency_ms === null ? `Connected to ${server}` : `Connected to ${server} · ${state.latency_ms} ms`;
    case "connecting":
      return `Connecting to ${server}…`;
    case "needs_you":
      return `${server} needs you`;
    case "error":
      return state.message;
    case "disconnected":
      return "Not connected. Fleetify connects when you send a message.";
  }
}

export function RunIndicator({ session }: { session: Pick<Session, "exec_mode" | "remote_connection_id"> }) {
  const connections = useRemoteStore((s) => s.connections);
  const focusPrompt = useRemoteStore((s) => s.focusPrompt);
  const [open, setOpen] = useState(false);
  const [terminal, setTerminal] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  const server = serverOf(session, connections);
  if (!server) return null;
  const state = server.state;
  const pill = pillFor(state);
  // Connecting a server that isn't: a first connect, or again after it failed.
  const connectLabel = state.kind === "disconnected" ? "Connect" : state.kind === "error" ? "Reconnect" : null;
  const run = (action: () => void) => () => {
    setOpen(false);
    action();
  };

  return (
    <div ref={wrapRef} style={{ position: "relative" }}>
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        onMouseDown={(e) => e.preventDefault()}
        title={tooltip(state, server.name)}
        aria-haspopup="menu"
        aria-expanded={open}
        style={{
          display: "inline-flex", alignItems: "center", gap: 6,
          height: 22, maxWidth: 220, padding: "0 8px", borderRadius: 5,
          background: open ? "rgba(var(--fg-rgb),0.06)" : "transparent",
          border: "none", outline: "none", cursor: "pointer",
          color: open ? "var(--c-med)" : "var(--c-low)",
          fontSize: 12, fontWeight: 500, fontFamily: "var(--font-sans)",
          transition: "color 0.12s, background 0.12s",
        }}
        onMouseEnter={(e) => { if (!open) { e.currentTarget.style.background = "rgba(var(--fg-rgb),0.06)"; e.currentTarget.style.color = "var(--c-med)"; } }}
        onMouseLeave={(e) => { if (!open) { e.currentTarget.style.background = "transparent"; e.currentTarget.style.color = "var(--c-low)"; } }}
      >
        <span aria-hidden style={{ width: 6, height: 6, borderRadius: "50%", flexShrink: 0, background: DOT_COLORS[pill.status] }} />
        <span style={{ minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{server.name}</span>
        <ChevronDown size={11} strokeWidth={2} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />
      </button>
      {open && (
        <div
          role="menu"
          style={{
            position: "absolute", top: "calc(100% + 6px)", right: 0,
            width: 240,
            background: "var(--popover, #161616)",
            border: "1px solid var(--c-brd, rgba(255,255,255,0.08))",
            borderRadius: 7, padding: 3,
            boxShadow: "0 8px 28px rgba(0,0,0,0.42)", zIndex: 60,
            fontFamily: "var(--font-sans)",
          }}
        >
          {connectLabel && (
            <Item onClick={run(() => { connectServer(server.id).catch(() => {}); })}>{connectLabel}</Item>
          )}
          {state.kind === "needs_you" && (
            <Item onClick={run(() => focusPrompt(state.prompt_id))}>Sign in</Item>
          )}
          <Item onClick={run(() => setTerminal(true))}>{`Open terminal on ${server.name}`}</Item>
          <Item onClick={run(openSettings)}>Server settings</Item>
          <div
            style={{
              margin: "3px 0 0", padding: "6px 9px 5px",
              borderTop: "1px solid var(--c-brd)",
              fontSize: 11, lineHeight: 1.45, color: "var(--c-dim)",
            }}
          >
            {SIDECARS_NOTE}
          </div>
        </div>
      )}
      {terminal && createPortal(
        <RemoteTerminalDialog
          connectionId={server.id}
          server={server.name}
          purpose="shell"
          onClose={() => setTerminal(false)}
        />,
        document.body,
      )}
    </div>
  );
}

function Item({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      role="menuitem"
      onClick={onClick}
      onMouseDown={(e) => e.preventDefault()}
      style={{
        display: "block", width: "100%", textAlign: "left",
        padding: "5px 9px", borderRadius: 4,
        background: "transparent", border: "none", outline: "none",
        color: "var(--c-med)", fontSize: 12.5, fontFamily: "inherit", cursor: "pointer",
        overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
      }}
      onMouseEnter={(e) => { e.currentTarget.style.background = "rgba(var(--fg-rgb),0.06)"; }}
      onMouseLeave={(e) => { e.currentTarget.style.background = "transparent"; }}
    >
      {children}
    </button>
  );
}
