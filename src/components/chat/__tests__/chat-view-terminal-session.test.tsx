import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act, waitFor, cleanup } from "@testing-library/react";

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
  useChatStore.setState({ sessions: {} });
  vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));
  vi.spyOn(wsManager, "ensureConnected").mockResolvedValue(undefined as unknown as WebSocket);
});

afterEach(() => {
  // Unmount first: resetting the store under a mounted view would render it
  // once more, as the Fleet hub.
  cleanup();
  useAppStore.setState(initial, true);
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
});
