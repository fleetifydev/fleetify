import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, cleanup } from "@testing-library/react";

// The setup row of a terminal-linked session. The backend refuses to move
// such a row to another folder and ignores a new resume id, so the chips
// that would ask for either are off.

const updateSession = vi.hoisted(() => vi.fn(async () => ({})));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
  updateSession,
  fetchClaudeSessions: vi.fn(async () => [
    { session_id: "c0ffee", summary: "Fix the flaky test", updated_at: "2026-11-27T09:00:00Z" },
    { session_id: "decaf", summary: "Another conversation", updated_at: "2026-11-26T09:00:00Z" },
  ]),
}));

import { SessionToolbar } from "../session-toolbar";
import { useAppStore } from "@/stores/app-store";
import type { Session } from "@/types/session";

const LINKED_REFUSAL = "This session mirrors a CLI conversation. Start a new session instead.";

const row = (fields: Partial<Session> = {}): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default", claude_session_id: "c0ffee",
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const openFolderDialog = vi.fn(async () => "/work/elsewhere");
const initialApp = useAppStore.getState();

/** Lets the toolbar's delayed reads (branches, history) run and settle. */
const settle = () => act(async () => { await vi.advanceTimersByTimeAsync(400); });

async function renderToolbar(session: Session) {
  useAppStore.setState({ sessions: [session], activeSessionId: session.id });
  render(
    <SessionToolbar
      sessionId={session.id}
      projectPath={session.project_path || null}
      tool={session.tool}
      model={session.model_name ?? null}
      permissionMode={session.permission_mode}
      claudeSessionId={session.claude_session_id}
      useWorktree={false}
    />,
  );
  await settle();
}

const chip = (label: string | RegExp) => screen.getByText(label).closest("button")!;
/** The chips that would move the row or point it at another conversation:
 *  where it runs, its folder, the conversation to resume, one more folder. */
const guarded = () => [chip("Local"), chip("app"), chip(/History|Fix the flaky test/), screen.getAllByRole("button").at(-1)!];

beforeEach(() => {
  vi.useFakeTimers();
  updateSession.mockClear();
  openFolderDialog.mockClear();
  vi.stubGlobal("electronAPI", { openFolderDialog });
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("SessionToolbar — a terminal-linked session", () => {
  it("turns off the folder pickers and the resume picker, and each says why", async () => {
    await renderToolbar(row({ origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" }));

    for (const button of guarded()) {
      expect(button).toBeDisabled();
      expect(button).toHaveAttribute("title", LINKED_REFUSAL);
    }
  });

  it("opens no picker and changes nothing when they are clicked", async () => {
    await renderToolbar(row({ origin: "cli" }));

    for (const button of guarded()) fireEvent.click(button);
    await settle();

    expect(screen.queryByText("Browse local folder")).toBeNull();
    expect(screen.queryByText("Another conversation")).toBeNull();
    expect(openFolderDialog).not.toHaveBeenCalled();
    expect(updateSession).not.toHaveBeenCalled();
    expect(useAppStore.getState().sessions[0]).toMatchObject({ project_path: "/work/app", claude_session_id: "c0ffee" });
  });

  it("keeps the source picker shut when something else asks for it", async () => {
    await renderToolbar(row({ origin: "claude-bg" }));

    act(() => { window.dispatchEvent(new CustomEvent("fleet:open-source-tab", { detail: { tab: "local" } })); });

    expect(screen.queryByText("Browse local folder")).toBeNull();
  });

  it("is the same for a Fleetify session that was once open in a terminal", async () => {
    await renderToolbar(row({ origin: null, external_seen_at: "2026-11-27T10:00:00Z" }));

    for (const button of guarded()) expect(button).toBeDisabled();
  });
});

describe("SessionToolbar — a session only Fleetify has", () => {
  it("leaves the pickers on, with their own tooltips", async () => {
    await renderToolbar(row());

    for (const button of guarded()) {
      expect(button).toBeEnabled();
      expect(button).not.toHaveAttribute("title", LINKED_REFUSAL);
    }
    expect(chip("Fix the flaky test")).toHaveAttribute("title", 'Resuming "Fix the flaky test". Click to change.');
    expect(screen.getAllByRole("button").at(-1)).toHaveAttribute("title", "Add another folder");
  });

  it("moves the session to the folder picked from its folder chip", async () => {
    await renderToolbar(row());

    await act(async () => { fireEvent.click(chip("app")); });

    expect(openFolderDialog).toHaveBeenCalledTimes(1);
    expect(updateSession).toHaveBeenCalledWith("row-1", { project_path: "/work/elsewhere" });
    expect(useAppStore.getState().sessions[0]).toMatchObject({ project_path: "/work/elsewhere" });
  });
});

describe("SessionToolbar — git in the folder of a session", () => {
  // R45. For a folder the user picked in Fleetify, the toolbar turns a
  // folder that is no git repo into one on first open (`gitEnsureRepo`:
  // `git init`, a `.gitignore`, `git add .`, a first commit). A
  // terminal-linked session lives in a folder the user works in from a
  // terminal, a home or data folder as likely as a project. Fleetify
  // changes nothing there: it only reads the branches the folder has.

  const gitEnsureRepo = vi.fn(async () => ({ ok: true }));
  const listGitBranches = vi.fn(async () => ({ current: "main", local: ["main"], remote: [] }));

  beforeEach(() => {
    gitEnsureRepo.mockClear();
    listGitBranches.mockClear();
    vi.stubGlobal("electronAPI", { openFolderDialog, gitEnsureRepo, listGitBranches });
  });

  it.each([
    ["surfaced from a terminal", { origin: "cli" }],
    ["surfaced from the background supervisor", { origin: "claude-bg" }],
    ["Fleetify's own, once open in a terminal", { origin: null, external_seen_at: "2026-11-27T10:00:00Z" }],
  ] as const)("never makes a git repo of the folder of a session %s", async (_, fields) => {
    await renderToolbar(row(fields));

    expect(gitEnsureRepo).not.toHaveBeenCalled();
    expect(listGitBranches).toHaveBeenCalledWith("/work/app");
  });

  it("still does for a session only Fleetify has", async () => {
    await renderToolbar(row());

    expect(gitEnsureRepo).toHaveBeenCalledTimes(1);
    expect(gitEnsureRepo.mock.calls[0]?.[0]).toBe("/work/app");
    expect(listGitBranches).toHaveBeenCalledWith("/work/app");
  });
});
