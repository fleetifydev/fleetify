import { describe, it, expect } from "vitest";
import { attachToolResults } from "@/lib/tool-results";
import type { ChatMessage, ContentBlock } from "@/types/chat";

const message = (id: string, role: ChatMessage["role"], content: ContentBlock[]): ChatMessage =>
  ({ id, role, content, timestamp: "2026-11-27T10:00:00Z" });
const call = (toolId: string): ContentBlock =>
  ({ type: "tool_use", tool_id: toolId, tool_name: "Write", input: { file_path: "/work/app/e2e.txt", content: "a\nb" } });
const result = (toolId: string, isError = false): ContentBlock =>
  ({ type: "tool_result", tool_id: toolId, output: isError ? "rejected" : "done", is_error: isError });
const text = (value: string): ContentBlock => ({ type: "text", text: value });

describe("attachToolResults", () => {
  // A transcript of the CLI keeps a tool call and its result in two
  // entries: the call in an assistant entry, the result in the user entry
  // after it. The chat reads a call's outcome from the message the call is
  // in, so a mirrored call would show as done whatever came of it.

  it("gives a tool call the result that comes in a later message", () => {
    const messages = [
      message("u1", "user", [text("write the file")]),
      message("a1", "assistant", [text("on it"), call("t1")]),
      message("r1", "user", [result("t1", true)]),
      message("a2", "assistant", [text("you said no")]),
    ];

    const shown = attachToolResults(messages);

    expect(shown.map((m) => m.id)).toEqual(["u1", "a1", "r1", "a2"]);
    expect(shown[1]!.content).toEqual([text("on it"), call("t1"), result("t1", true)]);
    // Every other message is the one that was given.
    expect(shown[0]).toBe(messages[0]);
    expect(shown[2]).toBe(messages[2]);
    expect(shown[3]).toBe(messages[3]);
    // And what was given is not changed.
    expect(messages[1]!.content).toEqual([text("on it"), call("t1")]);
  });

  it("matches each result to its own call, across messages", () => {
    const messages = [
      message("a1", "assistant", [call("t1"), call("t2")]),
      message("r2", "user", [result("t2", true)]),
      message("r1", "user", [result("t1")]),
      message("a2", "assistant", [call("t3")]),
      message("r3", "user", [result("t3")]),
    ];

    const shown = attachToolResults(messages);

    expect(shown[0]!.content).toEqual([call("t1"), call("t2"), result("t2", true), result("t1")]);
    expect(shown[3]!.content).toEqual([call("t3"), result("t3")]);
  });

  it("leaves a call alone that has its result beside it, as a turn of Fleetify's has", () => {
    const messages = [
      message("a1", "assistant", [call("t1"), result("t1")]),
      // A later entry with the same id changes nothing about it.
      message("r1", "user", [result("t1", true)]),
    ];

    expect(attachToolResults(messages)).toBe(messages);
  });

  it("returns the list it was given when there is nothing to attach", () => {
    const messages = [
      message("u1", "user", [text("hello")]),
      message("a1", "assistant", [text("hi"), call("t1")]),
      // A result whose call is not on the page, and one that names none.
      message("r1", "user", [result("t9"), result("")]),
    ];

    expect(attachToolResults(messages)).toBe(messages);
    expect(attachToolResults([])).toEqual([]);
  });

  it("gives back the same message for the same call and result, so nothing renders twice", () => {
    const messages = [
      message("a1", "assistant", [call("t1")]),
      message("r1", "user", [result("t1", true)]),
    ];

    const first = attachToolResults(messages);
    // The list grows by a message, as it does with every new entry.
    const second = attachToolResults([...messages, message("a2", "assistant", [text("ok")])]);

    expect(second[0]).toBe(first[0]);
  });
});
