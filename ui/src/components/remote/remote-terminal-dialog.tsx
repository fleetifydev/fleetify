/**
 * A terminal on a saved server, in a dialog over the app (and over
 * Settings): an agent's sign-in or install there, or a plain shell. The
 * backend builds the ssh command (`remoteOpenTerminal`); this only says
 * which server, what for and which agent. ssh asks its own questions in
 * the terminal.
 *
 * Every key belongs to the terminal, Escape included (vim, a sign-in's
 * prompts), so only Close closes it, and closing ends the terminal. The
 * PTY's exit code goes to `onExit`: a sign-in or install that ended with
 * 0 can check the server again.
 */
import { useId, useMemo, type CSSProperties } from "react";
import { X } from "lucide-react";
import { XtermShell, type PtySpawnResult } from "@/components/workspace/xterm-shell";
import "@/components/settings/settings-ui.css";

/** Over Settings' dialogs (zIndex 1000), and under ssh's sign-in prompt
 *  (1100), which a sign-in or install can bring up while it connects. */
const TERMINAL_LAYER = 1050;

export type RemoteTerminalPurpose = "sign_in" | "install" | "shell";

export interface RemoteTerminalDialogProps {
  connectionId: string;
  /** The server's name, as the user saved it. */
  server: string;
  purpose: RemoteTerminalPurpose;
  /** The agent to sign in or install (`claude-code`, `codex-cli`). */
  providerId?: string;
  /** Its name for the user (`Claude Code`, `Codex`). */
  agentLabel?: string;
  onExit?(code: number | null): void;
  onClose(): void;
}

/** The dialog's title for `purpose`. */
export function terminalTitle(purpose: RemoteTerminalPurpose, server: string, agentLabel?: string): string {
  const agent = agentLabel ?? "the agent";
  switch (purpose) {
    case "sign_in":
      return `Sign in to ${agent} on ${server}`;
    case "install":
      return `Install ${agent} on ${server}`;
    case "shell":
      return `Terminal on ${server}`;
  }
}

/** Starts a terminal on server `connectionId` (named `server`) for
 *  `purpose`, as `XtermShell`'s `spawn` takes it: the backend builds the
 *  ssh command. A failure says what went wrong, naming the server. */
export function remoteTerminalSpawn(args: {
  connectionId: string;
  server: string;
  purpose: RemoteTerminalPurpose;
  providerId?: string;
}): (cols: number, rows: number) => Promise<PtySpawnResult> {
  const { connectionId, server, purpose, providerId } = args;
  const failed = (reason: string): PtySpawnResult => ({
    ok: false,
    error: `Fleetify couldn't open a terminal on ${server}: ${reason}`,
  });
  return async (cols, rows) => {
    try {
      const res = await window.electronAPI?.remoteOpenTerminal({ connectionId, purpose, providerId, cols, rows });
      if (!res) return failed("this window can't start terminals");
      return res.ok ? { ok: true, id: res.pty_id } : failed(res.error);
    } catch (e) {
      return failed(e instanceof Error ? e.message : String(e));
    }
  };
}

export function RemoteTerminalDialog({
  connectionId,
  server,
  purpose,
  providerId,
  agentLabel,
  onExit,
  onClose,
}: RemoteTerminalDialogProps) {
  const titleId = useId();
  const title = terminalTitle(purpose, server, agentLabel);

  const spawn = useMemo(
    () => remoteTerminalSpawn({ connectionId, server, purpose, providerId }),
    [connectionId, purpose, providerId, server],
  );

  return (
    <div style={scrimStyle}>
      <div role="dialog" aria-modal="true" aria-labelledby={titleId} style={panelStyle}>
        <div style={headerStyle}>
          <div style={{ minWidth: 0 }}>
            <div id={titleId} style={titleStyle}>{title}</div>
            <div style={noteStyle}>Close this window when you're done.</div>
          </div>
          <button type="button" className="s-btn" aria-label="Close" onClick={onClose} style={{ padding: 6 }}>
            <X size={15} aria-hidden />
          </button>
        </div>
        <div style={termStyle}>
          <XtermShell spawn={spawn} onExit={onExit} autoFocus />
        </div>
        <div style={footerStyle}>
          <button type="button" className="s-btn s-btn-outline" onClick={onClose} style={{ padding: "5px 14px" }}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}

const scrimStyle: CSSProperties = {
  position: "fixed",
  inset: 0,
  zIndex: TERMINAL_LAYER,
  display: "flex",
  alignItems: "center",
  justifyContent: "center",
  background: "rgba(0,0,0,0.5)",
};

const panelStyle: CSSProperties = {
  width: "min(860px, 92vw)",
  height: "min(560px, 84vh)",
  display: "flex",
  flexDirection: "column",
  background: "var(--card)",
  border: "1px solid var(--c-brd)",
  borderRadius: 12,
  boxShadow: "0 20px 60px rgba(0,0,0,0.4)",
  overflow: "hidden",
};

const headerStyle: CSSProperties = {
  display: "flex",
  alignItems: "flex-start",
  justifyContent: "space-between",
  gap: 12,
  padding: "14px 16px 10px",
};

const titleStyle: CSSProperties = {
  fontSize: 14,
  fontWeight: 600,
  color: "var(--c-high)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
};

const noteStyle: CSSProperties = {
  marginTop: 3,
  fontSize: 12,
  color: "var(--c-dim)",
};

const termStyle: CSSProperties = {
  flex: 1,
  minHeight: 0,
  margin: "0 16px",
  borderRadius: 8,
  overflow: "hidden",
  border: "1px solid var(--c-brd)",
};

const footerStyle: CSSProperties = {
  display: "flex",
  justifyContent: "flex-end",
  padding: "10px 16px 14px",
};
