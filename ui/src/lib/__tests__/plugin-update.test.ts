import { describe, it, expect } from "vitest";
import { semverGt, isMajorBump } from "../semver";
import { approvalConflict, computeUpdateInfo, isSafeUpdate } from "../plugin-update";

describe("semver", () => {
  it("semverGt compares numerically", () => {
    expect(semverGt("0.2.0", "0.1.0")).toBe(true);
    expect(semverGt("1.0.0", "0.9.9")).toBe(true);
    expect(semverGt("0.1.0", "0.1.0")).toBe(false);
    expect(semverGt("0.1.0", "0.2.0")).toBe(false);
    expect(semverGt("1.2.10", "1.2.9")).toBe(true);
    expect(semverGt("garbage", "0.1.0")).toBe(false); // unparseable → no update
  });
  it("isMajorBump detects a major increase", () => {
    expect(isMajorBump("1.4.0", "2.0.0")).toBe(true);
    expect(isMajorBump("0.1.0", "0.2.0")).toBe(false);
    expect(isMajorBump("0.9.0", "1.0.0")).toBe(true);
  });
});

// Mocks mirror the real shapes: PluginInstall carries `version` at the top
// level and its installed manifest's secrets under `manifest.requires_secrets`;
// CatalogPlugin carries the latest version + secrets under `manifest`.
const inst = (version: string, secretKeys: string[] = []) => ({
  plugin_name: "p", version,
  manifest: { requires_secrets: secretKeys.map(k => ({ key: k, label: k })) },
} as any);
const cat = (version: string, secretKeys: string[] = []) => ({
  manifest: { version, requires_secrets: secretKeys.map(k => ({ key: k, label: k })) },
} as any);

describe("computeUpdateInfo", () => {
  it("no update when versions equal", () => {
    expect(computeUpdateInfo(inst("0.1.0"), cat("0.1.0")).updateAvailable).toBe(false);
  });
  it("minor update is safe", () => {
    const u = computeUpdateInfo(inst("0.1.0"), cat("0.2.0"));
    expect(u.updateAvailable).toBe(true);
    expect(u.isMajor).toBe(false);
    expect(u.addsSecret).toBe(false);
    expect(u.newVersion).toBe("0.2.0");
  });
  it("major update flagged", () => {
    expect(computeUpdateInfo(inst("0.9.0"), cat("1.0.0")).isMajor).toBe(true);
  });
  it("adds-secret flagged when catalog declares a new key", () => {
    const u = computeUpdateInfo(inst("0.1.0", ["A"]), cat("0.2.0", ["A", "B"]));
    expect(u.addsSecret).toBe(true);
    expect(u.newSecretKeys).toEqual(["B"]);
  });
});

describe("updates that add pieces that run code", () => {
  const declares = (mcp: number, hooks = 0, commands = 0) => ({
    mcp_servers: mcp, templates: 0, workflows: 0, prompts: 0,
    providers: { "claude-code": { skills: 1, hooks, commands } },
  });
  type Install = Parameters<typeof computeUpdateInfo>[0];
  type Catalog = Parameters<typeof computeUpdateInfo>[1];
  const shape = (version: string, d: ReturnType<typeof declares>) =>
    ({ plugin_name: "p", version, manifest: { version, requires_secrets: [], declares: d } });
  const installed = (v: string, d: ReturnType<typeof declares>) => shape(v, d) as unknown as Install;
  const listed = (v: string, d: ReturnType<typeof declares>) => shape(v, d) as unknown as Catalog;

  it("an update declaring a new MCP server, hook or command is not auto-applied", () => {
    for (const next of [declares(2), declares(1, 1), declares(1, 0, 1)]) {
      const u = computeUpdateInfo(installed("0.1.0", declares(1)), listed("0.2.0", next));
      expect(u.addsCodeRunning).toBe(true);
      expect(isSafeUpdate(u)).toBe(false);
    }
  });

  it("an update with the same pieces stays safe", () => {
    const u = computeUpdateInfo(installed("0.1.0", declares(1, 1, 1)), listed("0.2.0", declares(1, 1, 1)));
    expect(u.addsCodeRunning).toBe(false);
    expect(isSafeUpdate(u)).toBe(true);
  });
});

describe("approvalConflict", () => {
  it("reads the 409 bodies the backend sends for installs to review", () => {
    const body = { code: "update_needs_review", detail: "d", reasons: ["adds the hook h"] };
    expect(approvalConflict({ status: 409, body })).toEqual(body);
  });
  it("ignores any other failure", () => {
    expect(approvalConflict({ status: 409, body: { error: "already installed" } })).toBeNull();
    expect(approvalConflict({ status: 500, body: { code: "update_needs_review" } })).toBeNull();
    expect(approvalConflict(new Error("x"))).toBeNull();
    expect(approvalConflict(null)).toBeNull();
  });
});
