import { describe, it, expect, vi, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup, waitFor, act } from "@testing-library/react";

// The details panel's "Mark ready" on a draft pull request. GitHub can refuse
// the change: the panel then keeps showing the draft, with the reason, rather
// than a pull request that is ready only in its own cache.

const { prStatus, markPRReady } = vi.hoisted(() => ({
  prStatus: vi.fn(),
  markPRReady: vi.fn(),
}));

vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  getSessionRules: vi.fn(async () => ""),
  setSessionRules: vi.fn(async (_id: string, rules: string) => rules),
}));
vi.mock("@/lib/mcp-api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/mcp-api")>()),
  listServers: vi.fn(async () => []),
}));
vi.mock("@/lib/git-api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/git-api")>();
  return { ...actual, git: { ...actual.git, prStatus, markPRReady } };
});

import { SessionDetailsPanel } from "../session-details";
import type { Session } from "@/types/session";

const session = {
  id: "s-pr", title: "Ship the fix", tool: "claude-code", status: "idle",
  permission_mode: "default", created_at: "2026-12-01T00:00:00Z",
  project_path: "/work/app", worktree_branch: "fleet/ship-the-fix",
} as Session;

const draft = {
  number: 12, url: "https://github.com/u/app/pull/12", state: "OPEN", mergeable: "MERGEABLE",
  isDraft: true, baseRefName: "main", headRefName: "fleet/ship-the-fix",
  checks: { passing: 0, failing: 0, pending: 0, total: 0 }, commentsCount: 0, title: "Ship the fix",
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("SessionDetailsPanel — Mark ready", () => {
  it("keeps the draft and says why when GitHub refuses", async () => {
    vi.stubGlobal("electronAPI", {
      getGitContext: async () => ({
        branch: "fleet/ship-the-fix", baseBranch: "main", plus: 3, minus: 1, remoteHttpsUrl: "https://github.com/u/app",
      }),
    });
    prStatus.mockResolvedValue({ ok: true, pr: draft });
    markPRReady.mockResolvedValue({ ok: false, error: "Resource not accessible by integration" });

    render(<SessionDetailsPanel session={session} />);
    fireEvent.click(await screen.findByRole("button", { name: "Mark ready" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Resource not accessible by integration");
    expect(markPRReady).toHaveBeenCalledWith("/work/app", 12);
    expect(screen.getByRole("button", { name: "Mark ready" })).toBeInTheDocument();
    expect(screen.getByText("draft")).toBeInTheDocument();
  });

  it("shows no pull request when the checkout's is another branch's", async () => {
    vi.stubGlobal("electronAPI", {
      getGitContext: async () => ({
        branch: "fleet/ship-the-fix", baseBranch: "main", plus: 3, minus: 1, remoteHttpsUrl: "https://github.com/u/app",
      }),
    });
    // the worktree was switched to another branch in a terminal meanwhile
    prStatus.mockResolvedValue({ ok: true, pr: { ...draft, number: 13, headRefName: "fleet/other" } });

    render(<SessionDetailsPanel session={{ ...session, id: "s-pr-other", project_path: "/work/other" } as Session} />);
    await waitFor(() => expect(prStatus).toHaveBeenCalledWith("/work/other"));
    await act(async () => { await Promise.resolve(); });

    expect(screen.queryByRole("button", { name: "Mark ready" })).toBeNull();
    expect(screen.queryByText("#13")).toBeNull();
  });
});
