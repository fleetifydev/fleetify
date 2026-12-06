/**
 * RemoteSshPanel — the source picker's Remote tab, on the user's saved
 * servers (Settings → Remote saves them; the remote store keeps their state
 * live).
 *
 * It lists the servers with their state, and "Manage servers…" opens
 * Settings → Remote. Picking a server connects it unless it is connected
 * (ssh's questions come up in the app's prompt dialog; "Sign in" opens one
 * a reconnect waits on), then lists its default folder, else its home, to
 * browse from. A folder that fails to
 * open leaves the last one listed in view, under the error. Only the latest
 * request's answer is shown: a slow listing for a folder or server the user
 * has left is dropped.
 *
 * The footer's switch says what the folder is for, and starts at the
 * server's default mode. "Run on server": "Run in this folder" makes the
 * session's agent run on the server, in the folder listed (`runRefusal`
 * says why this session can't). "Attach to this session": "Attach this
 * folder" attaches the server to the session with its tools starting in
 * the folder listed, and the session's own folder is untouched. On a
 * Windows client, run is off, saying why, and attach is the choice. A
 * Windows server's trail starts at "This PC", which lists its drives.
 *
 * Locked to one server (`serverId`), it browses that server from its
 * default folder, with no server list and no way back to one; a server no
 * longer saved says so. `only` offers one mode with no switch: for run, a
 * reason run is off is shown and nothing can be picked. `pickLabel` names
 * the footer's button. The spawn card uses this form for a folder on the
 * server an agent is spawned onto.
 */
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ArrowLeft, ChevronRight, KeyRound, Loader2, Settings } from "lucide-react";
import { pillFor, retryNote } from "@/components/remote/status";
import { Choice } from "@/components/settings/remote/dialog-fields";
import { destination } from "@/components/settings/remote/labels";
import { ConnectionStatusPill } from "@/components/settings/shared/connection-status-pill";
import { connectServer, listServerDir, type ConnState, type DefaultMode, type RemoteDirListing } from "@/lib/remote-api";
import { platformRefusal } from "@/lib/remote-run";
import { useRemoteStore } from "@/stores/remote-store";
import { focusRing, RemoteFolderListing, RING, rowHandlers, rowStyle } from "./remote-folder-listing";

/** A folder to list on a server; `null` is its default folder. `drives`:
 *  a Windows server's drives instead. */
interface Step { id: string; path: string | null; drives?: boolean }

/** What is under way on the server browsed, or what failed. */
type Status =
  | { kind: "busy"; connecting: boolean }
  | { kind: "failed"; step: Step; message: string };

/** The server browsed: the last folder listed on it (null until one is),
 *  and what is under way or failed (null when nothing is). */
interface Browsing { id: string; listing: RemoteDirListing | null; status: Status | null }

/** The footer's switch. Run is off, saying why, when `runOff` is set. */
function footerModes(runOff: string | null): { value: DefaultMode; label: string; disabled?: boolean; title?: string }[] {
  return [
    { value: "run", label: "Run on server", disabled: runOff !== null, title: runOff ?? undefined },
    { value: "attach", label: "Attach to this session" },
  ];
}

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Server `id`'s state: what the socket said last, else what the list said. */
function liveState(id: string): ConnState | undefined {
  const { states, connections } = useRemoteStore.getState();
  return states[id] ?? connections.find((c) => c.id === id)?.state;
}

const openSettings = () =>
  window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "Remote" } }));

export function RemoteSshPanel({
  onPick,
  attachRefusal = null,
  runRefusal = null,
  serverId = null,
  only,
  pickLabel,
}: {
  /** A folder picked on a server: to run the session there (`run`), or to
   *  attach the server with (`attach`). The caller closes the picker; a
   *  rejection's message is shown here. */
  onPick: (pick: { connectionId: string; path: string; mode: DefaultMode }) => void | Promise<void>;
  /** Why this session can't take servers; null when it can. */
  attachRefusal?: string | null;
  /** Why this session can't run on a server; null when it can. */
  runRefusal?: string | null;
  /** Browse only this server, with no server list and no way back to one. */
  serverId?: string | null;
  /** Offer only this mode, with no footer switch. */
  only?: DefaultMode;
  /** The footer button's text. */
  pickLabel?: string;
}) {
  const connections = useRemoteStore((s) => s.connections);
  const states = useRemoteStore((s) => s.states);
  const probes = useRemoteStore((s) => s.probes);
  const loaded = useRemoteStore((s) => s.loaded);
  const refresh = useRemoteStore((s) => s.refresh);
  const focusPrompt = useRemoteStore((s) => s.focusPrompt);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [browsing, setBrowsing] = useState<Browsing | null>(null);
  /** The footer mode the user picked, with the server it was picked on:
   *  another server starts at its own default. */
  const [picked, setPicked] = useState<{ id: string; mode: DefaultMode } | null>(null);
  const [picking, setPicking] = useState(false);
  /** Why the last pick failed, with the server and folder it was for. */
  const [pickError, setPickError] = useState<{ id: string; path: string; message: string } | null>(null);
  /** Bumped by each request and by going back: an older request's answer is dropped. */
  const latest = useRef(0);

  // The list is read again when the tab opens, so a backend that can't list
  // the servers says so here.
  const load = useCallback(() => {
    refresh().then(() => setLoadError(null), (e: unknown) => setLoadError(errorText(e)));
  }, [refresh]);
  useEffect(() => { load(); }, [load]);

  const browse = useCallback(async (step: Step) => {
    const request = ++latest.current;
    const current = () => request === latest.current;
    // The server's last listing stays in view; another server starts empty.
    const show = (status: Status | null, listing?: RemoteDirListing) =>
      setBrowsing((b) => ({ id: step.id, listing: listing ?? (b?.id === step.id ? b.listing : null), status }));
    try {
      if (liveState(step.id)?.kind !== "connected") {
        show({ kind: "busy", connecting: true });
        const state = await connectServer(step.id);
        if (!current()) return;
        if (state.kind === "error") {
          show({ kind: "failed", step, message: state.message });
          return;
        }
      }
      show({ kind: "busy", connecting: false });
      const listing = step.drives
        ? await listServerDir(step.id, null, { drives: true })
        : await listServerDir(step.id, step.path);
      if (current()) show(null, listing);
    } catch (e) {
      if (current()) show({ kind: "failed", step, message: errorText(e) });
    }
  }, []);

  // Locked to one server: browse it from its default folder.
  useEffect(() => {
    if (serverId) void browse({ id: serverId, path: null });
  }, [serverId, browse]);

  const backToServers = () => {
    latest.current += 1;
    setBrowsing(null);
  };

  const server = browsing && connections.find((c) => c.id === browsing.id);

  if (serverId && (!browsing || !server)) {
    if (loaded && !connections.some((c) => c.id === serverId)) {
      return (
        <Note>
          {"That server isn't saved any more."}
          <NoteButton onClick={openSettings}>Manage servers…</NoteButton>
        </Note>
      );
    }
    return loadError && connections.length === 0
      ? <Note error>{`Couldn't load your servers: ${loadError}`}<NoteButton onClick={load}>Retry</NoteButton></Note>
      : <Note>Loading servers…</Note>;
  }

  if (!browsing || !server) {
    if (connections.length === 0) {
      if (loaded) return <NoServers />;
      return loadError
        ? <Note error>{`Couldn't load your servers: ${loadError}`}<NoteButton onClick={load}>Retry</NoteButton></Note>
        : <Note>Loading servers…</Note>;
    }
    return (
      <div style={{ display: "flex", flexDirection: "column" }}>
        <div style={{ padding: 4, display: "flex", flexDirection: "column", gap: 2 }}>
          {connections.map((v) => {
            const state = states[v.id] ?? v.state;
            const pill = pillFor(state);
            const retry = retryNote(state);
            return (
              <button
                key={v.id}
                type="button"
                onClick={() => void browse({ id: v.id, path: null })}
                {...rowHandlers}
                style={{ ...rowStyle, gap: 9, padding: "6px 9px", borderRadius: 5 }}
              >
                <span style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", gap: 2 }}>
                  <span style={{ display: "flex", alignItems: "baseline", gap: 7, minWidth: 0 }}>
                    <span style={{ fontSize: 12.5, fontWeight: 500, flexShrink: 0 }}>{v.name}</span>
                    <span style={{ fontSize: 10.5, color: "var(--c-dim)", minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                      {destination(v)}
                    </span>
                  </span>
                  <ConnectionStatusPill status={pill.status} label={pill.label} wrap={state.kind === "error"} />
                  {retry && <span style={{ fontSize: 10.5, color: "var(--c-dim)" }}>{retry}</span>}
                </span>
                <ChevronRight size={11} aria-hidden style={{ color: "var(--c-ghost)", flexShrink: 0 }} />
              </button>
            );
          })}
        </div>
        <div style={{ padding: 4, borderTop: "1px solid var(--c-brd)" }}>
          <button type="button" onClick={openSettings} {...rowHandlers} style={{ ...rowStyle, gap: 9, padding: "6px 9px", borderRadius: 5, fontSize: 12 }}>
            <Settings size={11} aria-hidden style={{ color: "var(--c-dim)", flexShrink: 0 }} />
            Manage servers…
          </button>
        </div>
      </div>
    );
  }

  const { listing, status } = browsing;
  const runOff = platformRefusal();
  const mode: DefaultMode =
    only ?? (runOff !== null ? "attach" : picked?.id === server.id ? picked.mode : server.default_mode);
  const refusal = only === "run" && runOff !== null ? runOff : mode === "run" ? runRefusal : attachRefusal;
  // A Windows server's drive list (an empty path) is no folder to pick.
  const canPick = !!listing && listing.path !== "" && !status && !picking && refusal === null;
  const pick = async () => {
    if (!canPick) return;
    const path = listing.path;
    setPicking(true);
    setPickError(null);
    try {
      await onPick({ connectionId: server.id, path, mode });
    } catch (e) {
      setPickError({ id: server.id, path, message: errorText(e) });
    } finally {
      setPicking(false);
    }
  };
  const state = states[server.id] ?? server.state;
  const pill = pillFor(state);
  const retry = retryNote(state);
  return (
    <div style={{ display: "flex", flexDirection: "column" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8, padding: "7px 10px", borderBottom: "1px solid var(--c-brd)" }}>
        {!serverId && (
          <button
            type="button"
            aria-label="Back to servers"
            title="Back to servers"
            onClick={backToServers}
            {...rowHandlers}
            style={{ display: "flex", padding: 3, background: "transparent", border: "none", outline: "none", borderRadius: 4, cursor: "pointer", color: "var(--c-dim)" }}
          >
            <ArrowLeft size={12} aria-hidden />
          </button>
        )}
        <span style={{ flex: 1, minWidth: 0, fontSize: 12.5, fontWeight: 600, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
          {server.name}
        </span>
        {/* An error's message is said below, in full. */}
        <ConnectionStatusPill status={pill.status} label={state.kind === "error" ? "Couldn't connect" : pill.label} />
      </div>
      {retry && !status && <Note>{retry}</Note>}

      {state.kind === "needs_you" ? (
        <Note icon={<KeyRound size={11} aria-hidden />}>
          Waiting for you to sign in…
          <NoteButton onClick={() => focusPrompt(state.prompt_id)}>Sign in</NoteButton>
        </Note>
      ) : status?.kind === "busy" && (
        <Note icon={<Loader2 size={11} aria-hidden className="spin" />}>{status.connecting ? "Connecting…" : "Loading…"}</Note>
      )}
      {status?.kind === "failed" && (
        <Note error>
          {status.message}
          <NoteButton onClick={() => void browse(status.step)}>Retry</NoteButton>
          {/* Nothing listed to stay on: the way out is back, unless the
              panel is locked to this server. */}
          {!listing && !serverId && <NoteButton onClick={backToServers}>Back to servers</NoteButton>}
        </Note>
      )}
      {listing && (
        <RemoteFolderListing
          listing={listing}
          home={(probes[server.id] ?? server.probe)?.home || null}
          onOpen={(path) => void browse({ id: server.id, path })}
          onOpenDrives={() => void browse({ id: server.id, path: null, drives: true })}
        />
      )}

      {pickError && listing && pickError.id === server.id && pickError.path === listing.path && (
        <Note error>{pickError.message}</Note>
      )}
      <div
        style={{
          display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8,
          padding: "7px 10px", borderTop: "1px solid var(--c-brd)",
        }}
      >
        {only ? (
          refusal && <span style={{ fontSize: 11, color: "var(--c-dim)", lineHeight: 1.5 }}>{refusal}</span>
        ) : (
          <Choice<DefaultMode>
            label="This session"
            options={footerModes(runOff)}
            value={mode}
            onChange={(next) => setPicked({ id: server.id, mode: next })}
            inline
          />
        )}
        {/* The title is on the wrapper too: a disabled button may not get
            the hover that shows it. */}
        <span title={refusal ?? undefined} style={{ marginLeft: "auto" }}>
          <button
            type="button"
            disabled={!canPick}
            title={refusal ?? undefined}
            onClick={() => void pick()}
            {...focusRing(`0 0 0 2px ${RING}`)}
            style={{
              padding: "4px 12px", fontSize: 11.5, fontWeight: 600, fontFamily: "var(--font-sans)",
              color: "var(--card, #0a0a0a)", background: "var(--c-fg)", border: "none", borderRadius: 4,
              outline: "none", cursor: canPick ? "pointer" : "default", opacity: canPick ? 1 : 0.4,
              whiteSpace: "nowrap",
            }}
          >
            {pickLabel ?? (mode === "run" ? "Run in this folder" : "Attach this folder")}
          </button>
        </span>
      </div>
    </div>
  );
}

/** A line of status, above the folder listed if there is one: what is under
 *  way, or what failed. */
function Note({ icon, error = false, children }: { icon?: ReactNode; error?: boolean; children: ReactNode }) {
  return (
    <div
      role={error ? "alert" : undefined}
      style={{
        display: "flex", alignItems: "center", flexWrap: "wrap", gap: 8,
        padding: "12px 14px", fontSize: 11.5, lineHeight: 1.5, wordBreak: "break-word",
        color: error ? "var(--c-err, #ef4444)" : "var(--c-dim)",
      }}
    >
      {icon}
      {children}
    </div>
  );
}

function NoteButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      onMouseDown={(e) => e.preventDefault()}
      {...focusRing(`0 0 0 2px ${RING}`)}
      style={{
        padding: "2px 9px", fontSize: 11, fontWeight: 600, fontFamily: "var(--font-sans)",
        color: "var(--c-fg)", background: "var(--c-srf)", border: "1px solid var(--c-brd2)", borderRadius: 5,
        cursor: "pointer", outline: "none",
      }}
    >
      {children}
    </button>
  );
}

function NoServers() {
  return (
    <div style={{ padding: "20px 14px", textAlign: "center", display: "flex", flexDirection: "column", gap: 8, alignItems: "center" }}>
      <div style={{ fontSize: 12, fontWeight: 600, color: "var(--c-fg)" }}>No saved servers yet.</div>
      <div style={{ fontSize: 11, color: "var(--c-dim)", lineHeight: 1.5, maxWidth: 240 }}>
        Add a server over SSH in Settings to browse its folders here.
      </div>
      <button
        type="button"
        onClick={openSettings}
        onMouseDown={(e) => e.preventDefault()}
        style={{ marginTop: 2, padding: "5px 11px", fontSize: 11, fontWeight: 600, borderRadius: 6, border: "1px solid var(--c-brd2)", background: "var(--c-srf)", color: "var(--c-fg)", cursor: "pointer", fontFamily: "var(--font-sans)" }}
      >
        Manage servers…
      </button>
    </div>
  );
}
