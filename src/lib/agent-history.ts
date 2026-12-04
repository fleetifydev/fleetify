import type { ChatMessage } from "@/types/chat";

/** The hidden marker on the message that gives Fleet the agent histories it
 *  asked for with `[[READ_AGENT:…]]` (backend `AGENT_HISTORY_MARKER` in
 *  `routers/chat.rs`). */
export const AGENT_HISTORY_MARKER = "[fleet:agent-history]";

/** One agent's history in such a message, as the backend writes it
 *  (`inject_agent_context` / `read_agent_histories`): a header line per
 *  agent. The history lines under it start with `[user]` / `[assistant]`. */
const HISTORY_HEADER_RE = /^\[(?:AGENT HISTORY:|No messages found for agent |No agent )/gm;

/** How many agents' histories `text` holds when it is such a message: the
 *  follow-up behind the marker, or a row the backend stored before it had
 *  one (it began with the first history). Null for any other text. */
export function agentHistoryCount(text: string): number | null {
  const legacy = text.startsWith("[AGENT HISTORY:") || text.startsWith("[No messages found for agent ");
  if (!legacy && !text.startsWith(AGENT_HISTORY_MARKER)) return null;
  return text.match(HISTORY_HEADER_RE)?.length ?? 0;
}

/** Whether `m` is the agent histories Fleet read: input for the agent, which
 *  the chat shows as a one-line note, never as something the user said. */
export function isAgentHistoryMessage(m: Pick<ChatMessage, "role" | "content">): boolean {
  if (m.role !== "user") return false;
  const first = m.content.find(b => b.type === "text") as { text?: string } | undefined;
  return agentHistoryCount(first?.text ?? "") !== null;
}

/** The message the live chat holds for the histories Fleet read while its
 *  follow-up turn runs: what the stored one is to the note, without the
 *  histories themselves, which the renderer never gets. */
export function agentHistoryStub(sessionIds: readonly string[]): string {
  const headers = sessionIds.map(id => `[AGENT HISTORY: session ${id.slice(0, 8)}...]`);
  return [AGENT_HISTORY_MARKER, ...headers].join("\n");
}

/** The note that stands for such a message. */
export function agentHistoryNote(count: number): string {
  if (count <= 0) return "Read agent history";
  return count === 1 ? "Read 1 agent's history" : `Read ${count} agents' history`;
}
