/**
 * The editors' save against the backend's file API
 * (crates/fleetify-backend/src/routers/workspace.rs): save sends `PUT` with
 * `{ path, content }`. It answers `{ ok, error? }`, and save reports success
 * from that `ok`, not from the HTTP status.
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { apiSave } from "@/components/workspace/workspace-panel";

/** A stubbed fetch that answers every request with `body` as JSON. */
function answering(body: unknown, status = 200) {
  return vi.fn(async (_input: RequestInfo | URL, _init?: RequestInit) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } }));
}

/** What the `n`-th request sent. */
function sent(fetchMock: ReturnType<typeof answering>, n = 0) {
  const [input, init] = fetchMock.mock.calls[n] ?? [];
  return {
    url: String(input),
    method: init?.method,
    contentType: new Headers(init?.headers).get("Content-Type"),
    body: JSON.parse(String(init?.body)) as unknown,
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("workspace file actions", () => {
  it("save sends PUT with the path and content and reports the reply's ok", async () => {
    const saved = answering({ ok: true });
    vi.stubGlobal("fetch", saved);

    await expect(apiSave("/repo/a.ts", "let a = 1;\n")).resolves.toBe(true);
    expect(sent(saved)).toEqual({
      url: "/api/fs/file",
      method: "PUT",
      contentType: "application/json",
      body: { path: "/repo/a.ts", content: "let a = 1;\n" },
    });

    // write_file answers 200 with `ok: false` when the write fails.
    vi.stubGlobal("fetch", answering({ ok: false, error: "permission denied" }));
    await expect(apiSave("/repo/a.ts", "x")).resolves.toBe(false);

    vi.stubGlobal("fetch", vi.fn(async () => new Response("forbidden", { status: 403 })));
    await expect(apiSave("/repo/a.ts", "x")).resolves.toBe(false);
  });
});
