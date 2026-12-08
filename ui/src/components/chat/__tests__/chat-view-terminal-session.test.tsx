import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act, waitFor, cleanup, fireEvent } from "@testing-library/react";

// The chat view mounts here, around a stand-in for its two heaviest parts:
// the composer and the session toolbar. What is under test is the view's own
// wiring, and the real ones make this file one of the slowest in the suite.
// Its backend calls are answered below and its socket is never opened, so
// nothing reaches the network.
vi.mock("../chat-input", () => ({ ChatInput: () => <div data-testid="composer" /> }));
vi.mock("../session-toolbar", () => ({ SessionToolbar: () => null }));
vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
const apiFetch = vi.hoisted(() => vi.fn<(url: string, init?: RequestInit) => Promise<Response>>());
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch,
  fetchMessages: vi.fn(async () => []),
  fetchClaudeHistory: vi.fn(async () => []),
}));

import { ChatView } from "../chat-view";
import * as api from "@/lib/api";
import { wsManager } from "@/services/ws-manager";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { __resetSessionEstablishedCache } from "@/lib/session-established";
import type { Session } from "@/types/session";

/** A Claude Code session that is open in a terminal, as the list returns it
 *  before the user has opened it in Fleetify. */
const row = (fields: Partial<Session> = {}): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default",
  created_at: "2026-11-27T00:00:00Z",
  origin: "cli", external_where: "terminal", external_state: "working",
  external_seen_at: "2026-11-27T10:00:00Z", viewed_at: null,
  ...fields,
} as Session);

const VIEWED = "POST /api/sessions/row-1/viewed";
const STATUS_LINE = /Open in a terminal|Running in the background/;

/** The "this row was opened" requests sent so far, as "METHOD url". */
const marks = () => apiFetch.mock.calls
  .map(([url, init]) => `${init?.method ?? "GET"} ${url}`)
  .filter((request) => request.endsWith("/viewed"));

/** Lets what the view started on mount finish, inside act. */
const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });

/** Opens `session` in the chat view. */
async function openChat(session: Session) {
  useAppStore.setState({ sessions: [session], activeSessionId: session.id });
  render(<ChatView />);
  await settle();
}

/** The list poll's next answer: the same row, as the backend now has it. */
const poll = (fields: Partial<Session>) =>
  act(async () => { useAppStore.setState({ sessions: [row(fields)] }); });

const initial = useAppStore.getState();

beforeEach(() => {
  apiFetch.mockReset();
  apiFetch.mockImplementation(async () => new Response("{}", { status: 200 }));
  vi.mocked(api.fetchMessages).mockClear();
  vi.mocked(api.fetchClaudeHistory).mockClear();
  useChatStore.setState({ sessions: {} });
  vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));
  vi.spyOn(wsManager, "ensureConnected").mockResolvedValue(undefined as unknown as WebSocket);
});

afterEach(() => {
  // Unmount first: resetting the store under a mounted view would render it
  // once more, as the Fleet hub.
  cleanup();
  useAppStore.setState(initial, true);
  // A session the view greeted is latched as past its setup, on disk.
  localStorage.clear();
  __resetSessionEstablishedCache();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("ChatView — a session open in a terminal", () => {
  it("says so in a line directly above the composer", async () => {
    await openChat(row());
    const line = screen.getByText("Open in a terminal · Working");
    expect(screen.getByTestId("composer").previousElementSibling).toBe(line.parentElement);
  });

  it("follows the row as the list poll refreshes it, and marks it viewed once", async () => {
    await openChat(row());
    await waitFor(() => expect(marks()).toEqual([VIEWED]));

    await poll({ external_state: "needs_you", external_seen_at: "2026-11-27T10:00:05Z" });
    expect(screen.getByText("Open in a terminal · Waiting for you")).toBeInTheDocument();

    // The terminal closes it: the line goes, and the row is still unviewed as
    // far as this list answer knows.
    await poll({ external_where: null, external_state: null, external_seen_at: "2026-11-27T10:00:10Z" });
    expect(screen.queryByText(STATUS_LINE)).toBeNull();

    await poll({ external_where: null, external_state: null, viewed_at: "2026-11-27T10:00:01Z" });
    await settle();
    expect(marks()).toEqual([VIEWED]);
  });

  it("has no line and sends no mark for a session only Fleetify has", async () => {
    await openChat(row({ origin: null, external_where: null, external_state: null, external_seen_at: null }));
    expect(screen.getByTestId("composer")).toBeInTheDocument();
    expect(screen.queryByText(STATUS_LINE)).toBeNull();
    expect(marks()).toEqual([]);
  });
});

/** A session Fleetify started itself and no terminal ever had open. */
const PLAIN = { origin: null, external_where: null, external_state: null, external_seen_at: null } as const;

describe("ChatView — the history of a terminal-linked session", () => {
  // A linked row's conversation is mirrored into its stored messages, and
  // the chat shows those. Until the mirror has stored any, the row would
  // open empty: a background row of an earlier version that the mirror
  // never reaches, or a row opened the moment it was surfaced. So with no
  // stored messages the conversation is read straight from the CLI's
  // files, as for any session that resumes a Claude conversation.

  /** The conversation as `GET /sessions/:id/claude-history` returns it:
   *  already in the chat's shape, under the transcript's own ids. */
  const FROM_THE_CLI = [{
    id: "5f0c3c0e-0001", role: "user", timestamp: "2026-11-27T09:59:00.000Z",
    content: [{ type: "text", text: "run the tests" }],
  }];
  /** The same message once the mirror has stored it, under an id of its own. */
  const STORED = [{
    id: "m1", session_id: "row-1", role: "user", timestamp: "2026-11-27T09:59:00.000Z",
    content: JSON.stringify([{ type: "text", text: "run the tests" }]),
  }];

  it("is read from the CLI's files while the mirror has stored nothing", async () => {
    vi.mocked(api.fetchClaudeHistory).mockResolvedValueOnce(FROM_THE_CLI);
    await openChat(row({ claude_session_id: "c0ffee" }));
    expect(api.fetchMessages).toHaveBeenCalledWith("row-1", { limit: 50 });
    expect(api.fetchClaudeHistory).toHaveBeenCalledWith("row-1");
    expect(screen.getByText("run the tests")).toBeInTheDocument();
  });

  it("is read from them for a background row of an earlier version, which no terminal has open", async () => {
    vi.mocked(api.fetchClaudeHistory).mockResolvedValueOnce(FROM_THE_CLI);
    await openChat(row({ origin: "claude-bg", external_where: null, external_state: null, claude_session_id: "c0ffee" }));
    expect(api.fetchClaudeHistory).toHaveBeenCalledWith("row-1");
    expect(screen.getByText("run the tests")).toBeInTheDocument();
  });

  it("is read from them for a Fleetify session that was once open in a terminal", async () => {
    vi.mocked(api.fetchClaudeHistory).mockResolvedValueOnce(FROM_THE_CLI);
    await openChat(row({ ...PLAIN, external_seen_at: "2026-11-27T10:00:00Z", claude_session_id: "c0ffee" }));
    expect(api.fetchClaudeHistory).toHaveBeenCalledWith("row-1");
    expect(screen.getByText("run the tests")).toBeInTheDocument();
  });

  it("isn't read from them once the mirror has stored messages", async () => {
    vi.mocked(api.fetchMessages).mockResolvedValueOnce(STORED);
    await openChat(row({ claude_session_id: "c0ffee" }));
    expect(screen.getByText("run the tests")).toBeInTheDocument();
    expect(api.fetchClaudeHistory).not.toHaveBeenCalled();
  });

  it("gives way to what the mirror stores, so nothing is on screen twice", async () => {
    vi.mocked(api.fetchClaudeHistory).mockResolvedValueOnce(FROM_THE_CLI);
    await openChat(row({ claude_session_id: "c0ffee" }));
    expect(screen.getAllByText("run the tests")).toHaveLength(1);

    // The mirror stores the same conversation under ids of its own.
    vi.mocked(api.fetchMessages).mockResolvedValueOnce(STORED);
    await act(async () => {
      (wsManager as unknown as { handleSharedEvent: (evt: MessageEvent) => void }).handleSharedEvent({
        data: JSON.stringify({ type: "transcript_imported", session_id: "row-1", count: 1, removed: 0 }),
      } as MessageEvent);
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(screen.getAllByText("run the tests")).toHaveLength(1);
    expect(useChatStore.getState().sessions["row-1"]!.messages.map((m) => m.id)).toEqual(["m1"]);
  });

  it("is read from them for a session only Fleetify has", async () => {
    await openChat(row({ ...PLAIN, claude_session_id: "c0ffee" }));
    expect(api.fetchClaudeHistory).toHaveBeenCalledWith("row-1");
  });

  it("isn't asked for when the row names no conversation", async () => {
    await openChat(row({ claude_session_id: undefined }));
    expect(api.fetchClaudeHistory).not.toHaveBeenCalled();
  });
});

describe("ChatView — a tool call the terminal user said no to", () => {
  // The mirror stores a transcript entry by entry: the call in an assistant
  // message, its result in the user message after it, and the CLI's word
  // that the user stopped it as a notice. The row of the call says how it
  // ended. It must not read as done: in the real-app run, a write the user
  // had rejected showed as "Wrote e2e.txt +2", with no file on disk.
  const stored = (id: string, role: string, content: unknown[]) => ({
    id, session_id: "row-1", role, timestamp: `2026-11-27T10:00:0${id.slice(1)}Z`,
    content: JSON.stringify(content),
  });
  const REJECTED = [
    stored("m1", "user", [{ type: "text", text: "write e2e.txt" }]),
    stored("m2", "assistant", [{
      type: "tool_use", tool_id: "toolu_1", tool_name: "Write",
      input: { file_path: "/work/app/e2e.txt", content: "a\nb" },
    }]),
    stored("m3", "user", [{
      type: "tool_result", tool_id: "toolu_1", is_error: true,
      output: "The user doesn't want to proceed with this tool use. The tool use was rejected.",
    }]),
    stored("m4", "system", [{ type: "text", text: "Interrupted by the user during a tool call" }]),
  ];

  it("shows the call as failed", async () => {
    vi.mocked(api.fetchMessages).mockResolvedValueOnce(REJECTED);
    await openChat(row({ claude_session_id: "c0ffee" }));

    const call = screen.getByText(/Wrote e2e\.txt/);
    expect(call.closest("button")).toHaveTextContent("failed");
  });

  it("shows a call that went through without that word", async () => {
    const done = REJECTED.slice(0, 2).concat(stored("m3", "user", [{
      type: "tool_result", tool_id: "toolu_1", is_error: false, output: "File created",
    }]));
    vi.mocked(api.fetchMessages).mockResolvedValueOnce(done);
    await openChat(row({ claude_session_id: "c0ffee" }));

    expect(screen.getByText(/Wrote e2e\.txt/).closest("button")).not.toHaveTextContent("failed");
  });

  it("shows the interruption as a notice", async () => {
    vi.mocked(api.fetchMessages).mockResolvedValueOnce(REJECTED);
    await openChat(row({ claude_session_id: "c0ffee" }));

    expect(screen.getByText("Interrupted by the user during a tool call")).toBeInTheDocument();
  });
});

describe("ChatView — Clear chat on a terminal-linked session", () => {
  const STORED = [{
    id: "m1", session_id: "row-1", role: "user", timestamp: "2026-11-27T10:00:00Z",
    content: JSON.stringify([{ type: "text", text: "run the tests" }]),
  }];
  /** Opens the session menu under the chat's title, where Clear chat lives
   *  beside the session's other actions, and returns its Clear chat row. The
   *  menu must have opened (its Rename row is always there), so a missing
   *  Clear chat row means the menu left it out. */
  const clearButton = () => {
    fireEvent.click(screen.getByTitle("Session menu"));
    expect(screen.getByRole("menuitem", { name: /^Rename/ })).toBeInTheDocument();
    return screen.queryByRole("menuitem", { name: /^Clear chat/ });
  };

  it("isn't offered: the backend refuses to clear a mirrored conversation", async () => {
    vi.mocked(api.fetchMessages).mockResolvedValueOnce(STORED);
    await openChat(row());
    expect(screen.getByText("run the tests")).toBeInTheDocument();
    expect(clearButton()).toBeNull();
  });

  it("isn't offered once the terminal has closed the session either", async () => {
    vi.mocked(api.fetchMessages).mockResolvedValueOnce(STORED);
    await openChat(row({ external_where: null, external_state: null }));
    expect(screen.getByText("run the tests")).toBeInTheDocument();
    expect(clearButton()).toBeNull();
  });

  it("is offered on a session only Fleetify has", async () => {
    vi.mocked(api.fetchMessages).mockResolvedValueOnce(STORED);
    await openChat(row(PLAIN));
    expect(screen.getByText("run the tests")).toBeInTheDocument();
    expect(clearButton()).toBeInTheDocument();
  });
});

describe("ChatView — a chat that follows the terminal", () => {
  const stored = (id: string, role: string, text: string) => ({
    id, session_id: "row-1", role, timestamp: `2026-11-27T10:00:0${id.slice(1)}Z`,
    content: JSON.stringify([{ type: "text", text }]),
  });

  /** The backend's word that it mirrored new transcript lines, as the socket
   *  hands it on, and time for the view to fetch and show them. */
  const imported = (count: number) => act(async () => {
    (wsManager as unknown as { handleSharedEvent: (evt: MessageEvent) => void }).handleSharedEvent({
      data: JSON.stringify({ type: "transcript_imported", session_id: "row-1", count, removed: 0 }),
    } as MessageEvent);
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

  it("shows what the terminal wrote while the chat is open", async () => {
    vi.mocked(api.fetchMessages).mockResolvedValueOnce([stored("m1", "user", "run the tests")]);
    await openChat(row());
    expect(screen.getByText("run the tests")).toBeInTheDocument();

    vi.mocked(api.fetchMessages).mockResolvedValueOnce([
      stored("m1", "user", "run the tests"),
      stored("m2", "assistant", "All 42 tests pass."),
    ]);
    await imported(1);

    expect(screen.getByText("run the tests")).toBeInTheDocument();
    expect(screen.getByText("All 42 tests pass.")).toBeInTheDocument();
  });

  it("fills a chat that was opened before anything was mirrored", async () => {
    await openChat(row());
    expect(screen.queryByText("run the tests")).toBeNull();

    vi.mocked(api.fetchMessages).mockResolvedValueOnce([stored("m1", "user", "run the tests")]);
    await imported(1);

    expect(screen.getByText("run the tests")).toBeInTheDocument();
  });

  it("still says why a send was refused, where it said so, after the terminal wrote more", async () => {
    const REFUSAL = "Open in a terminal. Close it there to continue here.";
    /** A stored message `seconds` from now: before the refusal, or after it. */
    const around = (id: string, role: string, text: string, seconds: number) =>
      ({ ...stored(id, role, text), timestamp: new Date(Date.now() + seconds * 1000).toISOString() });
    const before = around("m1", "user", "run the tests", -60);
    vi.mocked(api.fetchMessages).mockResolvedValueOnce([before]);
    await openChat(row());

    await act(async () => {
      (wsManager as unknown as { handleSharedEvent: (evt: MessageEvent) => void }).handleSharedEvent({
        data: JSON.stringify({
          type: "external_open", session_id: "row-1", open: true, where: "terminal",
          state: "working", release: "guided", can_copy: false,
        }),
      } as MessageEvent);
    });
    expect(screen.getByRole("alert")).toHaveTextContent(REFUSAL);

    vi.mocked(api.fetchMessages).mockResolvedValueOnce([before, around("m2", "assistant", "All 42 tests pass.", 60)]);
    await imported(1);

    const said = screen.getByText("run the tests");
    const why = screen.getByRole("alert");
    const answer = screen.getByText("All 42 tests pass.");
    expect(why).toHaveTextContent(REFUSAL);
    // In reading order: what was said, why the send was refused, what the
    // terminal wrote after it.
    expect(said.compareDocumentPosition(why) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(why.compareDocumentPosition(answer) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});

describe("ChatView — the greeting of a new session", () => {
  // A session with a folder and nothing said yet gets a hidden first prompt
  // that has the agent look at the project. A terminal-linked row is the
  // user's own conversation, not a session being set up: there the prompt
  // would become a turn nobody asked for, or be refused while the terminal
  // has it open.
  const INTRO_DELAY_MS = 2_000;

  /** Opens `session` and waits past the moment the hidden prompt is sent. */
  async function openAndWait(session: Session) {
    const sendInternal = vi.spyOn(wsManager, "sendInternal").mockResolvedValue(undefined);
    vi.useFakeTimers();
    try {
      useAppStore.setState({ sessions: [session], activeSessionId: session.id });
      render(<ChatView />);
      await act(async () => { await vi.advanceTimersByTimeAsync(INTRO_DELAY_MS + 500); });
    } finally {
      vi.useRealTimers();
    }
    return sendInternal;
  }

  const title = () => useAppStore.getState().sessions[0]!.title;

  it("is never sent to a session surfaced from a terminal", async () => {
    const sendInternal = await openAndWait(row({ claude_session_id: "c0ffee" }));

    expect(sendInternal).not.toHaveBeenCalled();
    expect(title()).toBe("Fix the flaky test");
    expect(screen.queryByText(/Taking a quick look/)).toBeNull();
  });

  it("is never sent to one the terminal has closed, or to a Fleetify session once open in a terminal", async () => {
    const closed = await openAndWait(row({ external_where: null, external_state: null }));
    expect(closed).not.toHaveBeenCalled();
    cleanup();

    const onceOpen = await openAndWait(row({ ...PLAIN, external_seen_at: "2026-11-27T10:00:00Z" }));
    expect(onceOpen).not.toHaveBeenCalled();
    expect(title()).toBe("Fix the flaky test");
  });

  it("is still sent to a new session only Fleetify has", async () => {
    const sendInternal = await openAndWait(row(PLAIN));

    expect(sendInternal).toHaveBeenCalledTimes(1);
    expect(sendInternal).toHaveBeenCalledWith("row-1", expect.stringContaining("[fleet:auto-intro]"));
    expect(title()).toBe("app");
  });
});
