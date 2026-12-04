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

/** The hidden marker on the message that hands a session the reports of the
 *  agents it gave work to, once they are all done (backend
 *  `fleet_mission::AGENT_RESULTS_MARKER`). The backend starts that turn
 *  itself: nobody typed it. */
export const AGENT_RESULTS_MARKER = "[fleet:agent-results]";

/** One report in such a message, as the backend writes it. */
const RESULT_HEADER_RE = /^\[AGENT RESULT: /gm;

/** How many reports `text` holds when it is such a message; null for any
 *  other text. */
export function agentResultsCount(text: string): number | null {
  if (!text.startsWith(AGENT_RESULTS_MARKER)) return null;
  return text.match(RESULT_HEADER_RE)?.length ?? 0;
}

/** The request such a message answers, as the backend quotes it. */
export function agentResultsRequest(text: string): string | null {
  const m = /\nThe user's request:\n([^\n]+)/.exec(text);
  return m?.[1]?.trim() || null;
}

/** The message the live chat holds for the reports while the turn runs:
 *  what the stored one is to the note, without the reports themselves. */
export function agentResultsStub(count: number, request?: string | null): string {
  const parts = [AGENT_RESULTS_MARKER];
  const line = request?.split("\n")[0]?.trim();
  if (line) parts.push("", "The user's request:", line);
  for (let i = 0; i < count; i++) parts.push("[AGENT RESULT: …]");
  return parts.join("\n");
}

/** The note that stands for such a message. */
export function agentResultsNote(count: number, request?: string | null): string {
  const who = count === 1 ? "1 agent reported back" : `${count} agents reported back`;
  if (!request) return who;
  const short = request.length > 60 ? `${request.slice(0, 60).trimEnd()}…` : request;
  return `${who} on “${short}”`;
}

/** Whether `m` is input Fleetify gave the agent, not something the user said:
 *  the agent histories Fleet read, or the reports of the agents a session
 *  gave work to. The chat shows each as a one-line note. */
export function isFleetInputMessage(m: Pick<ChatMessage, "role" | "content">): boolean {
  if (m.role !== "user") return false;
  const first = m.content.find(b => b.type === "text") as { text?: string } | undefined;
  const text = first?.text ?? "";
  return agentHistoryCount(text) !== null || agentResultsCount(text) !== null;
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
