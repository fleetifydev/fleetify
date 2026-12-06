/**
 * The saved server a session runs on, if it runs on one. `useRunServer` reads
 * the current workspace pane's session: the pane's own session inside a split
 * pane, else the active one (as `useActiveCwd`). Its files live on that
 * server, so the panes read them there through the backend, and the terminal
 * opens there. `useSessionServer` reads any session, such as the one that
 * opened the File pane's file.
 */
import { useMemo } from "react";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import type { ConnState, ProbeResult } from "@/lib/remote-api";
import { runServerName } from "@/lib/remote-run";
import { useAppStore } from "@/stores/app-store";
import { useRemoteStore } from "@/stores/remote-store";

/** A session on a saved server: the server, its name, the session and its
 *  folder there. */
export type RunServer = { connectionId: string; name: string; sessionId: string; workdir: string };

export function useSessionServer(sessionId: string | null | undefined): RunServer | null {
  const session = useAppStore((s) => {
    const sess = sessionId ? s.sessions.find((x) => x.id === sessionId) : undefined;
    return sess?.exec_mode === "ssh" ? sess : undefined;
  });
  const connections = useRemoteStore((s) => s.connections);
  const id = session?.id ?? null;
  const connectionId = session?.remote_connection_id ?? null;
  const name = session ? (runServerName(session, connections) ?? connectionId) : null;
  const workdir = session?.remote_workdir ?? "";
  return useMemo(
    () => (id && connectionId && name ? { connectionId, name, sessionId: id, workdir } : null),
    [id, connectionId, name, workdir],
  );
}

export function useRunServer(): RunServer | null {
  const paneSid = usePaneSessionId();
  const activeSessionId = useAppStore((s) => s.activeSessionId);
  return useSessionServer(paneSid ?? activeSessionId);
}

const DISCONNECTED: ConnState = { kind: "disconnected" };

/** A saved server's connection state and platform: what the socket last
 *  said, else what the server list has. */
export function useServerConnState(connectionId: string | null | undefined): {
  state: ConnState;
  platform: ProbeResult["platform"] | undefined;
} {
  const live = useRemoteStore((s) => (connectionId ? s.connections.find((c) => c.id === connectionId) : undefined));
  const reported = useRemoteStore((s) => (connectionId ? s.states[connectionId] : undefined));
  const probed = useRemoteStore((s) => (connectionId ? s.probes[connectionId]?.platform : undefined));
  return { state: reported ?? live?.state ?? DISCONNECTED, platform: probed ?? live?.probe?.platform };
}
