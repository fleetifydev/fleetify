import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, cleanup, waitFor } from "@testing-library/react";

// "Delete" in a row's menu. Before it deletes a session, the sidebar commits
// what the session left in its folder, so the work isn't lost with it. Never
// in the folder of a session from a terminal: that folder is the user's own,
// a terminal may be at work in it, and `git add .` would commit whatever it
// holds.

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
// The list scrolls through Lenis, which needs a layout this DOM doesn't have.
vi.mock("lenis/react", () => ({ ReactLenis: ({ children }: { children: React.ReactNode }) => <div>{children}</div> }));
vi.mock("../account-footer", () => ({ AccountFooter: () => null }));
const deleteSession = vi.hoisted(() => vi.fn<(id: string) => Promise<unknown>>());
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("{}", { status: 200 })),
  fetchBulkStats: vi.fn(async () => ({})),
  deleteSession,
}));
const commit = vi.hoisted(() => vi.fn<(folder: string, message: string) => Promise<unknown>>());
const snapshot = vi.hoisted(() => vi.fn<(folder: string, message: string) => Promise<unknown>>());
vi.mock("@/lib/git-api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/git-api")>();
  return { ...actual, git: { ...actual.git, commit, snapshot } };
});

import { Sidebar } from "../sidebar";
import { useAppStore } from "@/stores/app-store";
import type { Session } from "@/types/session";

const row = (fields: Partial<Session> = {}): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default", pinned: false,
  claude_session_id: "c0ffee", created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const initialApp = useAppStore.getState();

/** Delete `session` from its row's menu, with the confirm answered yes, and
 *  wait until the sidebar has asked the backend to delete it. */
async function deleteFromMenu(session: Session) {
  useAppStore.setState({ sessions: [session] });
  await act(async () => { render(<Sidebar />); });
  fireEvent.contextMenu(screen.getByText(session.title).closest("button")!);
  await act(async () => { fireEvent.click(screen.getByText("Delete")); });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Delete" })); });
  await waitFor(() => expect(deleteSession).toHaveBeenCalledWith(session.id));
}

beforeEach(() => {
  deleteSession.mockReset().mockResolvedValue({ ok: true });
  commit.mockReset().mockResolvedValue({ ok: true, sha: null });
  snapshot.mockReset().mockResolvedValue({ ok: true, sha: null });
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
});

describe("Sidebar — Delete session", () => {
  it("commits what a session only Fleetify has left in its folder, then deletes it", async () => {
    await deleteFromMenu(row());

    expect(snapshot).toHaveBeenCalledTimes(1);
    expect(snapshot).toHaveBeenCalledWith("/work/app", "chore: snapshot before delete (Fix the flaky test)");
    expect(commit).not.toHaveBeenCalled();
  });

  it("commits nothing in the folder of a session surfaced from a terminal", async () => {
    await deleteFromMenu(row({ origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" }));

    expect(snapshot).not.toHaveBeenCalled();
    expect(commit).not.toHaveBeenCalled();
  });

  it("commits nothing in the folder of a Fleetify session that was once open in a terminal", async () => {
    await deleteFromMenu(row({ origin: null, external_seen_at: "2026-11-27T10:00:00Z" }));

    expect(snapshot).not.toHaveBeenCalled();
    expect(commit).not.toHaveBeenCalled();
  });
});
