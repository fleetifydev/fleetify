/**
 * ServersChip: the saved servers a session has attached. An attached
 * server's tools (run a command, read and change files, …) go to the
 * session's agent, under the server's policy.
 *
 * It sits in the composer's control row, which stays after the first
 * message, and in the pre-message toolbar. A session's change is saved at
 * once and registered as a config patch, so the next message waits for it:
 * that turn is the first to get the new tools. A draft keeps its servers in
 * the composer until its first message creates the session
 * (`commitComposer` attaches them then).
 *
 * The chip is off, saying why, for an agent that can't take server tools
 * and for a container session. A session that runs on a server takes
 * other servers too; its picker leaves out the server it runs on.
 */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Plus, Server, Settings, X } from "lucide-react";
import { ComposerDropMenu } from "@/components/chat/composer-drop-menu";
import { DOT_COLORS, pillFor } from "@/components/remote/status";
import { policyLabel } from "@/components/settings/remote/labels";
import { useProvidersConfig } from "@/hooks/use-providers-config";
import { serverToolsFor } from "@/lib/capabilities";
import type { AttachmentInput, ConnState, Policy, RemoteConnectionView } from "@/lib/remote-api";
import { registerConfigPatch } from "@/lib/session-config-sync";
import { useAppStore } from "@/stores/app-store";
import { useRemoteStore } from "@/stores/remote-store";

const CONTAINER_REASON = "Servers aren't available in container sessions yet.";
const APPLIES_NEXT = "Applies from your next message.";

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

const openSettings = () =>
  window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "Remote" } }));

/** Whether `sessionId` is a draft: no backend row yet (compose mode passes
 *  null, the pre-message toolbar a synthetic id) or an old local-only row. */
function isDraftSession(sessionId: string | null): boolean {
  const session = sessionId ? useAppStore.getState().sessions.find((s) => s.id === sessionId) : undefined;
  return !session || session.local_only === true;
}

/** The session's attached servers, as `putAttachments` takes them. */
async function currentServers(sessionId: string | null): Promise<AttachmentInput[]> {
  if (!sessionId || isDraftSession(sessionId)) return useAppStore.getState().composer.remoteAttachments;
  const known = useRemoteStore.getState().attachments[sessionId];
  const views = known ?? (await useRemoteStore.getState().loadAttachments(sessionId));
  return views.map((v) => ({ connection_id: v.connection_id, workdir: v.workdir }));
}

/** Makes `items` the session's attached servers. A draft's composer keeps
 *  them; a session's are saved, and its next message waits for the save.
 *  Rejects with the backend's message. */
export async function setSessionServers(sessionId: string | null, items: AttachmentInput[]): Promise<void> {
  if (!sessionId || isDraftSession(sessionId)) {
    useAppStore.getState().setComposerField({ remoteAttachments: items });
    return;
  }
  const save = useRemoteStore.getState().saveAttachments(sessionId, items);
  registerConfigPatch(sessionId, save);
  await save;
}

/** Attaches server `connectionId` to the session, its tools starting in
 *  `workdir`, and keeps the session's other servers. One attached already
 *  moves to `workdir`. */
export async function attachServer(
  sessionId: string | null,
  connectionId: string,
  workdir: string | null,
): Promise<void> {
  const others = (await currentServers(sessionId)).filter((a) => a.connection_id !== connectionId);
  await setSessionServers(sessionId, [...others, { connection_id: connectionId, workdir }]);
}

/** Why a session with agent `providerId`, running per `execMode`, can't
 *  take servers; null when it can. */
export function useServersRefusal(providerId: string, execMode: string): string | null {
  const { tiles } = useProvidersConfig();
  if (execMode !== "host" && execMode !== "ssh") return CONTAINER_REASON;
  const capability = serverToolsFor(tiles, providerId);
  return capability.kind === "none" ? capability.reason : null;
}

/** An attached server as the chip shows it. */
interface Shown {
  id: string;
  name: string;
  policy: Policy;
  state: ConnState | null;
  workdir: string | null;
}

export function ServersChip({
  sessionId,
  providerId,
  variant = "composer",
}: {
  /** The session; null, or an id with no row, for a draft. */
  sessionId: string | null;
  providerId: string;
  /** Where it sits: the composer's control row, or the pre-message toolbar. */
  variant?: "composer" | "toolbar";
}) {
  const session = useAppStore((s) => (sessionId ? s.sessions.find((x) => x.id === sessionId) : undefined));
  const draftItems = useAppStore((s) => s.composer.remoteAttachments);
  const composerExecMode = useAppStore((s) => s.composer.execMode);
  const composerRunServer = useAppStore((s) => s.composer.remoteConnectionId);
  const connections = useRemoteStore((s) => s.connections);
  const states = useRemoteStore((s) => s.states);
  const saved = useRemoteStore((s) => (sessionId ? s.attachments[sessionId] : undefined));
  const [open, setOpen] = useState(false);
  const [picking, setPicking] = useState(false);
  const [busy, setBusy] = useState(false);
  /** What the last change did: saved (no error) or refused. Kept with the
   *  session it was made in, so it doesn't follow the chip to another. */
  const [note, setNote] = useState<{ key: string; error: string | null } | null>(null);
  const btnRef = useRef<HTMLButtonElement>(null);

  const isDraft = !session || session.local_only === true;
  const key = isDraft ? "draft" : (sessionId ?? "draft");

  // A session's servers are read when it shows, so the count is right
  // before the popover opens.
  useEffect(() => {
    if (isDraft || !sessionId) return;
    useRemoteStore
      .getState()
      .loadAttachments(sessionId)
      .catch((e: unknown) => setNote({ key: sessionId, error: errorText(e) }));
  }, [isDraft, sessionId]);

  const execMode =
    (isDraft ? composerExecMode : session?.exec_mode) ??
    (session?.project_path?.startsWith("docker://") ? "docker-attach" : "host");
  const reason = useServersRefusal(providerId, execMode);

  const live = (id: string) => connections.find((c) => c.id === id);
  // Names and policies as Settings has them now; the backend's view is
  // the fallback for a server the list doesn't have (yet).
  const shown: Shown[] = isDraft
    ? draftItems.flatMap((a) => {
        const c = live(a.connection_id);
        return c ? [{ id: c.id, name: c.name, policy: c.policy, state: states[c.id] ?? c.state, workdir: a.workdir }] : [];
      })
    : (saved ?? []).map((v) => {
        const c = live(v.connection_id);
        return {
          id: v.connection_id,
          name: c?.name ?? v.name,
          policy: c?.policy ?? v.policy,
          state: states[v.connection_id] ?? c?.state ?? null,
          workdir: v.workdir,
        };
      });
  // The server the session itself runs on isn't offered: its agent works
  // there already.
  const runServer = execMode === "ssh" ? (isDraft ? composerRunServer : session?.remote_connection_id ?? null) : null;
  const unattached = connections.filter((c) => c.id !== runServer && !shown.some((s) => s.id === c.id));

  // Nothing to show where no server is saved and none is attached.
  if (connections.length === 0 && shown.length === 0) return null;

  const change = async (next: AttachmentInput[]) => {
    if (busy) return;
    setNote(null);
    setBusy(true);
    try {
      await setSessionServers(isDraft ? null : sessionId, next);
      setNote({ key, error: null });
    } catch (e) {
      setNote({ key, error: errorText(e) });
    } finally {
      setBusy(false);
    }
  };
  const current = shown.map((s) => ({ connection_id: s.id, workdir: s.workdir }));
  const attach = (c: RemoteConnectionView) => {
    setPicking(false);
    void change([...current, { connection_id: c.id, workdir: c.default_path ?? null }]);
  };
  const detach = (id: string) => void change(current.filter((a) => a.connection_id !== id));

  const disabled = reason !== null;
  const toolbar = variant === "toolbar";
  const trigger = (
    <button
      ref={btnRef}
      type="button"
      disabled={disabled}
      onClick={() => {
        setOpen((o) => !o);
        setPicking(false);
      }}
      onMouseDown={(e) => e.preventDefault()}
      title={reason ?? (shown.length ? shown.map((s) => s.name).join(", ") : "Servers")}
      aria-haspopup="menu"
      aria-expanded={open}
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: 5,
        flexShrink: 0,
        border: "none",
        outline: "none",
        fontFamily: "var(--font-sans)",
        whiteSpace: "nowrap",
        cursor: disabled ? "default" : "pointer",
        opacity: disabled ? 0.5 : 1,
        transition: "color 0.12s, background 0.12s, opacity 0.12s",
        background: open ? `rgba(var(--fg-rgb),${toolbar ? 0.1 : 0.05})` : "none",
        ...(toolbar
          ? { height: 24, padding: "0 8px", borderRadius: 6, fontSize: 11.5, fontWeight: 500, lineHeight: 1, color: "var(--c-fg, #e6e6e6)" }
          : { padding: "3px 8px", marginRight: 1, borderRadius: 5, fontSize: 12, fontWeight: 500, letterSpacing: "0.005em", color: "var(--c-low)" }),
      }}
      onMouseEnter={(e) => {
        if (disabled || open) return;
        e.currentTarget.style.background = `rgba(var(--fg-rgb),${toolbar ? 0.06 : 0.05})`;
        if (!toolbar) e.currentTarget.style.color = "var(--c-high)";
      }}
      onMouseLeave={(e) => {
        if (disabled || open) return;
        e.currentTarget.style.background = "none";
        if (!toolbar) e.currentTarget.style.color = "var(--c-low)";
      }}
    >
      <Server size={11} aria-hidden style={{ color: "var(--c-dim, #9a9a9a)" }} />
      <span>Servers</span>
      {shown.length > 0 && (
        <span style={{ fontSize: 10.5, fontWeight: 600, color: "var(--c-dim)", fontVariantNumeric: "tabular-nums" }}>
          {shown.length}
        </span>
      )}
    </button>
  );

  return (
    <div style={{ position: "relative", display: "inline-flex", flexShrink: 0 }}>
      {/* A disabled button may not get the hover that shows its title. */}
      {disabled ? <span title={reason ?? undefined}>{trigger}</span> : trigger}
      <ComposerDropMenu
        anchorRef={btnRef}
        open={open && !disabled}
        onClose={() => {
          setOpen(false);
          setPicking(false);
        }}
        ariaLabel="Servers"
        style={{
          width: 280,
          background: "var(--popover, #161616)",
          border: "1px solid var(--c-brd, rgba(255,255,255,0.08))",
          borderRadius: 8,
          padding: 4,
          boxShadow: "0 -8px 28px rgba(0,0,0,0.42)",
          fontFamily: "var(--font-sans)",
          animation: "fleet-popover-up 0.14s ease-out both",
        }}
      >
        <div style={{ padding: "5px 9px 4px" }}>
          <span style={{ fontSize: 10.5, color: "var(--c-dim)", fontWeight: 500 }}>Servers</span>
        </div>

        {shown.length > 0 && (
          <div style={{ display: "flex", flexWrap: "wrap", gap: 4, padding: "2px 6px 6px" }}>
            {shown.map((s) => (
              <AttachedChip key={s.id} server={s} disabled={busy} onDetach={() => detach(s.id)} />
            ))}
          </div>
        )}

        <MenuButton
          onClick={() => setPicking((p) => !p)}
          disabled={busy}
          icon={<Plus size={11} aria-hidden style={{ color: "var(--c-dim)" }} />}
        >
          Attach server…
        </MenuButton>
        {picking && (
          <div style={{ display: "flex", flexDirection: "column", gap: 1, padding: "2px 0 2px 12px" }}>
            {unattached.map((c) => {
              const state = states[c.id] ?? c.state;
              return (
                <MenuButton key={c.id} onClick={() => attach(c)} disabled={busy} icon={<Dot state={state} />}>
                  <span style={{ flex: 1, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis" }}>{c.name}</span>
                  <PolicyLabel policy={c.policy} />
                </MenuButton>
              );
            })}
            <MenuButton onClick={openSettings} icon={<Settings size={11} aria-hidden style={{ color: "var(--c-dim)" }} />}>
              Manage servers…
            </MenuButton>
          </div>
        )}

        {note?.key === key && (
          <div
            role={note.error ? "alert" : "status"}
            style={{
              padding: "6px 9px 5px",
              fontSize: 11,
              lineHeight: 1.45,
              wordBreak: "break-word",
              color: note.error ? "var(--c-err, #ef4444)" : "var(--c-dim)",
            }}
          >
            {note.error ?? APPLIES_NEXT}
          </div>
        )}
      </ComposerDropMenu>
    </div>
  );
}

function Dot({ state }: { state: ConnState | null }) {
  const pill = state ? pillFor(state) : null;
  return (
    <span
      aria-hidden
      title={pill?.label}
      style={{
        width: 6,
        height: 6,
        borderRadius: "50%",
        flexShrink: 0,
        background: pill ? DOT_COLORS[pill.status] : "var(--c-ghost)",
      }}
    />
  );
}

function PolicyLabel({ policy }: { policy: Policy }) {
  return (
    <span style={{ fontSize: 10.5, color: "var(--c-dim)", flexShrink: 0 }}>{policyLabel(policy).toLowerCase()}</span>
  );
}

/** An attached server: its state, name and policy, and "×" to detach it. */
function AttachedChip({ server, disabled, onDetach }: { server: Shown; disabled: boolean; onDetach: () => void }) {
  return (
    <span
      title={server.workdir ?? undefined}
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: 5,
        maxWidth: "100%",
        padding: "2px 3px 2px 7px",
        borderRadius: 5,
        background: "var(--c-srf)",
        border: "1px solid var(--c-brd)",
        fontSize: 11.5,
        color: "var(--c-fg)",
      }}
    >
      <Dot state={server.state} />
      <span style={{ minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", fontWeight: 500 }}>
        {server.name}
      </span>
      <PolicyLabel policy={server.policy} />
      <button
        type="button"
        aria-label={`Detach ${server.name}`}
        title={`Detach ${server.name}`}
        disabled={disabled}
        onClick={onDetach}
        onMouseDown={(e) => e.preventDefault()}
        style={{
          display: "inline-flex",
          padding: 2,
          border: "none",
          outline: "none",
          borderRadius: 3,
          background: "transparent",
          color: "var(--c-dim)",
          cursor: disabled ? "default" : "pointer",
        }}
        onMouseEnter={(e) => {
          if (!disabled) e.currentTarget.style.color = "var(--c-high)";
        }}
        onMouseLeave={(e) => {
          e.currentTarget.style.color = "var(--c-dim)";
        }}
      >
        <X size={10} aria-hidden />
      </button>
    </span>
  );
}

function MenuButton({
  onClick,
  disabled = false,
  icon,
  children,
}: {
  onClick: () => void;
  disabled?: boolean;
  icon: ReactNode;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      role="menuitem"
      onClick={onClick}
      disabled={disabled}
      onMouseDown={(e) => e.preventDefault()}
      style={{
        display: "flex",
        alignItems: "center",
        gap: 8,
        width: "100%",
        padding: "5px 10px",
        background: "transparent",
        border: "none",
        outline: "none",
        borderRadius: 5,
        textAlign: "left",
        fontFamily: "inherit",
        fontSize: 12.5,
        fontWeight: 500,
        color: "var(--c-fg)",
        whiteSpace: "nowrap",
        cursor: disabled ? "default" : "pointer",
        opacity: disabled ? 0.6 : 1,
      }}
      onMouseEnter={(e) => {
        if (!disabled) e.currentTarget.style.background = "var(--c-srf)";
      }}
      onMouseLeave={(e) => {
        e.currentTarget.style.background = "transparent";
      }}
    >
      {icon}
      {children}
    </button>
  );
}
