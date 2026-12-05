import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";

// The numbers at the top of the Fleet panel: Agents, Active, Idle, Pending.
// A session that is open in a terminal is counted by what it is doing
// there, the way its own row says it. In the real-app run the header read
// "0 Active · 7 Idle · 0 Pending" above one row that said WORKING and three
// that said WAITING.

vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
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

const row = (id: string, fields: Partial<Session> = {}): Session => ({
  id, title: `Session ${id}`, tool: "claude-code", status: "idle", project_path: `/work/${id}`,
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

/** Open in a terminal and doing `state` there. Its own status stays idle:
 *  Fleetify runs no turn on it. */
const inTerminal = (id: string, state: Session["external_state"]) =>
  row(id, { origin: "cli", external_where: "terminal", external_state: state, external_seen_at: "2026-11-27T10:00:00Z" });

const decision = (sessionId: string): FleetDecision =>
  ({ id: `d-${sessionId}`, sessionId, kind: "ask", question: "Merge it?", reasoning: "", createdAt: 0 }) as FleetDecision;

/** The header's number above `label`. */
const stat = (label: string) => screen.getByText(label).previousElementSibling?.textContent;
const header = () => ({ agents: stat("Agents"), active: stat("Active"), idle: stat("Idle"), pending: stat("Pending") });

const initialFleet = useFleetStore.getState();

beforeEach(() => {
  useFleetStore.setState({ globalMode: "manual", decisions: [], sessions: {}, reports: [] });
});

afterEach(() => {
  cleanup();
  useFleetStore.setState(initialFleet, true);
});

describe("Fleet panel — the header's counts", () => {
  it("count terminal sessions by what they are doing there", () => {
    render(
      <FleetPanel
        sessions={[
          inTerminal("t1", "working"),
          inTerminal("t2", "needs_you"), inTerminal("t3", "needs_you"), inTerminal("t4", "needs_you"),
          inTerminal("t5", "idle"), inTerminal("t6", "idle"), inTerminal("t7", "idle"),
        ]}
        onSelectAgent={vi.fn()}
      />,
    );

    expect(header()).toEqual({ agents: "7", active: "1", idle: "3", pending: "3" });
  });

  it("add them to Fleetify's own: a running turn is active, a decision is pending", () => {
    useFleetStore.setState({ decisions: [decision("own-idle")] });
    render(
      <FleetPanel
        sessions={[
          row("own-running", { status: "running" }),
          row("own-idle"),
          inTerminal("t1", "working"),
          inTerminal("t2", "needs_you"),
        ]}
        onSelectAgent={vi.fn()}
      />,
    );

    expect(header()).toEqual({ agents: "4", active: "2", idle: "1", pending: "2" });
  });

  it("offer Stop all only for turns Fleetify runs", () => {
    render(<FleetPanel sessions={[inTerminal("t1", "working")]} onSelectAgent={vi.fn()} />);

    // The session at work in a terminal is not Fleetify's to stop.
    expect(header().active).toBe("1");
    expect(screen.queryByText("Stop all")).toBeNull();
  });
});
