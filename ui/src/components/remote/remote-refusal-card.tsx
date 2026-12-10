/**
 * RemoteRefusalCard — a session's turn on a server didn't start, and how to
 * fix why (a `remote_refusal` block, pushed on the backend's frame of that
 * name). The backend's message is the title, with one button per fix it
 * offers:
 *
 * - sign in, install or a terminal on the server open that terminal here;
 * - "Server settings" opens Settings → Remote;
 * - "Pick another folder" opens the source picker's Remote tab;
 * - "Sign in" (ssh's) opens the question ssh waits on, else connects;
 * - "Check again" probes the server (or lists the folder, for a missing
 *   one). Once it is fixed the card says the agent is ready; otherwise it
 *   stays as it was.
 *
 * A sign-in or install that ends with exit code 0 checks again by itself.
 */
import { useRef, useState, type CSSProperties } from "react";
import { createPortal } from "react-dom";
import { Check, Loader2, Server } from "lucide-react";
import { RemoteTerminalDialog, type RemoteTerminalPurpose } from "@/components/remote/remote-terminal-dialog";
import { useProvidersConfig } from "@/hooks/use-providers-config";
import { connectServer, listServerDir, probeServer } from "@/lib/remote-api";
import { agentLabel } from "@/lib/remote-run";
import { useAppStore } from "@/stores/app-store";
import { markRemoteRefusalReady } from "@/stores/chat-store";
import { useRemoteStore } from "@/stores/remote-store";
import type { RemoteRefusalBlock } from "@/types/chat";

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** What an action's button says; null for one this build doesn't know. */
function actionLabel(action: string, server: string, agent: string): string | null {
  switch (action) {
    case "sign_in":
      return `Sign in on ${server}`;
    case "install":
      return `Install ${agent} on ${server}`;
    case "terminal":
      return `Open terminal on ${server}`;
    case "settings":
      return "Server settings";
    case "pick_folder":
      return "Pick another folder";
    case "server_sign_in":
      return "Sign in";
    case "check_again":
      return "Check again";
    default:
      return null;
  }
}

/** The terminal each terminal action opens. */
const TERMINALS: Record<string, RemoteTerminalPurpose> = {
  sign_in: "sign_in",
  install: "install",
  terminal: "shell",
};

/** Whether what `block` refused for is fixed now: the folder is there (for
 *  a missing one), or the server is a POSIX one without login noise and the
 *  session's agent is installed and not known to be signed out. */
async function isFixed(block: RemoteRefusalBlock, workdir: string | null): Promise<boolean> {
  if (block.reason === "no_folder") {
    if (!workdir) return false;
    try {
      await listServerDir(block.connection_id, workdir);
      return true;
    } catch {
      return false;
    }
  }
  const probe = await probeServer(block.connection_id);
  if (probe.platform !== "posix" || probe.login_noise) return false;
  if (!block.provider_id) return true;
  const agent = probe.agents.find((a) => a.provider_id === block.provider_id);
  return !!agent?.path && agent.signed_in !== false;
}

export function RemoteRefusalCard({ block, messageId }: { block: RemoteRefusalBlock; messageId: string }) {
  const { tiles } = useProvidersConfig();
  const session = useAppStore((s) => s.sessions.find((x) => x.id === block.session_id));
  const focusPrompt = useRemoteStore((s) => s.focusPrompt);
  const [terminal, setTerminal] = useState<RemoteTerminalPurpose | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  /** A check under way, so a second click (or a terminal's exit) doesn't
   *  start another. */
  const busy = useRef(false);

  const { server, connection_id: connectionId } = block;
  const agent = agentLabel(block.provider_id ?? session?.tool ?? "", tiles);

  if (block.ready) {
    return (
      <div role="status" style={successWrap}>
        <Check size={13} style={{ color: "var(--c-low)", flexShrink: 0 }} />
        <span>{`${agent} is ready on ${server}. Send your message again.`}</span>
      </div>
    );
  }

  const checkAgain = async () => {
    if (busy.current) return;
    busy.current = true;
    setChecking(true);
    setCheckError(null);
    try {
      if (await isFixed(block, session?.remote_workdir ?? null)) markRemoteRefusalReady(block.session_id, messageId);
    } catch (e) {
      setCheckError(errorText(e));
    } finally {
      busy.current = false;
      setChecking(false);
    }
  };

  const run = (action: string) => {
    const purpose = TERMINALS[action];
    if (purpose) {
      setTerminal(purpose);
      return;
    }
    switch (action) {
      case "settings":
        window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "Remote" } }));
        return;
      case "pick_folder":
        window.dispatchEvent(
          new CustomEvent("fleet:open-source-tab", { detail: { tab: "remote", sessionId: block.session_id } }),
        );
        return;
      case "server_sign_in": {
        const { connections, prompts } = useRemoteStore.getState();
        const state = connections.find((c) => c.id === connectionId)?.state;
        const promptId =
          state?.kind === "needs_you" ? state.prompt_id : prompts.find((p) => p.connection_id === connectionId)?.id;
        if (promptId) focusPrompt(promptId);
        else connectServer(connectionId).catch(() => {});
        return;
      }
      case "check_again":
        void checkAgain();
        return;
    }
  };

  const buttons = block.actions.flatMap((action) => {
    const label = actionLabel(action, server, agent);
    return label ? [{ action, label }] : [];
  });

  return (
    <div role="status" style={cardWrap}>
      <div style={headerRow}>
        <Server size={14} aria-hidden style={{ color: "var(--c-dim)", flexShrink: 0, marginTop: 2 }} />
        <span style={{ fontSize: 13, fontWeight: 600, color: "var(--c-high)", lineHeight: 1.45 }}>{block.message}</span>
      </div>
      {checkError && <div role="alert" style={detailLine}>{checkError}</div>}
      {buttons.length > 0 && (
        <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
          {buttons.map(({ action, label }, i) => {
            const isCheck = action === "check_again";
            return (
              <button
                key={action}
                type="button"
                disabled={isCheck && checking}
                onClick={() => run(action)}
                style={{ ...(i === 0 ? primaryBtn : secondaryBtn), opacity: isCheck && checking ? 0.6 : 1 }}
              >
                {isCheck && checking && <Loader2 size={11} aria-hidden className="spin" />}
                {label}
              </button>
            );
          })}
        </div>
      )}
      {terminal && createPortal(
        <RemoteTerminalDialog
          connectionId={connectionId}
          server={server}
          purpose={terminal}
          providerId={block.provider_id ?? undefined}
          agentLabel={agent}
          onExit={(code) => {
            if (code === 0 && terminal !== "shell") void checkAgain();
          }}
          onClose={() => setTerminal(null)}
        />,
        document.body,
      )}
    </div>
  );
}

const cardWrap: CSSProperties = {
  margin: "6px 0",
  display: "flex",
  flexDirection: "column",
  gap: 9,
  maxWidth: 520,
  padding: "11px 13px",
  borderRadius: 10,
  border: "1px solid var(--c-brd)",
  background: "var(--c-srf)",
  fontFamily: "var(--font-sans)",
};
const successWrap: CSSProperties = {
  margin: "6px 0",
  display: "inline-flex",
  alignItems: "center",
  gap: 7,
  fontFamily: "var(--font-sans)",
  fontSize: 13,
  fontWeight: 500,
  color: "var(--c-low)",
};
const headerRow: CSSProperties = { display: "flex", alignItems: "flex-start", gap: 8 };
const detailLine: CSSProperties = { fontSize: 11.5, color: "var(--c-dim)", lineHeight: 1.5, wordBreak: "break-word" };
const primaryBtn: CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 6,
  width: "fit-content",
  background: "var(--c-high)",
  color: "var(--card)",
  border: "none",
  borderRadius: 6,
  padding: "5px 11px",
  cursor: "pointer",
  fontSize: 12,
  fontWeight: 600,
  fontFamily: "var(--font-sans)",
};
const secondaryBtn: CSSProperties = {
  ...primaryBtn,
  background: "transparent",
  color: "var(--c-med)",
  border: "1px solid var(--c-brd2, var(--c-brd))",
  fontWeight: 500,
};
