import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";

// The Fleet panel over a backend without Fleet: its session list stays, the
// Fleet-only parts (Ask Fleet, Catch me up, the observations) go, and a note
// says Fleet comes with the official app.
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  askFleet: vi.fn(),
  listUserMemory: vi.fn(async () => []),
}));
vi.mock("../hooks/use-fleet-data", () => ({
  useFleetData: () => ({ activity: [], memory: [], details: {}, loading: false }),
}));
vi.mock("../hooks/use-routing-summary", () => ({ useRoutingSummary: () => null }));

import { FleetPanel } from "@/components/dashboard/fleet-panel";
import { useFleetStore } from "@/stores/fleet-store";
import { ALL_SERVER_FEATURES, useServerFeaturesStore } from "@/lib/features/server-features";
import type { Session } from "@/types/session";

const OWN = {
  id: "own", title: "Ship the importer", tool: "claude-code", status: "running",
  project_path: "/work/own", created_at: "2026-11-27T00:00:00Z",
} as Session;

const initialFleet = useFleetStore.getState();

beforeEach(() => {
  useFleetStore.setState({ globalMode: "copilot", decisions: [], sessions: {}, reports: [] });
});

afterEach(() => {
  cleanup();
  useFleetStore.setState(initialFleet, true);
  useServerFeaturesStore.setState({ features: ALL_SERVER_FEATURES, loaded: false });
});

describe("FleetPanel — with and without Fleet", () => {
  it("has Ask Fleet and no note when the backend has Fleet", () => {
    render(<FleetPanel sessions={[OWN]} onSelectAgent={vi.fn()} />);
    expect(screen.getByText("Ask Fleet")).toBeInTheDocument();
    expect(screen.queryByTestId("fleet-unavailable")).toBeNull();
  });

  it("keeps the sessions, drops Ask Fleet and shows the note without Fleet", () => {
    useServerFeaturesStore.setState({ features: { ...ALL_SERVER_FEATURES, fleet: false }, loaded: true });
    render(<FleetPanel sessions={[OWN]} onSelectAgent={vi.fn()} />);
    expect(screen.getByText("Fleet is part of the official Fleetify app")).toBeInTheDocument();
    expect(screen.queryByText("Ask Fleet")).toBeNull();
    expect(screen.getAllByText("Ship the importer").length).toBeGreaterThan(0);
  });
});
