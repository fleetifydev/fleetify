import { beforeEach, describe, expect, it } from "vitest";
import { accountKey, billingOf, fleetUse, fleetUseLine, lineOfUse, liveWindow, useUsageStore } from "../usage-store";

const NOW = 1_764_000_000_000;
const st = () => useUsageStore.getState();

beforeEach(() => useUsageStore.setState({ billing: {}, accounts: {}, accountOf: {}, auth: {}, defaults: {} }));

describe("usage store", () => {
  it("keeps billing per session and windows per account", () => {
    st().ingest("a", { provider: "claude", account: "system" }, { billing: "subscription", windows: [] });
    st().ingest("b", { provider: "claude", account: "system" }, { windows: [{ id: "five_hour", used: 0.42, resets_at: NOW + 3_600_000, status: "ok", minutes: 300 }] });
    expect(st().billing).toEqual({ a: "subscription" });
    // b's reading belongs to the account a shares
    expect(st().accounts["claude:system"]!.windows.five_hour!.used).toBe(0.42);
  });

  it("keeps the last share when a later reading of the same window leaves it out", () => {
    const w = { id: "five_hour", resets_at: NOW + 1000, status: "ok", minutes: 300 };
    st().ingest("a", { provider: "claude", account: "system" }, { windows: [{ ...w, used: 0.6 }] });
    st().ingest("a", { provider: "claude", account: "system" }, { windows: [{ ...w, used: null, status: "warning" }] });
    const got = st().accounts["claude:system"]!.windows.five_hour!;
    expect(got.used).toBe(0.6);
    expect(got.status).toBe("warning");
  });

  it("treats a window past its reset as fresh", () => {
    expect(liveWindow({ id: "five_hour", used: 0.9, resetsAt: NOW - 1, status: "warning", minutes: 300, overage: false, at: NOW - 10 }, NOW).used).toBe(0);
  });
});

describe("what a session's use reads as", () => {
  it("on a subscription: its account's tightest window, never dollars", () => {
    st().ingest("a", { provider: "claude", account: "system" }, { billing: "subscription", windows: [
      { id: "five_hour", used: 0.42, resets_at: NOW + 3_600_000, status: "ok", minutes: 300 },
      { id: "seven_day", used: 0.81, resets_at: NOW + 86_400_000, status: "warning", minutes: 10080 },
    ] });
    const line = lineOfUse({ id: "a", tool: "claude", budget_used: 3.2 }, st(), NOW)!;
    expect(line.kind).toBe("plan");
    expect(line.text).toBe("Weekly 81%");
  });

  it("on an API key: what it cost; unknown billing: nothing, unless the API value is asked for", () => {
    st().ingest("k", { provider: "claude", account: "system" }, { billing: "api" });
    expect(lineOfUse({ id: "k", budget_used: 1.2 }, st(), NOW)).toMatchObject({ kind: "money", text: "$1.20", estimate: false });
    expect(lineOfUse({ id: "u", budget_used: 1.2 }, st(), NOW)).toBeNull();
    expect(lineOfUse({ id: "u", budget_used: 1.2 }, st(), NOW, { estimate: true })).toMatchObject({ kind: "money", text: "≈$1.20 API value", estimate: true });
  });
});

describe("the fleet's use", () => {
  it("sums money only for what was paid per use, and lists each subscription account once", () => {
    st().ingest("a", { provider: "claude", account: "system" }, { billing: "subscription", windows: [{ id: "five_hour", used: 0.95, resets_at: NOW + 60_000, status: "warning", minutes: 300 }] });
    st().ingest("b", { provider: "claude", account: "system" }, { billing: "subscription" });
    st().ingest("c", { provider: "codex", account: "system" }, { billing: "api" });
    const u = fleetUse([
      { id: "a", tool: "claude", budget_used: 5 }, { id: "b", tool: "claude", budget_used: 2 },
      { id: "c", tool: "codex", budget_used: 1.5 }, { id: "d", tool: "claude", budget_used: 0.5 },
    ], st(), NOW);
    expect(u.paid).toBe(1.5);
    expect(u.estimate).toBe(0.5);
    expect(u.plans).toHaveLength(1);
    expect(u.plans[0]!.sessions).toBe(2);
    expect(fleetUseLine(u)).toEqual({ text: "Claude 5-hour 95%", status: "warning" });
  });
});

describe("accounts read before any run", () => {
  const max = { provider: "claude", account: "dir:.claude-2", label: "me@x", isDefault: true, loggedIn: true, billing: "subscription" as const, plan: "max", method: "claude.ai", org: null };
  it("a session with no account set runs on its provider's default account", () => {
    useUsageStore.setState({ defaults: { claude: "dir:.claude-2" } });
    expect(accountKey({ tool: "claude-code", account_id: null }, st().defaults)).toBe("claude:dir:.claude-2");
    expect(accountKey({ tool: "claude-code", account_id: "acc1" }, st().defaults)).toBe("claude:acc1");
  });
  it("takes the billing from the account's CLI until the agent itself says", () => {
    useUsageStore.setState({ auth: { "claude:dir:.claude-2": max }, defaults: { claude: "dir:.claude-2" } });
    const s = { id: "old", tool: "claude-code", account_id: null, budget_used: 8.71 };
    expect(billingOf(s, st())).toBe("subscription");
    // an old session on a Max plan: its plan, never a dollar estimate
    expect(lineOfUse(s, st(), NOW)).toMatchObject({ kind: "plan", text: "Max" });
    expect(fleetUse([s], st(), NOW).estimate).toBe(0);
  });
});
