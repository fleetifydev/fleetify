import type { SessionChatState } from "@/stores/chat-store";

/** One short line on what an agent is at, for its sidebar row: what it asks
 *  you, the tool it is running, the last line it is writing, or the first
 *  line of its last reply. Empty when this window has nothing on it yet (its
 *  chat hasn't loaded). A string, so the row re-renders only when it changes. */
export function agentDetail(cs: SessionChatState | undefined): string {
  if (!cs) return "";
  if (cs.askQuestion?.questions[0]?.question) return oneLine(cs.askQuestion.questions[0].question);
  if (cs.permissionRequest) return `Approve ${toolPhrase(cs.permissionRequest.tool_name, cs.permissionRequest.input ?? cs.permissionRequest.command)}?`;
  const calls = Object.values(cs.activeToolCalls ?? {});
  const call = calls[calls.length - 1];
  if (call) return toolPhrase(call.name, call.input);
  if (cs.streamingText.trim()) return oneLine(lastLine(cs.streamingText));
  for (let i = cs.messages.length - 1; i >= 0; i--) {
    const m = cs.messages[i]!;
    if (m.role !== "assistant") continue;
    for (const b of m.content) {
      const text = (b as { type?: string; text?: unknown }).type === "text" ? (b as { text?: unknown }).text : null;
      if (typeof text === "string" && text.trim()) return oneLine(text);
    }
  }
  return "";
}

/** The first thing the user asked in this session, on one line: the row's
 *  title when the session still carries its project's name. */
export function firstAsk(cs: SessionChatState | undefined): string {
  for (const m of cs?.messages ?? []) {
    if (m.role !== "user") continue;
    for (const b of m.content) {
      const text = (b as { type?: string; text?: unknown }).type === "text" ? (b as { text?: unknown }).text : null;
      if (typeof text === "string" && text.trim()) return oneLine(text);
    }
  }
  return "";
}

/** "Edit CheckoutForm.tsx", "Bash npm test": the tool and what it works on. */
function toolPhrase(name: string, input: unknown): string {
  const tool = name.replace(/^mcp__[^_]+__/, "");
  let on = "";
  if (typeof input === "string") on = input;
  else if (input && typeof input === "object") {
    const o = input as Record<string, unknown>;
    const v = o.file_path ?? o.path ?? o.command ?? o.pattern ?? o.url ?? o.query;
    if (typeof v === "string") on = v;
  }
  on = on.includes("/") && !on.includes(" ") ? on.split("/").filter(Boolean).pop() ?? on : on;
  return oneLine(on ? `${tool} ${on}` : tool);
}

const lastLine = (t: string) => t.trim().split("\n").filter(l => l.trim()).pop() ?? "";

/** The first line, without markdown marks, at most a row long. */
function oneLine(t: string): string {
  const line = t.trim().split("\n").find(l => l.trim()) ?? "";
  // emphasis marks go; an underscore inside a word (rate_limit.rs) stays
  const plain = line.replace(/[`*#>]+/g, "").replace(/(^|\s)_+|_+(?=\s|$)/g, "$1").replace(/\s+/g, " ").trim();
  return plain.length > 90 ? `${plain.slice(0, 89)}…` : plain;
}
