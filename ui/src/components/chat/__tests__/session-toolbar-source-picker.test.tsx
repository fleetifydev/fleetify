/**
 * The source picker under a modal dialog shown above it: ssh's sign-in
 * prompt while the Remote tab connects a server, or any confirm. A click in
 * that dialog, or on the scrim around it, and every Escape while it is open
 * are the dialog's, so the picker stays open. With no dialog open, a click
 * on the page or Escape still closes the picker.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
  updateSession: vi.fn(async () => ({})),
  fetchClaudeSessions: vi.fn(async () => []),
}));

import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { useAppStore } from "@/stores/app-store";
import type { Session } from "@/types/session";
import { SessionToolbar } from "../session-toolbar";

const SESSION = {
  id: "row-1", title: "New session", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default",
  created_at: "2026-11-27T00:00:00Z",
} as Session;

const initialApp = useAppStore.getState();
const onCancel = vi.fn();

/** The toolbar, with the host-key prompt over it when `prompt` is set. */
function Harness({ prompt }: { prompt: boolean }) {
  return (
    <>
      <SessionToolbar
        sessionId={SESSION.id}
        projectPath={SESSION.project_path}
        tool={SESSION.tool}
        model={null}
        permissionMode={SESSION.permission_mode}
        claudeSessionId={null}
        useWorktree={false}
      />
      {prompt && (
        <ConfirmDialog
          title="Trust this server?"
          confirmLabel="Trust and connect"
          onConfirm={() => {}}
          onCancel={onCancel}
          cancelOnScrimClick={false}
          confirmOnEnter={false}
        />
      )}
    </>
  );
}

/** Lets the toolbar's delayed reads (branches, history) run and settle. */
const settle = () => act(async () => { await vi.advanceTimersByTimeAsync(400); });
const pickerOpen = () => screen.queryByText("Browse local folder") !== null;

/** Renders the toolbar, opens the source picker, then shows the prompt. */
async function pickerUnderPrompt() {
  useAppStore.setState({ sessions: [SESSION], activeSessionId: SESSION.id });
  const view = render(<Harness prompt={false} />);
  await settle();
  fireEvent.click(screen.getByText("Local").closest("button")!);
  expect(pickerOpen()).toBe(true);
  view.rerender(<Harness prompt />);
  return view;
}

beforeEach(() => {
  vi.useFakeTimers();
  onCancel.mockClear();
  vi.stubGlobal("electronAPI", { openFolderDialog: vi.fn(async () => null) });
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("SessionToolbar — the source picker under a modal dialog", () => {
  it("stays open for a click in the dialog or on its scrim", async () => {
    await pickerUnderPrompt();
    const dialog = screen.getByRole("alertdialog");

    const trust = screen.getByRole("button", { name: "Trust and connect" });
    fireEvent.mouseDown(trust);
    fireEvent.click(trust);
    expect(pickerOpen()).toBe(true);

    fireEvent.mouseDown(dialog.parentElement!);
    expect(pickerOpen()).toBe(true);
  });

  it("leaves Escape to the dialog", async () => {
    await pickerUnderPrompt();

    fireEvent.keyDown(screen.getByRole("button", { name: "Cancel" }), { key: "Escape" });

    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(pickerOpen()).toBe(true);
  });

  it("leaves Escape to the dialog wherever focus is", async () => {
    await pickerUnderPrompt();
    // A mousedown on the dialog's text or its scrim leaves focus on the page.
    act(() => (document.activeElement as HTMLElement | null)?.blur());

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(pickerOpen()).toBe(true);
  });

  it("closes for a click on the page once the dialog is gone", async () => {
    const view = await pickerUnderPrompt();
    view.rerender(<Harness prompt={false} />);

    fireEvent.mouseDown(document.body);

    expect(pickerOpen()).toBe(false);
  });

  it("closes on Escape once the dialog is gone", async () => {
    const view = await pickerUnderPrompt();
    view.rerender(<Harness prompt={false} />);

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(pickerOpen()).toBe(false);
  });
});
