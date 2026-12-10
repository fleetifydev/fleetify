import { describe, it, expect, vi, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup, act } from "@testing-library/react";

// The details panel's Instructions editor edits the session it shows: after a
// switch, it doesn't start from the session it left, nor save that one's
// rules to the new one, while the new one's rules are still loading.

const { getSessionRules, setSessionRules } = vi.hoisted(() => ({
  getSessionRules: vi.fn(),
  setSessionRules: vi.fn(async (_id: string, rules: string) => rules),
}));

vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  getSessionRules,
  setSessionRules,
}));
vi.mock("@/lib/mcp-api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/mcp-api")>()),
  listServers: vi.fn(async () => []),
}));

import { SessionDetailsPanel } from "../session-details";
import type { Session } from "@/types/session";

const session = (id: string) => ({
  id, title: `Session ${id}`, tool: "claude-code", status: "idle",
  permission_mode: "default", created_at: "2026-12-01T00:00:00Z", project_path: "/work/app",
} as Session);

afterEach(() => { cleanup(); getSessionRules.mockReset(); setSessionRules.mockClear(); });

describe("SessionDetailsPanel — Instructions", () => {
  it("doesn't open the next session's editor with the last one's rules while its own load", async () => {
    getSessionRules.mockImplementation((id: string) => id === "a" ? Promise.resolve("Never touch prod") : new Promise(() => {}));
    const shown = render(<SessionDetailsPanel session={session("a")} />);
    await act(async () => { await Promise.resolve(); });
    expect(screen.getByText("Set")).toBeInTheDocument();

    shown.rerender(<SessionDetailsPanel session={session("b")} />);
    fireEvent.click(screen.getByRole("button", { name: /Instructions/ }));

    expect(screen.queryByDisplayValue("Never touch prod")).toBeNull();
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
    expect(setSessionRules).not.toHaveBeenCalled();
  });
});
