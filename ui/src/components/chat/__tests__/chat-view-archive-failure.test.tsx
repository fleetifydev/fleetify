import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act, cleanup, fireEvent } from "@testing-library/react";

// Archiving takes a session out of the list at once and asks the backend
// after. When the backend says no, the session comes back, its chat says
// why, and the user is taken back to it if they are still where archiving
// it left them. The view mounts around a stand-in composer that, like the
// real one, keeps what was typed and attached in its own state: closing it
// or keying it to another session throws that away.
vi.mock("../chat-input", async () => {
  const { useState } = await import("react");
  return {
    ChatInput: () => {
      const [text, setText] = useState("");
      const [files, setFiles] = useState<string[]>([]);
      return (
        <div data-testid="composer">
          <textarea aria-label="Message" value={text} onChange={(e) => setText(e.target.value)} />
          <button type="button" onClick={() => setFiles((f) => [...f, "notes.md"])}>Attach</button>
          {files.map((f) => <span key={f}>{f}</span>)}
        </div>
      );
    },
  };
});
vi.mock("../session-toolbar", () => ({ SessionToolbar: () => null }));
vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("{}", { status: 200 })),
  archiveSession: vi.fn(),
  fetchMessages: vi.fn(async () => []),
  fetchClaudeHistory: vi.fn(async () => []),
}));

import { ChatView } from "../chat-view";
import * as api from "@/lib/api";
import { archiveSessionNow } from "@/lib/session-actions";
import { wsManager } from "@/services/ws-manager";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { __resetSessionEstablishedCache } from "@/lib/session-established";
import type { Session } from "@/types/session";

const SESSION = {
  id: "s1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default",
  created_at: "2026-11-27T00:00:00Z", viewed_at: null,
} as Session;

/** Its history as `GET /sessions/:id/messages` returns it. */
const STORED = [{
  id: "m1", session_id: "s1", role: "user", timestamp: "2026-11-27T09:59:00.000Z",
  content: JSON.stringify([{ type: "text", text: "run the tests" }]),
}];

/** Lets what the view started finish, inside act. */
const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });

/** Archives the session; the backend's answer waits for the call returned. */
async function archiveThatWillFail(): Promise<() => Promise<void>> {
  let fail!: (e: Error) => void;
  vi.mocked(api.archiveSession).mockReturnValueOnce(new Promise((_, reject) => { fail = reject; }));
  await act(async () => { archiveSessionNow(SESSION); });
  return async () => {
    // The failure is logged too; that log isn't what is under test.
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    fail(new Error("database is locked"));
    await settle();
    logged.mockRestore();
  };
}

const said = () => (useChatStore.getState().sessions["s1"]?.messages ?? [])
  .flatMap((m) => m.content)
  .map((b) => (b as { text?: string }).text ?? "");

const initial = useAppStore.getState();

beforeEach(async () => {
  vi.mocked(api.fetchMessages).mockReset().mockResolvedValue(STORED);
  vi.mocked(api.archiveSession).mockReset();
  useChatStore.setState({ sessions: {} });
  vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));
  vi.spyOn(wsManager, "ensureConnected").mockResolvedValue(undefined as unknown as WebSocket);
  useAppStore.setState({ sessions: [SESSION], activeSessionId: "s1" });
  render(<ChatView />);
  await settle();
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initial, true);
  localStorage.clear();
  __resetSessionEstablishedCache();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("ChatView — an archive the backend refuses", () => {
  it("takes the user back to the session when they haven't gone anywhere", async () => {
    const fail = await archiveThatWillFail();
    expect(useAppStore.getState().sessions).toEqual([]);

    await fail();

    expect(useAppStore.getState().sessions.map((s) => s.id)).toEqual(["s1"]);
    expect(useAppStore.getState().activeSessionId).toBe("s1");
  });

  it("keeps the reason in its chat once the history loads", async () => {
    const fail = await archiveThatWillFail();
    vi.mocked(api.fetchMessages).mockClear();

    await fail();

    // Back on the session, the view loaded its history again: the stored
    // page and the reason are both there.
    expect(api.fetchMessages).toHaveBeenCalledWith("s1", { limit: 50 });
    expect(screen.getByText("run the tests")).toBeInTheDocument();
    expect(said()).toContainEqual(expect.stringContaining("wasn't archived (database is locked)"));
  });

  it("leaves a New session composer opened meanwhile as it is", async () => {
    const fail = await archiveThatWillFail();
    await act(async () => { await useAppStore.getState().openComposer(); });
    fireEvent.change(screen.getByLabelText("Message"), { target: { value: "half a thought" } });
    fireEvent.click(screen.getByText("Attach"));

    await fail();

    expect(useAppStore.getState().composer.open).toBe(true);
    expect(useAppStore.getState().activeSessionId).toBeNull();
    expect(screen.getByLabelText("Message")).toHaveValue("half a thought");
    expect(screen.getByText("notes.md")).toBeInTheDocument();
    // The session is still back in the list, and its chat still says why.
    expect(useAppStore.getState().sessions.map((s) => s.id)).toContain("s1");
    expect(said()).toContainEqual(expect.stringContaining("wasn't archived"));
  });
});
