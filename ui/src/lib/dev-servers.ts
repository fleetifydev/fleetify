/**
 * The dev servers the Browser panel offers: what the terminal printed an
 * address for (dev-server-store), per folder, and what the session's agent
 * started (an address in its commands' output), newest first.
 */
import { useMemo } from "react";
import { useShallow } from "zustand/react/shallow";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { useDevServerStore } from "@/stores/dev-server-store";
import { detectDevServerUrl } from "@/lib/dev-server-url";

export interface DevServer { url: string; label: string; cwd?: string }

const folderOf = (p: string) => p.replace(/\/+$/, "").split("/").pop() || p;

export function useDevServers(sessionId: string | null): DevServer[] {
  const byCwd = useDevServerStore(useShallow(s => s.byCwd));
  const messages = useChatStore(s => (sessionId ? s.sessions[sessionId]?.messages : undefined));
  const cwd = useAppStore(s => {
    const sess = sessionId ? s.sessions.find(x => x.id === sessionId) : undefined;
    return sess ? sess.worktree_path || sess.project_path || null : null;
  });
  return useMemo(() => {
    const out: DevServer[] = [];
    const seen = new Set<string>();
    const add = (s: DevServer) => { const k = s.url.replace(/\/$/, ""); if (!seen.has(k)) { seen.add(k); out.push(s); } };
    // this session's folder first, then the others the terminal knows
    const entries = Object.entries(byCwd).sort(([a], [b]) => (a === cwd ? -1 : b === cwd ? 1 : 0));
    for (const [dir, e] of entries) {
      const url = e?.manual ?? e?.detected;
      if (url) add({ url, label: folderOf(dir), cwd: dir });
    }
    // what the agent's commands printed, newest first
    const cmdById = new Map<string, string>();
    const agent: DevServer[] = [];
    for (const m of messages ?? []) {
      if (!Array.isArray(m.content)) continue;
      for (const raw of m.content) {
        const b = raw as { type: string; tool_id?: string; input?: Record<string, unknown>; output?: string };
        if (b.type === "tool_use" && b.tool_id && typeof b.input?.command === "string") cmdById.set(b.tool_id, (b.input.command as string).trim().split("\n")[0]!.slice(0, 48));
        if (b.type === "tool_result" && typeof b.output === "string" && b.output) {
          const url = detectDevServerUrl(b.output.slice(-4000));
          if (url) agent.unshift({ url, label: (b.tool_id && cmdById.get(b.tool_id)) || "Started by the agent", cwd: cwd ?? undefined });
        }
      }
    }
    agent.forEach(add);
    return out;
  }, [byCwd, messages, cwd]);
}
