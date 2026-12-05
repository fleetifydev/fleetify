import type { ChatMessage, ToolResultBlock } from "@/types/chat";

/** What an assistant message was last shown as, by the results that were
 *  attached to it. A message of the store is never changed in place, so the
 *  message itself is the key, and it goes when the message does. */
const attached = new WeakMap<ChatMessage, { results: ToolResultBlock[]; shown: ChatMessage }>();

/** `message` with `results` after its own blocks. The same call with the
 *  same results gives back the same object, so a list that is built again
 *  for every new message doesn't make each tool row render again. */
function withResults(message: ChatMessage, results: ToolResultBlock[]): ChatMessage {
  const before = attached.get(message);
  if (before && before.results.length === results.length && before.results.every((r, i) => r === results[i])) {
    return before.shown;
  }
  const shown = { ...message, content: [...message.content, ...results] };
  attached.set(message, { results, shown });
  return shown;
}

/** The messages as the chat shows them: each tool call together with its
 *  result, when the result came in a later message.
 *
 *  A turn Fleetify runs stores a call and its result in one assistant
 *  message, and the chat reads a call's outcome from the message the call
 *  is in. A transcript of the CLI keeps them in two entries, the call in an
 *  assistant entry and the result in the user entry after it, and that is
 *  how a mirrored conversation is stored. Read as it is, such a call has no
 *  outcome: a write the user rejected in the terminal reads like one that
 *  went through.
 *
 *  So a result is put after the blocks of the nearest earlier assistant
 *  message that makes its call and holds no result for it. The message the
 *  result came in stays as it is (the chat shows nothing for a result of
 *  its own), and so does every message nothing is attached to: the list
 *  given is returned when there is nothing to attach. */
export function attachToolResults(messages: ChatMessage[]): ChatMessage[] {
  /** Calls still without a result, by id: the index of their message. */
  const waiting = new Map<string, number>();
  const found = new Map<number, ToolResultBlock[]>();

  messages.forEach((message, index) => {
    if (message.role === "assistant") {
      const own = new Set<string>();
      for (const block of message.content) {
        if (block.type === "tool_result" && block.tool_id) own.add(block.tool_id);
      }
      for (const block of message.content) {
        if (block.type !== "tool_use" || !block.tool_id) continue;
        if (own.has(block.tool_id)) waiting.delete(block.tool_id);
        else waiting.set(block.tool_id, index);
      }
    } else if (message.role === "user") {
      for (const block of message.content) {
        if (block.type !== "tool_result" || !block.tool_id) continue;
        const at = waiting.get(block.tool_id);
        if (at === undefined) continue;
        waiting.delete(block.tool_id);
        const results = found.get(at);
        if (results) results.push(block);
        else found.set(at, [block]);
      }
    }
  });

  if (found.size === 0) return messages;
  return messages.map((message, index) => {
    const results = found.get(index);
    return results ? withResults(message, results) : message;
  });
}
