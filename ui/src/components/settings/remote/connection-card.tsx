/**
 * One saved server in Settings → Remote. It shows where the server is, how
 * its connection stands and what its last probe found, all live from the
 * remote store as the socket reports them, and its defaults for new
 * sessions. Its actions are Connect, Cancel while it connects, Disconnect,
 * Retry, or Open for ssh's question, and in its menu Edit, Probe again, Open terminal (a shell on
 * the server, in a dialog) and Remove. A server that
 * sessions use isn't removed: the card names those sessions.
 */
import { useState } from "react";
import { Server } from "lucide-react";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { RemoteTerminalDialog } from "@/components/remote/remote-terminal-dialog";
import { pillFor, retryNote } from "@/components/remote/status";
import { ConnectionStatusPill } from "@/components/settings/shared/connection-status-pill";
import {
  connectServer,
  deleteConnection,
  disconnectServer,
  probeServer,
  type ConnState,
  type RemoteConnectionView,
} from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import "@/components/settings/settings-ui.css";
import { ConnectionDialog } from "./connection-dialog";
import { ConnectionMenu } from "./connection-menu";
import { ErrorDetails } from "./error-details";
import { destination, modeLabel, policyLabel, systemLabel } from "./labels";
import { ProbeLine } from "./probe-line";

type Request = "connect" | "disconnect" | "probe";

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function ConnectionCard({ view }: { view: RemoteConnectionView }) {
  // What the socket said last, else what the list said.
  const state = useRemoteStore((s) => s.states[view.id]) ?? view.state;
  const probe = useRemoteStore((s) => s.probes[view.id]) ?? view.probe;
  const focusPrompt = useRemoteStore((s) => s.focusPrompt);
  const removeFromStore = useRemoteStore((s) => s.remove);

  const [pending, setPending] = useState<ReadonlySet<Request>>(new Set());
  /** A refused action or removal, said under the card. */
  const [notice, setNotice] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [confirmingRemove, setConfirmingRemove] = useState(false);
  const [terminalOpen, setTerminalOpen] = useState(false);

  const run = (request: Request, call: (id: string) => Promise<unknown>) => {
    setNotice(null);
    setPending((p) => new Set(p).add(request));
    call(view.id)
      .catch((e: unknown) => setNotice(errorText(e)))
      .finally(() => setPending((p) => {
        const next = new Set(p);
        next.delete(request);
        return next;
      }));
  };

  const removeServer = async () => {
    setConfirmingRemove(false);
    setNotice(null);
    try {
      const result = await deleteConnection(view.id);
      if (result.ok) {
        removeFromStore(view.id);
        return;
      }
      const titles = result.sessions.map((s) => s.title.trim() || "Untitled session").join(", ");
      setNotice(`These sessions use ${view.name}: ${titles}`);
    } catch (e) {
      setNotice(errorText(e));
    }
  };

  const pill = pillFor(state);
  const retry = retryNote(state);
  const meta = [destination(view), systemLabel(probe)].filter(Boolean).join(" · ");

  return (
    <div style={{ display: "flex", gap: 12, padding: "14px 16px" }}>
      <div
        aria-hidden
        style={{
          width: 30, height: 30, borderRadius: 8, flexShrink: 0,
          display: "flex", alignItems: "center", justifyContent: "center",
          background: "var(--c-srf)", border: "1px solid var(--c-brd)", color: "var(--c-dim)",
        }}
      >
        <Server size={15} />
      </div>
      <div style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", gap: 5 }}>
        <div style={{ display: "flex", alignItems: "baseline", gap: 10, minWidth: 0 }}>
          <span style={{ fontSize: 13.5, fontWeight: 600, color: "var(--c-high)", flexShrink: 0 }}>{view.name}</span>
          <span
            title={meta}
            style={{ fontSize: 12, color: "var(--c-dim)", minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}
          >
            {meta}
          </span>
        </div>
        <div style={{ display: "flex", alignItems: "flex-start", gap: 8 }}>
          <div style={{ flex: 1, minWidth: 0, paddingTop: 4 }}>
            <ConnectionStatusPill status={pill.status} label={pill.label} wrap={state.kind === "error"} />
            {retry && <div style={{ marginTop: 4, fontSize: 12, lineHeight: 1.5, color: "var(--c-dim)" }}>{retry}</div>}
            {state.kind === "error" && <ErrorDetails detail={state.detail} />}
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 4, flexShrink: 0 }}>
            <StateAction
              state={state}
              pending={pending}
              onConnect={() => run("connect", connectServer)}
              onDisconnect={() => run("disconnect", disconnectServer)}
              onOpen={(promptId) => focusPrompt(promptId)}
            />
            <ConnectionMenu
              name={view.name}
              onEdit={() => setEditing(true)}
              onProbe={() => run("probe", probeServer)}
              onOpenTerminal={() => setTerminalOpen(true)}
              onRemove={() => setConfirmingRemove(true)}
            />
          </div>
        </div>
        <ProbeLine probe={probe} probing={pending.has("probe")} />
        <div style={{ fontSize: 12, lineHeight: 1.5, color: "var(--c-dim)" }}>
          {`New sessions: ${modeLabel(view.default_mode)} · Commands: ${policyLabel(view.policy)}`}
        </div>
        {notice && (
          <div role="alert" style={{ fontSize: 12, lineHeight: 1.5, color: "var(--c-err)" }}>{notice}</div>
        )}
      </div>

      {editing && <ConnectionDialog initial={view} onClose={() => setEditing(false)} />}
      {terminalOpen && (
        <RemoteTerminalDialog
          connectionId={view.id}
          server={view.name}
          purpose="shell"
          onClose={() => setTerminalOpen(false)}
        />
      )}
      {confirmingRemove && (
        <ConfirmDialog
          title={`Remove ${view.name}?`}
          message="Fleetify forgets this server. Nothing changes on the server itself."
          confirmLabel="Remove"
          destructive
          zIndex={1000}
          onConfirm={() => void removeServer()}
          onCancel={() => setConfirmingRemove(false)}
        />
      )}
    </div>
  );
}

/** The one thing to do about the connection as it stands. */
function StateAction({ state, pending, onConnect, onDisconnect, onOpen }: {
  state: ConnState;
  pending: ReadonlySet<Request>;
  onConnect(): void;
  onDisconnect(): void;
  onOpen(promptId: string): void;
}) {
  const button = (label: string, onClick: () => void, disabled = false) => (
    <button type="button" className="s-btn s-btn-outline" disabled={disabled} onClick={onClick} style={{ padding: "5px 11px" }}>
      {label}
    </button>
  );
  switch (state.kind) {
    case "disconnected":
      return button("Connect", onConnect, pending.has("connect"));
    case "error":
      return button("Retry", onConnect, pending.has("connect"));
    case "connected":
      return button("Disconnect", onDisconnect, pending.has("disconnect"));
    case "needs_you":
      return button("Open", () => onOpen(state.prompt_id));
    case "connecting":
      // Disconnecting stops the attempt: the card goes back to Connect.
      return button("Cancel", onDisconnect, pending.has("disconnect"));
  }
}
