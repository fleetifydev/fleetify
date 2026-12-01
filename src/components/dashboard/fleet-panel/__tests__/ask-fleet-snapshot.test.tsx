import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, cleanup } from "@testing-library/react";

// "Ask Fleet" sends Fleet's model a snapshot of the sessions, written here in
// the renderer. It carries the same sessions the backend's roster does: none
// that is open in a terminal right now, and none that was only surfaced from
// one and never brought into Fleetify.

const askFleet = vi.hoisted(() => vi.fn<(opts: { question: string; fleetSnapshot: string }) => Promise<{ text: string }>>());
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  askFleet,
  listUserMemory: vi.fn(async () => []),
}));
// The panel's polls, answered with nothing.
vi.mock("../hooks/use-fleet-data", () => ({
  useFleetData: () => ({ activity: [], memory: [], details: {}, loading: false }),
}));
vi.mock("../hooks/use-routing-summary", () => ({ useRoutingSummary: () => null }));

import { FleetPanel } from "@/components/dashboard/fleet-panel";
import { useFleetStore, type FleetDecision } from "@/stores/fleet-store";
import type { Session } from "@/types/session";

const row = (id: string, title: string, fields: Partial<Session> = {}): Session => ({
  id, title, tool: "claude-code", status: "idle", project_path: `/work/${id}`,
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const OWN = row("own", "Ship the importer", { status: "running" });
const OPEN_IN_TERMINAL = row("open", "Refactor the poller", {
  origin: "cli", external_where: "terminal", external_state: "working",
  external_seen_at: "2026-11-27T10:00:00Z", adopted_at: "2026-11-27T09:00:00Z", status: "running",
});
const IN_BACKGROUND = row("bg", "Nightly sweep", { external_where: "background", external_state: "idle" });
const SURFACED_ONLY = row("seen", "Private spike", { origin: "cli", external_seen_at: "2026-11-27T08:00:00Z", adopted_at: null });
const SURFACED_BG_ONLY = row("seen-bg", "Scratch run", { origin: "claude-bg", adopted_at: null });
const ADOPTED = row("adopted", "Fix the flaky test", { origin: "cli", external_seen_at: "2026-11-27T08:00:00Z", adopted_at: "2026-11-27T09:00:00Z" });

const decision = (sessionId: string, question: string): FleetDecision =>
  ({ id: `d-${sessionId}`, sessionId, kind: "ask", question, reasoning: "", createdAt: 0 }) as FleetDecision;

const initialFleet = useFleetStore.getState();

/** Ask Fleet a question from the panel and return the snapshot it sent. */
async function snapshotFor(sessions: Session[]): Promise<string> {
  render(<FleetPanel sessions={sessions} onSelectAgent={vi.fn()} />);
  fireEvent.click(screen.getByText("Ask Fleet"));
  fireEvent.change(screen.getByPlaceholderText(/Who's idle/), { target: { value: "Who is stuck?" } });
  await act(async () => { fireEvent.click(screen.getByText("Ask")); });
  expect(askFleet).toHaveBeenCalledTimes(1);
  return askFleet.mock.calls[0]![0].fleetSnapshot;
}

beforeEach(() => {
  askFleet.mockReset();
  askFleet.mockResolvedValue({ text: "Nobody." });
  useFleetStore.setState({ globalMode: "copilot", decisions: [], sessions: {}, reports: [] });
});

afterEach(() => {
  cleanup();
  useFleetStore.setState(initialFleet, true);
});

describe("Ask Fleet — the snapshot it sends", () => {
  it("lists the sessions Fleet may work with", async () => {
    const snapshot = await snapshotFor([OWN, ADOPTED]);

    expect(snapshot).toContain("- Ship the importer (running)");
    expect(snapshot).toContain("- Fix the flaky test (idle)");
    expect(snapshot).toContain("Fleet has 2 agents (1 active, 0 pending).");
  });

  it("leaves out a session that is open in a terminal or in the background", async () => {
    const snapshot = await snapshotFor([OWN, OPEN_IN_TERMINAL, IN_BACKGROUND]);

    expect(snapshot).toContain("Ship the importer");
    expect(snapshot).not.toContain("Refactor the poller");
    expect(snapshot).not.toContain("Nightly sweep");
  });

  it("leaves out a surfaced session the user never sent to", async () => {
    const snapshot = await snapshotFor([OWN, SURFACED_ONLY, SURFACED_BG_ONLY]);

    expect(snapshot).toContain("Ship the importer");
    expect(snapshot).not.toContain("Private spike");
    expect(snapshot).not.toContain("Scratch run");
  });

  it("counts only the sessions it lists", async () => {
    const snapshot = await snapshotFor([OWN, ADOPTED, OPEN_IN_TERMINAL, IN_BACKGROUND, SURFACED_ONLY, SURFACED_BG_ONLY]);

    // Six rows in the panel, two in the roster. The one at work in a
    // terminal is not among the active.
    expect(snapshot).toContain("Fleet has 2 agents (1 active, 0 pending).");
  });

  it("adds up the spend of the sessions it lists", async () => {
    const snapshot = await snapshotFor([
      { ...OWN, budget_used: 1.25 },
      { ...ADOPTED, budget_used: 0.5 },
      { ...OPEN_IN_TERMINAL, budget_used: 4 },
    ]);

    expect(snapshot).toContain("Total spend so far: $1.75.");
  });

  it("says nothing of a decision that waits on a session it leaves out", async () => {
    useFleetStore.setState({ decisions: [decision("own", "Merge it?"), decision("open", "Drop the cache?")] });
    const snapshot = await snapshotFor([OWN, OPEN_IN_TERMINAL]);

    expect(snapshot).toContain("- [ASK] Ship the importer: Merge it?");
    expect(snapshot).not.toContain("Drop the cache?");
    expect(snapshot).toContain("Fleet has 1 agents (1 active, 1 pending).");
  });

  it("still names a decision whose session the panel doesn't list", async () => {
    useFleetStore.setState({ decisions: [decision("gone", "Retry the deploy?")] });
    const snapshot = await snapshotFor([OWN]);

    expect(snapshot).toContain("- [ASK] session: Retry the deploy?");
  });
});
