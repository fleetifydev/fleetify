import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook } from "@testing-library/react";

// The mark is a backend call; nothing here reaches the network.
const apiFetch = vi.hoisted(() => vi.fn<(url: string, init?: RequestInit) => Promise<Response>>());
vi.mock("@/lib/api", () => ({ apiFetch }));

import { useMarkViewed } from "../use-mark-viewed";
import type { Session } from "@/types/session";

/** A row a terminal session surfaced as, not opened in Fleetify yet. */
const row = (fields: Partial<Session> = {}): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  created_at: "2026-11-27T00:00:00Z",
  origin: "cli", external_where: "terminal", external_state: "idle",
  external_seen_at: "2026-11-27T10:00:00Z", viewed_at: null,
  ...fields,
} as Session);

/** The requests sent, as "METHOD url". */
const requests = () => apiFetch.mock.calls.map(([url, init]) => `${init?.method ?? "GET"} ${url}`);

/** Lets a sent mark finish, so a rejection it left unhandled fails the test. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

const open = (session: Session | undefined) =>
  renderHook(({ shown }: { shown: Session | undefined }) => useMarkViewed(shown), {
    initialProps: { shown: session },
  });

beforeEach(() => {
  apiFetch.mockReset();
  apiFetch.mockImplementation(async () => new Response(JSON.stringify({ ok: true }), { status: 200 }));
});

describe("useMarkViewed", () => {
  it("marks a terminal session the first time the chat view opens it", async () => {
    open(row());
    expect(requests()).toEqual(["POST /api/sessions/row-1/viewed"]);
    await settle();
  });

  // The list poll hands back a new object for a row that is open elsewhere on
  // every tick: `external_seen_at` moves, and the state with it.
  it("marks it once while it stays open, however often the row changes", async () => {
    const view = open(row());
    view.rerender({ shown: row({ external_seen_at: "2026-11-27T10:00:05Z", external_state: "working" }) });
    view.rerender({ shown: row({ external_seen_at: "2026-11-27T10:00:10Z", external_state: "needs_you" }) });
    view.rerender({ shown: row({ external_seen_at: "2026-11-27T10:00:15Z", external_where: null, external_state: null }) });
    expect(requests()).toEqual(["POST /api/sessions/row-1/viewed"]);
    await settle();
  });

  it("leaves a row alone once the list says it was opened", async () => {
    open(row({ viewed_at: "2026-11-27T10:00:01Z" }));
    await settle();
    expect(requests()).toEqual([]);
  });

  it("leaves a session only Fleetify has alone", async () => {
    open(row({ origin: null, external_where: null, external_state: null, external_seen_at: null }));
    await settle();
    expect(requests()).toEqual([]);
  });

  it("does nothing while no session is open", async () => {
    open(undefined);
    await settle();
    expect(requests()).toEqual([]);
  });

  it("marks a Fleetify session that was once open in a terminal", async () => {
    open(row({ id: "mine", origin: null, external_where: null, external_state: null }));
    expect(requests()).toEqual(["POST /api/sessions/mine/viewed"]);
    await settle();
  });

  it("marks an open session when a terminal picks it up", async () => {
    const view = open(row({ origin: null, external_where: null, external_state: null, external_seen_at: null }));
    expect(requests()).toEqual([]);
    view.rerender({ shown: row({ origin: null }) });
    expect(requests()).toEqual(["POST /api/sessions/row-1/viewed"]);
    await settle();
  });

  it("marks each terminal session the user moves to", async () => {
    const view = open(row());
    view.rerender({ shown: row({ id: "row-2" }) });
    expect(requests()).toEqual([
      "POST /api/sessions/row-1/viewed",
      "POST /api/sessions/row-2/viewed",
    ]);
    await settle();
  });

  it("tries again the next time the row is opened when the mark failed", async () => {
    apiFetch.mockImplementationOnce(async () => new Response("db error", { status: 500 }));
    const view = open(row());
    await settle();
    expect(requests()).toHaveLength(1);

    // Still open, and the list still says it was never opened: no retry loop.
    view.rerender({ shown: row({ external_seen_at: "2026-11-27T10:00:05Z" }) });
    await settle();
    expect(requests()).toHaveLength(1);

    view.rerender({ shown: row({ id: "row-2", viewed_at: "2026-11-27T10:00:01Z" }) });
    view.rerender({ shown: row() });
    await settle();
    expect(requests()).toEqual([
      "POST /api/sessions/row-1/viewed",
      "POST /api/sessions/row-1/viewed",
    ]);
  });

  it("swallows a mark that never reached the backend", async () => {
    apiFetch.mockImplementationOnce(async () => { throw new TypeError("Failed to fetch"); });
    open(row());
    await settle();
    expect(requests()).toHaveLength(1);
  });
});
