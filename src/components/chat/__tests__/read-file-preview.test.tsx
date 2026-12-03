import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, act, cleanup } from "@testing-library/react";

// A Read row whose tool result carried no file body shows a preview the app
// reads itself. Only once the read has succeeded, and only for a file inside
// the session's folder: an agent can name any path, and a read that failed or
// was refused must not show the file anyway.

const backendFetch = vi.hoisted(() => vi.fn(async (_url: string) => new Response(JSON.stringify({ content: "fn main() {}" }))));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  backendFetch,
}));

import { MessageContent } from "../message-content";
import { useAppStore } from "@/stores/app-store";
import type { ChatMessage } from "@/types/chat";
import type { Session } from "@/types/session";

const initialApp = useAppStore.getState();

const session = {
  id: "s1", title: "Read things", tool: "claude-code", status: "idle",
  project_path: "/work/app", worktree_path: null, permission_mode: "default",
  pinned: false, created_at: "2026-11-27T00:00:00Z",
} as unknown as Session;

/** An assistant message with one Read of `path`, and its result when given. */
function readMessage(path: string, result?: { output: string; is_error: boolean }): ChatMessage {
  const content: unknown[] = [
    { type: "tool_use", tool_id: "t1", tool_name: "Read", input: { file_path: path } },
  ];
  if (result) content.push({ type: "tool_result", tool_id: "t1", ...result });
  return { id: "m1", role: "assistant", content, timestamp: new Date(0).toISOString() } as ChatMessage;
}

/** The paths the preview asked the backend to read. */
function previewReads(): string[] {
  return backendFetch.mock.calls
    .map(([url]) => String(url))
    .filter((url) => url.startsWith("/api/fs/file"))
    .map((url) => decodeURIComponent(url.split("path=")[1] ?? ""));
}

async function show(message: ChatMessage) {
  await act(async () => { render(<MessageContent message={message} />); });
}

beforeEach(() => {
  backendFetch.mockClear();
  useAppStore.setState({ sessions: [session], activeSessionId: "s1" });
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
});

describe("Read row preview", () => {
  it("reads a file inside the session's folder once the read succeeded", async () => {
    await show(readMessage("/work/app/src/main.rs", { output: "", is_error: false }));

    expect(previewReads()).toEqual(["/work/app/src/main.rs"]);
  });

  it("reads nothing outside the session's folder", async () => {
    await show(readMessage("/home/me/.ssh/id_ed25519", { output: "", is_error: false }));
    await show(readMessage("/work/app/../app-secrets/.env", { output: "", is_error: false }));

    expect(previewReads()).toEqual([]);
  });

  it("reads nothing for a read that failed or was refused", async () => {
    await show(readMessage("/work/app/src/main.rs", { output: "", is_error: true }));

    expect(previewReads()).toEqual([]);
  });

  it("reads nothing while the read is still running", async () => {
    await show(readMessage("/work/app/src/main.rs"));

    expect(previewReads()).toEqual([]);
  });

  it("reads nothing without an active session", async () => {
    useAppStore.setState({ sessions: [], activeSessionId: null });

    await show(readMessage("/work/app/src/main.rs", { output: "", is_error: false }));

    expect(previewReads()).toEqual([]);
  });
});
