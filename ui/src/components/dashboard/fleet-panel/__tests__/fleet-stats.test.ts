import { describe, it, expect } from "vitest";
import { countActive, countIdle, countWaitingElsewhere } from "@/components/dashboard/fleet-panel/fleet-stats";

const s = (...statuses: string[]) => statuses.map((status, i) => ({ id: `s${i}`, status }));

describe("fleet stat counts", () => {
  it("counts running and starting as active", () => {
    expect(countActive(s("running", "starting"))).toBe(2);
  });

  it("counts everything else as idle", () => {
    expect(countIdle(s("stopped", "error", "waiting", "paused"))).toBe(4);
  });

  it("treats a missing status as idle, never active", () => {
    expect(countActive(s(...[undefined as unknown as string]))).toBe(0);
    expect(countIdle(s(...[undefined as unknown as string]))).toBe(1);
  });

  it("active and idle are exact complements — they must sum to the total", () => {
    const fleet = s("running", "stopped", "starting", "error", "waiting");
    expect(countActive(fleet) + countIdle(fleet)).toBe(fleet.length);
  });

  it("is zero on an empty fleet", () => {
    expect(countActive([])).toBe(0);
    expect(countIdle([])).toBe(0);
  });
});

describe("fleet stat counts — a session open outside Fleetify", () => {
  // While a terminal or the background supervisor has a session, its row's
  // own `status` only says that Fleetify runs no turn on it. What it is
  // doing is in `external_state`, and the counts go by that, the way the
  // row's own status cell does (`externalStatusCell`).
  const WORKING = { status: "idle", external_where: "terminal", external_state: "working" } as const;
  const WAITING = { status: "idle", external_where: "terminal", external_state: "needs_you" } as const;
  const AT_REST = { status: "idle", external_where: "background", external_state: "idle" } as const;

  it("counts one that works there as active", () => {
    expect(countActive([WORKING])).toBe(1);
    expect(countIdle([WORKING])).toBe(0);
    expect(countWaitingElsewhere([WORKING])).toBe(0);
  });

  it("counts one that waits for the user there as waiting, neither active nor idle", () => {
    expect(countWaitingElsewhere([WAITING])).toBe(1);
    expect(countActive([WAITING])).toBe(0);
    expect(countIdle([WAITING])).toBe(0);
  });

  it("counts one at rest there as idle", () => {
    expect(countIdle([AT_REST])).toBe(1);
    // One that says where it is open but not what it does counts as idle.
    expect(countIdle([{ status: "idle", external_where: "terminal", external_state: null }])).toBe(1);
    expect(countActive([AT_REST])).toBe(0);
  });

  it("goes by the terminal, not by the row's own status, while it is open there", () => {
    const stale = { status: "running", external_where: "terminal", external_state: "idle" } as const;
    expect(countActive([stale])).toBe(0);
    expect(countIdle([stale])).toBe(1);
  });

  it("goes by the row's own status again once it is closed there", () => {
    const closed = { status: "running", external_where: null, external_state: null };
    expect(countActive([closed])).toBe(1);
    expect(countWaitingElsewhere([{ status: "waiting", external_where: null, external_state: null }])).toBe(0);
  });

  it("puts every session in exactly one of the three", () => {
    const fleet = [
      WORKING, WAITING, WAITING, WAITING, AT_REST,
      ...s("running", "stopped", "starting", "error", "waiting"),
    ];
    expect(countActive(fleet)).toBe(3);
    expect(countWaitingElsewhere(fleet)).toBe(3);
    expect(countIdle(fleet)).toBe(4);
    expect(countActive(fleet) + countIdle(fleet) + countWaitingElsewhere(fleet)).toBe(fleet.length);
  });
});
