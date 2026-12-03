import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, cleanup, waitFor } from "@testing-library/react";

// "Delete" in a row's menu. Deleting a session removes the git worktree
// Fleetify made for it, so before that the sidebar saves what the session left
// there as a named stash: nothing is committed, and no branch moves. Only once
// that stash is made is the session deleted; when it can't be made, nothing is
// deleted and the error shows in the session's chat. A session that works in
// place in its project folder has no worktree to lose, and the folder is the
// user's own, so nothing runs in it. Nor in the folder of a session from a
// terminal: a terminal may be at work in it, and its worktree is kept.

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
const snapshot = vi.hoisted(() => vi.fn<(worktree: string, message: string) => Promise<unknown>>());
vi.mock("@/lib/git-api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/git-api")>();
  return { ...actual, git: { ...actual.git, commit, snapshot } };
});

import { Sidebar } from "../sidebar";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import type { Session } from "@/types/session";

const row = (fields: Partial<Session> = {}): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default", pinned: false,
  claude_session_id: "c0ffee", created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const initialApp = useAppStore.getState();
const initialChat = useChatStore.getState();

const WORKTREE = "/work/app/.fleetify-worktrees/row-1";
const STASH = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/** A session with a worktree of its own, as `use_worktree` sessions have. */
const inWorktree = (fields: Partial<Session> = {}): Session => row({
  worktree_path: WORKTREE,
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

/** Answer the open delete confirm with yes. */
async function confirmDelete() {
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Delete" })); });
}

/** Delete `session` from its row's menu, with the confirm answered yes, and
 *  wait until the sidebar has asked the backend to delete it. */
async function deleteFromMenu(session: Session) {
  await openDeleteConfirm(session);
  await confirmDelete();
  await waitFor(() => expect(deleteSession).toHaveBeenCalledWith(session.id));
}

/** The text of what the session's chat holds. */
function chatText(id: string): string {
  return (useChatStore.getState().sessions[id]?.messages ?? [])
    .flatMap((m) => m.content)
    .map((b) => ("text" in b ? String(b.text) : ""))
    .join("\n");
}

beforeEach(() => {
  deleteSession.mockReset().mockResolvedValue({ ok: true });
  commit.mockReset().mockResolvedValue({ ok: true, sha: null });
  snapshot.mockReset().mockResolvedValue({ ok: true, stash: STASH });
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
  useChatStore.setState(initialChat, true);
});

describe("Sidebar — Delete session", () => {
  it("stashes what a session left in its own worktree, then deletes it", async () => {
    await deleteFromMenu(inWorktree());

    expect(snapshot).toHaveBeenCalledTimes(1);
    expect(snapshot).toHaveBeenCalledWith(WORKTREE, "Fleetify: snapshot before delete (Fix the flaky test)");
    expect(commit).not.toHaveBeenCalled();
  });

  it("tells where the stash is and how to get it back", async () => {
    await deleteFromMenu(inWorktree());

    const notice = await screen.findByRole("alertdialog");
    expect(notice.textContent).toContain("/work/app");
    expect(notice.textContent).toContain("git stash list");
    expect(notice.textContent).toContain(`git stash apply ${STASH}`);
    expect(notice.textContent).toContain("Fleetify: snapshot before delete (Fix the flaky test)");
  });

  it("shows no stash notice when the worktree had nothing to save", async () => {
    snapshot.mockResolvedValue({ ok: true, stash: null });

    await deleteFromMenu(inWorktree());

    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("deletes nothing when the stash fails, and says why in the session's chat", async () => {
    snapshot.mockResolvedValue({ ok: false, error: "needs merge: a.txt" });

    await openDeleteConfirm(inWorktree());
    await confirmDelete();

    await waitFor(() => expect(chatText("row-1")).toContain("needs merge: a.txt"));
    expect(deleteSession).not.toHaveBeenCalled();
    expect(useAppStore.getState().sessions.map((s) => s.id)).toEqual(["row-1"]);
  });

  it("deletes nothing when the stash call itself fails", async () => {
    snapshot.mockRejectedValue(new Error("shell unavailable"));

    await openDeleteConfirm(inWorktree());
    await confirmDelete();

    await waitFor(() => expect(chatText("row-1")).toContain("shell unavailable"));
    expect(deleteSession).not.toHaveBeenCalled();
    expect(useAppStore.getState().sessions.map((s) => s.id)).toEqual(["row-1"]);
  });

  it("says what the stash keeps and what it doesn't", async () => {
    await openDeleteConfirm(inWorktree());

    const confirm = screen.getByRole("alertdialog").textContent ?? "";
    expect(confirm).toMatch(/kept in a git stash/i);
    expect(confirm).toMatch(/ignored files/i);
    expect(confirm).toMatch(/nested repositor/i);
  });

  it("touches nothing in the project folder of a session that works in place", async () => {
    await deleteFromMenu(row({ worktree_path: null, worktree_branch: null }));

    expect(snapshot).not.toHaveBeenCalled();
    expect(commit).not.toHaveBeenCalled();
  });

  it("stashes nothing for a session surfaced from a terminal, and says its worktree stays", async () => {
    const session = inWorktree({ origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" });
    await openDeleteConfirm(session);

    expect(screen.getByRole("alertdialog").textContent).toMatch(/worktree is kept/i);
    await confirmDelete();
    await waitFor(() => expect(deleteSession).toHaveBeenCalledWith(session.id));
    expect(snapshot).not.toHaveBeenCalled();
    expect(commit).not.toHaveBeenCalled();
  });

  it("stashes nothing for a Fleetify session that was once open in a terminal", async () => {
    await deleteFromMenu(inWorktree({ origin: null, external_seen_at: "2026-11-27T10:00:00Z" }));

    expect(snapshot).not.toHaveBeenCalled();
    expect(commit).not.toHaveBeenCalled();
  });
});
