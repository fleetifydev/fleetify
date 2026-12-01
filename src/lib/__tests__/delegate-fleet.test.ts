import { describe, it, expect, vi, afterEach } from "vitest";
import { delegateFleet } from "../api";

// The Fleet Hub fires a planner's plan through /fleet/delegate. Only the
// user's "Dispatch all" click marks it approved; auto mode sends it
// unapproved, and the backend clamps it against the Staff Agent.

afterEach(() => vi.unstubAllGlobals());

function capture() {
  const bodies: unknown[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: string, init?: RequestInit) => {
    bodies.push(JSON.parse(String(init?.body ?? "{}")));
    return new Response(JSON.stringify({ batch_id: "b1", dispatches: [] }), { status: 200 });
  }));
  return bodies;
}

describe("delegateFleet", () => {
  const plan = [{ target_id: "t1", task: "ship it" }];

  it("sends approved only when the user approved the plan", async () => {
    const bodies = capture();
    await delegateFleet(plan, { approved: true });
    await delegateFleet(plan);
    expect(bodies[0]).toEqual({ dispatches: plan, approved: true });
    expect(bodies[1]).toEqual({ dispatches: plan, approved: false });
  });
});
