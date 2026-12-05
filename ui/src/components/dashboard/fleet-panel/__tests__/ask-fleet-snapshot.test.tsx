import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, cleanup } from "@testing-library/react";

// "Ask Fleet" sends Fleet's model a snapshot of the sessions. The panel sends
// what goes in it as data, and the backend writes the text (its tests pin
// that text). It carries the same sessions the backend's roster does: none
// that is open in a terminal right now, and none that was only surfaced from
// one and never brought into Fleetify.

const askFleet = vi.hoisted(() => vi.fn<(opts: { question: string; fleetContext: FleetAskContext }) => Promise<{ text: string }>>());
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
import type { FleetAskContext } from "@/lib/api";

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

/** Ask Fleet a question from the panel and return what it sent for the snapshot. */
async function snapshotFor(sessions: Session[]): Promise<FleetAskContext> {
  render(<FleetPanel sessions={sessions} onSelectAgent={vi.fn()} />);
  fireEvent.click(screen.getByText("Ask Fleet"));
  fireEvent.change(screen.getByPlaceholderText(/Who's idle/), { target: { value: "Who is stuck?" } });
  await act(async () => { fireEvent.click(screen.getByText("Ask")); });
  expect(askFleet).toHaveBeenCalledTimes(1);
  return askFleet.mock.calls[0]![0].fleetContext;
}

/** The titles of the sessions a snapshot lists. */
const titles = (c: FleetAskContext) => c.sessions.map(s => s.title);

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

    expect(snapshot.sessions.map(s => [s.title, s.state])).toEqual([
      ["Ship the importer", "running"],
      ["Fix the flaky test", "idle"],
    ]);
    expect(snapshot).toMatchObject({ agents: 2, active: 1, pending: 0, spend: null, decisions: [] });
    expect(snapshot.sessions[0]).toEqual({
      title: "Ship the importer", state: "running", fleet: "idle", project: "own",
      spend: "$0", last: null, fleet_last_action: null,
    });
  });

  it("leaves out a session that is open in a terminal or in the background", async () => {
    const snapshot = await snapshotFor([OWN, OPEN_IN_TERMINAL, IN_BACKGROUND]);

    expect(titles(snapshot)).toEqual(["Ship the importer"]);
  });

  it("leaves out a surfaced session the user never sent to", async () => {
    const snapshot = await snapshotFor([OWN, SURFACED_ONLY, SURFACED_BG_ONLY]);

    expect(titles(snapshot)).toEqual(["Ship the importer"]);
  });

  it("counts only the sessions it lists", async () => {
    const snapshot = await snapshotFor([OWN, ADOPTED, OPEN_IN_TERMINAL, IN_BACKGROUND, SURFACED_ONLY, SURFACED_BG_ONLY]);

    // Six rows in the panel, two in the roster. The one at work in a
    // terminal is not among the active.
    expect(snapshot).toMatchObject({ agents: 2, active: 1, pending: 0 });
  });

  it("adds up the spend of the sessions it lists", async () => {
    const snapshot = await snapshotFor([
      { ...OWN, budget_used: 1.25 },
      { ...ADOPTED, budget_used: 0.5 },
      { ...OPEN_IN_TERMINAL, budget_used: 4 },
    ]);

    expect(snapshot.spend).toBe("$1.75");
  });

  it("says nothing of a decision that waits on a session it leaves out", async () => {
    useFleetStore.setState({ decisions: [decision("own", "Merge it?"), decision("open", "Drop the cache?")] });
    const snapshot = await snapshotFor([OWN, OPEN_IN_TERMINAL]);

    expect(snapshot.decisions).toEqual([{ kind: "ask", title: "Ship the importer", text: "Merge it?" }]);
    expect(snapshot).toMatchObject({ agents: 1, active: 1, pending: 1 });
  });

  it("still names a decision whose session the panel doesn't list", async () => {
    useFleetStore.setState({ decisions: [decision("gone", "Retry the deploy?")] });
    const snapshot = await snapshotFor([OWN]);

    expect(snapshot.decisions).toEqual([{ kind: "ask", title: null, text: "Retry the deploy?" }]);
  });
});
