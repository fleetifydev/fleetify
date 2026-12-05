/**
 * `window.electronAPI.createPR` → the shell's `git_create_pr`. Only a caller
 * that says the user started the PR (the Create PR button, the PR dialog)
 * gets `userInitiated: true`; anything else, the PR the strip opens on its
 * own included, goes as Fleetify's own. Loads the REAL injected preload
 * script, like preload-api-token.test.ts.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const PRELOAD_SRC = readFileSync(
  resolve(process.cwd(), "src-tauri/src/preload.js"),
  "utf8",
);

const invoke = vi.fn((_cmd: string, _args?: unknown) => Promise.resolve<unknown>({ ok: true }));
(window as unknown as { __TAURI__: unknown }).__TAURI__ = {
  core: { invoke },
  event: { listen: () => Promise.resolve(() => {}) },
};

new Function(PRELOAD_SRC)();

type CreatePR = (folder: string, opts: Record<string, unknown>) => Promise<unknown>;
const createPR = () =>
  (window as unknown as { electronAPI: { createPR: CreatePR } }).electronAPI.createPR;

describe("preload window.electronAPI.createPR", () => {
  beforeEach(() => invoke.mockClear());

  it("passes userInitiated when the caller says the user started the PR", async () => {
    await createPR()("/repo", { title: "t", userInitiated: true });
    expect(invoke).toHaveBeenCalledWith(
      "git_create_pr",
      expect.objectContaining({ folder: "/repo", userInitiated: true }),
    );
  });

  it("sends userInitiated false when the caller doesn't say so", async () => {
    await createPR()("/repo", { title: "t" });
    await createPR()("/repo", { title: "t", userInitiated: "yes" });
    for (const call of invoke.mock.calls) {
      expect(call[1]).toEqual(expect.objectContaining({ userInitiated: false }));
    }
  });
});
