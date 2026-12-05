/**
 * Onboarding's verify step asks the agent itself before calling it ready,
 * where the agent can be asked: the scan reads credential files, and an
 * expired Grok or Cursor session stays on disk. Model discovery opens a real
 * session, which the agent refuses while signed out; the backend records the
 * refusal, so a re-read of the scan reports it.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProviderScan } from "@/lib/api";

const mocks = vi.hoisted(() => ({
  fetchAgentModels: vi.fn(),
  apiScanProviders: vi.fn(),
}));
vi.mock("@/lib/api", () => ({
  fetchAgentModels: mocks.fetchAgentModels,
  apiScanProviders: mocks.apiScanProviders,
}));

import { scanAfterLiveSignInCheck } from "../sign-in-check";

/** A scan where Grok reads as signed in or not (other buckets omitted). */
const scanWithGrok = (authenticated: boolean) =>
  ({ grok_build: { installed: true, authenticated, path: "/x/grok" } }) as unknown as ProviderScan;

const noModels = { models: [], current: null };

beforeEach(() => {
  mocks.fetchAgentModels.mockReset();
  mocks.apiScanProviders.mockReset();
});

describe("scanAfterLiveSignInCheck", () => {
  it("re-reads the scan once Grok's discovery has answered", async () => {
    const fromFiles = scanWithGrok(true);
    const afterRefusal = scanWithGrok(false);
    let answer!: () => void;
    mocks.fetchAgentModels.mockReturnValue(
      new Promise((resolve) => {
        answer = () => resolve(noModels);
      }),
    );
    mocks.apiScanProviders.mockResolvedValue(afterRefusal);

    const checked = scanAfterLiveSignInCheck("grok-build", fromFiles);
    await Promise.resolve();
    // Reading it before the session was tried would only repeat the files.
    expect(mocks.apiScanProviders).not.toHaveBeenCalled();
    answer();
    await expect(checked).resolves.toBe(afterRefusal);
    expect(mocks.fetchAgentModels).toHaveBeenCalledWith("grok-build");
  });

  it("checks Cursor and Copilot the same way", async () => {
    mocks.fetchAgentModels.mockResolvedValue(noModels);
    const fresh = scanWithGrok(true);
    mocks.apiScanProviders.mockResolvedValue(fresh);
    await expect(scanAfterLiveSignInCheck("cursor-cli", scanWithGrok(true))).resolves.toBe(fresh);
    await expect(scanAfterLiveSignInCheck("github-copilot", scanWithGrok(true))).resolves.toBe(fresh);
  });

  it("leaves agents without a session probe to the scan", async () => {
    const fromFiles = scanWithGrok(true);
    // Claude Code and Codex answer through their own status commands; Hermes'
    // discovery reads an inventory and OpenCode needs no sign-in.
    for (const id of ["claude-code", "codex-cli", "hermes-agent", "opencode"]) {
      await expect(scanAfterLiveSignInCheck(id, fromFiles)).resolves.toBe(fromFiles);
    }
    expect(mocks.fetchAgentModels).not.toHaveBeenCalled();
  });

  it("keeps the scan's answer when the check can't finish in time", async () => {
    vi.useFakeTimers();
    try {
      const fromFiles = scanWithGrok(true);
      mocks.fetchAgentModels.mockReturnValue(new Promise(() => {}));
      const checked = scanAfterLiveSignInCheck("cursor-cli", fromFiles, 1_000);
      await vi.advanceTimersByTimeAsync(1_000);
      await expect(checked).resolves.toBe(fromFiles);
      expect(mocks.apiScanProviders).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the scan's answer when the re-read fails", async () => {
    const fromFiles = scanWithGrok(true);
    mocks.fetchAgentModels.mockResolvedValue(noModels);
    mocks.apiScanProviders.mockRejectedValue(new Error("Scan failed"));
    await expect(scanAfterLiveSignInCheck("grok-build", fromFiles)).resolves.toBe(fromFiles);
  });
});
