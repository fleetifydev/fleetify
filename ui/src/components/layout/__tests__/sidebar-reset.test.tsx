import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, cleanup } from "@testing-library/react";

// "Reset session" in a row's menu. A reset drops the id of the conversation
// the row resumes, and the sidebar mirrors that in the store at once. The
// backend keeps the id of a terminal-linked row, so the store must too.

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
// The list scrolls through Lenis, which needs a layout this DOM doesn't have.
vi.mock("lenis/react", () => ({ ReactLenis: ({ children }: { children: React.ReactNode }) => <div>{children}</div> }));
vi.mock("../account-footer", () => ({ AccountFooter: () => null }));
const resetSession = vi.hoisted(() => vi.fn<(id: string) => Promise<{ ok: boolean; status: string; claude_session_id: string | null }>>());
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("{}", { status: 200 })),
  fetchBulkStats: vi.fn(async () => ({})),
  resetSession,
}));

import { Sidebar } from "../sidebar";
import { useAppStore } from "@/stores/app-store";
import type { Session } from "@/types/session";

const row = (fields: Partial<Session> = {}): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "error",
  project_path: "/work/app", permission_mode: "default", pinned: false,
  claude_session_id: "c0ffee", created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const initialApp = useAppStore.getState();

/** Reset `session` from its row's menu, with the confirm answered yes. */
async function resetFromMenu(session: Session) {
  useAppStore.setState({ sessions: [session] });
  await act(async () => { render(<Sidebar />); });
  fireEvent.contextMenu(screen.getByText(session.title).closest("button")!);
  await act(async () => { fireEvent.click(screen.getByText("Reset session")); });
}

const stored = () => useAppStore.getState().sessions[0]!;

beforeEach(() => {
  resetSession.mockReset();
  vi.stubGlobal("confirm", vi.fn(() => true));
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
  vi.unstubAllGlobals();
});

describe("Sidebar — Reset session", () => {
  it("drops the resume id of a session only Fleetify has", async () => {
    resetSession.mockResolvedValue({ ok: true, status: "idle", claude_session_id: null });
    await resetFromMenu(row());

    expect(resetSession).toHaveBeenCalledWith("row-1");
    expect(stored()).toMatchObject({ status: "idle", claude_session_id: null });
  });

  it("keeps the id of a session surfaced from a terminal, as the backend does", async () => {
    resetSession.mockResolvedValue({ ok: true, status: "idle", claude_session_id: "c0ffee" });
    await resetFromMenu(row({ origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" }));

    expect(resetSession).toHaveBeenCalledWith("row-1");
    expect(stored()).toMatchObject({ status: "idle", claude_session_id: "c0ffee" });
  });

  it("keeps the id of a Fleetify session that was once open in a terminal", async () => {
    resetSession.mockResolvedValue({ ok: true, status: "idle", claude_session_id: "c0ffee" });
    await resetFromMenu(row({ origin: null, external_seen_at: "2026-11-27T10:00:00Z" }));

    expect(stored()).toMatchObject({ status: "idle", claude_session_id: "c0ffee" });
  });
});
