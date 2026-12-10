import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup } from "@testing-library/react";

// A closed panel still holds the views it had open. Picking one of them from
// the chat header's panel menu opens the panel on that view; it doesn't take
// the view away, as it would with the panel open and the view ticked.
vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
}));

import { PanelViewMenu } from "../chat-view";
import { useActiveTab } from "@/components/workspace/panes/active-tab";
import { useAppStore, type WorkspaceView } from "@/stores/app-store";

const PANE = "pane-b";
const NONE: WorkspaceView[] = [];

/** The menu as a split pane's header wires it (chat-view.tsx). */
function PaneMenu() {
  const open = useAppStore((s) => !!s.paneRightOpen[PANE]);
  const views = useAppStore((s) => s.paneWorkspaceViews[PANE] ?? NONE);
  return (
    <PanelViewMenu
      open={open}
      tabKey={PANE}
      activeViews={views}
      onSelectView={(v) => useAppStore.getState().paneAddWorkspaceView(PANE, v)}
      onRemoveView={(v) => useAppStore.getState().paneRemoveWorkspaceView(PANE, v)}
    />
  );
}

const initial = useAppStore.getState();

beforeEach(() => {
  useAppStore.setState({
    // the pane in focus: the menu lists the views of the session in view
    activeSessionId: PANE,
    paneWorkspaceViews: { [PANE]: ["files", "terminal"] },
    paneRightOpen: { [PANE]: false },
  });
  useActiveTab.setState({ byKey: { [PANE]: "files" } });
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initial, true);
  useActiveTab.setState({ byKey: {} });
});

describe("PanelViewMenu on a closed panel", () => {
  it("opens the panel on a view it still holds, removing none", () => {
    render(<PaneMenu />);
    fireEvent.click(screen.getByTitle("Open panel section"));
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /Terminal/ }));

    expect(useAppStore.getState().paneRightOpen[PANE]).toBe(true);
    expect(useAppStore.getState().paneWorkspaceViews[PANE]).toEqual(["files", "terminal"]);
    expect(useActiveTab.getState().byKey[PANE]).toBe("terminal");
  });
});
