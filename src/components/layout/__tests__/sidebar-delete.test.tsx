import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, cleanup, waitFor } from "@testing-library/react";

// "Delete" in a row's menu. Deleting a session removes the git worktree
// Fleetify made for it, so before that the sidebar saves what the session left
// there as a named stash: nothing is committed, and no branch moves. A session
// that works in place in its project folder has no worktree to lose, and the
// folder is the user's own, so nothing runs in it. Nor in the folder of a
// session from a terminal: a terminal may be at work in it.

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
const snapshot = vi.hoisted(() => vi.fn<(worktree: string, branch: string | null, message: string) => Promise<unknown>>());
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

/** A session with a worktree of its own, as `use_worktree` sessions have. */
const inWorktree = (fields: Partial<Session> = {}): Session => row({
  worktree_path: "/work/app/.fleetify-worktrees/row-1",
  worktree_branch: "fleet/fix-the-flaky-test-row1",
  ...fields,
});

/** Open the delete confirm for `session` from its row's menu. */
async function openDeleteConfirm(session: Session) {
  useAppStore.setState({ sessions: [session] });
  await act(async () => { render(<Sidebar />); });
  fireEvent.contextMenu(screen.getByText(session.title).closest("button")!);
  await act(async () => { fireEvent.click(screen.getByText("Delete")); });
}

/** Delete `session` from its row's menu, with the confirm answered yes, and
 *  wait until the sidebar has asked the backend to delete it. */
async function deleteFromMenu(session: Session) {
  await openDeleteConfirm(session);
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
  it("stashes what a session left in its own worktree, then deletes it", async () => {
    await deleteFromMenu(inWorktree());

    expect(snapshot).toHaveBeenCalledTimes(1);
    expect(snapshot).toHaveBeenCalledWith(
      "/work/app/.fleetify-worktrees/row-1",
      "fleet/fix-the-flaky-test-row1",
      "Fleetify: snapshot before delete (Fix the flaky test)",
    );
    expect(commit).not.toHaveBeenCalled();
  });

  it("says where the worktree's uncommitted work goes", async () => {
    await openDeleteConfirm(inWorktree());

    expect(screen.getByText(/kept in a git stash/i)).toBeTruthy();
  });

  it("deletes a session even when the stash fails", async () => {
    snapshot.mockRejectedValue(new Error("git failed"));

    await deleteFromMenu(inWorktree());

    expect(snapshot).toHaveBeenCalledTimes(1);
  });

  it("touches nothing in the project folder of a session that works in place", async () => {
    await deleteFromMenu(row({ worktree_path: null, worktree_branch: null }));

    expect(snapshot).not.toHaveBeenCalled();
    expect(commit).not.toHaveBeenCalled();
  });

  it("stashes nothing for a session surfaced from a terminal", async () => {
    await deleteFromMenu(inWorktree({ origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" }));

    expect(snapshot).not.toHaveBeenCalled();
    expect(commit).not.toHaveBeenCalled();
  });

  it("stashes nothing for a Fleetify session that was once open in a terminal", async () => {
    await deleteFromMenu(inWorktree({ origin: null, external_seen_at: "2026-11-27T10:00:00Z" }));

    expect(snapshot).not.toHaveBeenCalled();
    expect(commit).not.toHaveBeenCalled();
  });
});
