import { describe, it, expect, vi, beforeEach } from "vitest";

// "Pick a folder & run here" is the user's own click with the user's own
// goal, so the batch it fires is approved, the same as "Dispatch all". The
// goal rides along too: the agent is told the request it serves, and Fleet
// answers it once the batch reports back.

const api = vi.hoisted(() => ({
  createSession: vi.fn(),
  delegateFleet: vi.fn(),
}));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  createSession: api.createSession,
  delegateFleet: api.delegateFleet,
}));

import { runGoalOnFreshAgent } from "../fleet-hub";

describe("runGoalOnFreshAgent", () => {
  beforeEach(() => {
    api.createSession.mockReset().mockResolvedValue({ id: "agent-1" });
    api.delegateFleet.mockReset().mockResolvedValue({ batch_id: "b1", dispatches: [] });
  });

  it("fires the goal on the new agent as an approved batch", async () => {
    expect(await runGoalOnFreshAgent("/work/api", "ship it")).toBe("b1");
    expect(api.delegateFleet).toHaveBeenCalledWith(
      [{ target_id: "agent-1", task: "ship it" }],
      { approved: true, goal: "ship it" },
    );
  });

  it("names the agent after the folder, neutralised", async () => {
    await runGoalOnFreshAgent("/work/[[odd]]", "ship it");
    expect(api.createSession.mock.calls[0][0]).toMatchObject({
      title: "⟦odd⟧",
      project_path: "/work/[[odd]]",
    });
  });
});
