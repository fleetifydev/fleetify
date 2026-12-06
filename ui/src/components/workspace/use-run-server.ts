/**
 * The saved server the current workspace pane's session runs on, if it runs
 * on one: the pane's own session inside a split pane, else the active one
 * (as `useActiveCwd`). Its files live on that server, so the panes that read
 * this machine's disk show a note instead, and the terminal opens there.
 */
import { useMemo } from "react";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { runServerName } from "@/lib/remote-run";
import { useAppStore } from "@/stores/app-store";
import { useRemoteStore } from "@/stores/remote-store";

export function useRunServer(): { connectionId: string; name: string } | null {
  const paneSid = usePaneSessionId();
  const session = useAppStore((s) => {
    const id = paneSid ?? s.activeSessionId;
    const sess = id ? s.sessions.find((x) => x.id === id) : undefined;
    return sess?.exec_mode === "ssh" ? sess : undefined;
  });
  const connections = useRemoteStore((s) => s.connections);
  const connectionId = session?.remote_connection_id ?? null;
  const name = session ? (runServerName(session, connections) ?? connectionId) : null;
  return useMemo(
    () => (connectionId && name ? { connectionId, name } : null),
    [connectionId, name],
  );
}
