/**
 * `apiScanProviders` serves the backend's cached agent scan (up to 30 s old)
 * unless asked to rescan: the check right after a sign-in must not read a
 * scan taken before it.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { apiScanProviders } from "@/lib/api";

const fetchMock = vi.fn(
  async (_input: RequestInfo | URL, _init?: RequestInit) =>
    new Response(JSON.stringify({}), { status: 200 }),
);

beforeEach(() => {
  delete (window as { fleetify?: unknown }).fleetify;
  fetchMock.mockClear();
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("apiScanProviders", () => {
  it("reads the cached scan by default and a fresh one when forced", async () => {
    await apiScanProviders();
    await apiScanProviders(true);
    const urls = fetchMock.mock.calls.map(([input]) => String(input));
    expect(urls[0]).toMatch(/\/providers\/scan$/);
    expect(urls[1]).toMatch(/\/providers\/scan\?refresh=1$/);
  });
});
