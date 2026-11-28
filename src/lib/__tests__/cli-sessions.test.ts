import { describe, it, expect, vi, beforeEach } from "vitest";

// The backend calls go through apiFetch; nothing here reaches the network.
const apiFetch = vi.hoisted(() => vi.fn<(url: string, init?: RequestInit) => Promise<Response>>());
vi.mock("@/lib/api", () => ({ apiFetch }));

import {
  isTerminalLinked,
  isRosterEligible,
  externalStatusText,
  externalStatusCell,
  fetchCliSessionsEnabled,
  setCliSessionsEnabled,
  markViewed,
} from "../cli-sessions";

/** A backend answer with a JSON body. */
const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

/** The one request that was sent. */
function sent(): { url: string; init: RequestInit } {
  expect(apiFetch).toHaveBeenCalledTimes(1);
  const [url, init = {}] = apiFetch.mock.calls[0]!;
  return { url, init };
}

beforeEach(() => {
  apiFetch.mockReset();
});

describe("isTerminalLinked", () => {
  it("is true for a row surfaced from a terminal", () => {
    expect(isTerminalLinked({ origin: "cli", external_seen_at: null })).toBe(true);
  });

  it("is true for a row surfaced from the background supervisor", () => {
    expect(isTerminalLinked({ origin: "claude-bg", external_seen_at: null })).toBe(true);
  });

  it("is true for a Fleetify row that was once seen open elsewhere", () => {
    expect(isTerminalLinked({ origin: null, external_seen_at: "2026-11-27T00:00:00Z" })).toBe(true);
  });

  it("is false for a plain Fleetify row", () => {
    expect(isTerminalLinked({ origin: null, external_seen_at: null })).toBe(false);
  });

  it("is false for a row from a backend that sends neither field", () => {
    expect(isTerminalLinked({})).toBe(false);
  });
});

describe("isRosterEligible", () => {
  it("takes a session only Fleetify has", () => {
    expect(isRosterEligible({ origin: null, external_where: null, adopted_at: null })).toBe(true);
    expect(isRosterEligible({})).toBe(true);
  });

  it("leaves out a session that is open in a terminal right now", () => {
    expect(isRosterEligible({ origin: null, external_where: "terminal", adopted_at: null })).toBe(false);
  });

  it("leaves out a session that runs in the background right now", () => {
    expect(isRosterEligible({ origin: null, external_where: "background", adopted_at: null })).toBe(false);
  });

  it("leaves out a surfaced session the user has not sent to from Fleetify", () => {
    expect(isRosterEligible({ origin: "cli", external_where: null, adopted_at: null })).toBe(false);
    expect(isRosterEligible({ origin: "claude-bg", external_where: null, adopted_at: null })).toBe(false);
  });

  it("takes a surfaced session once the user has sent to it and it has closed elsewhere", () => {
    expect(isRosterEligible({ origin: "cli", external_where: null, adopted_at: "2026-11-27T10:00:00Z" })).toBe(true);
    expect(isRosterEligible({ origin: "claude-bg", external_where: null, adopted_at: "2026-11-27T10:00:00Z" })).toBe(true);
  });

  it("leaves out an adopted session while it is open elsewhere again", () => {
    expect(isRosterEligible({ origin: "cli", external_where: "terminal", adopted_at: "2026-11-27T10:00:00Z" })).toBe(false);
  });
});

describe("externalStatusText", () => {
  it("says what a session open in a terminal is doing", () => {
    expect(externalStatusText({ external_where: "terminal", external_state: "working" })).toBe("Open in a terminal · Working");
    expect(externalStatusText({ external_where: "terminal", external_state: "idle" })).toBe("Open in a terminal · Idle");
    expect(externalStatusText({ external_where: "terminal", external_state: "needs_you" })).toBe("Open in a terminal · Waiting for you");
  });

  it("says what a session running in the background is doing", () => {
    expect(externalStatusText({ external_where: "background", external_state: "working" })).toBe("Running in the background · Working");
    expect(externalStatusText({ external_where: "background", external_state: "idle" })).toBe("Running in the background · Idle");
    expect(externalStatusText({ external_where: "background", external_state: "needs_you" })).toBe("Running in the background · Waiting for you");
  });

  it("is null for a session that isn't open elsewhere", () => {
    expect(externalStatusText({ external_where: null, external_state: null })).toBeNull();
    expect(externalStatusText({})).toBeNull();
  });

  it("is null once the session has closed, whatever state is left on the row", () => {
    expect(externalStatusText({ external_where: null, external_state: "working" })).toBeNull();
  });

  it("says only where it is open when the row has no state", () => {
    expect(externalStatusText({ external_where: "terminal", external_state: null })).toBe("Open in a terminal");
    expect(externalStatusText({ external_where: "background" })).toBe("Running in the background");
  });
});

describe("externalStatusCell", () => {
  it("gives a session at work the running look and the label WORKING", () => {
    expect(externalStatusCell({ external_where: "terminal", external_state: "working" }))
      .toEqual({ tone: "running", label: "WORKING" });
  });

  it("gives a session at rest the idle look and the label IDLE", () => {
    expect(externalStatusCell({ external_where: "terminal", external_state: "idle" }))
      .toEqual({ tone: "idle", label: "IDLE" });
  });

  it("gives a session that waits for the user the waiting look and the label WAITING", () => {
    expect(externalStatusCell({ external_where: "terminal", external_state: "needs_you" }))
      .toEqual({ tone: "waiting", label: "WAITING" });
  });

  it("is the same for a session in the background", () => {
    expect(externalStatusCell({ external_where: "background", external_state: "working" }))
      .toEqual({ tone: "running", label: "WORKING" });
  });

  it("is IDLE for a row that says where it is open but not what it does", () => {
    expect(externalStatusCell({ external_where: "terminal", external_state: null }))
      .toEqual({ tone: "idle", label: "IDLE" });
  });

  it("is null for a session that isn't open elsewhere, whatever state is left on the row", () => {
    expect(externalStatusCell({ external_where: null, external_state: null })).toBeNull();
    expect(externalStatusCell({ external_where: null, external_state: "working" })).toBeNull();
    expect(externalStatusCell({})).toBeNull();
  });
});

describe("fetchCliSessionsEnabled", () => {
  it("reads the switch from the backend", async () => {
    apiFetch.mockResolvedValueOnce(json({ enabled: false }));
    await expect(fetchCliSessionsEnabled()).resolves.toBe(false);
    const { url, init } = sent();
    expect(url).toBe("/api/cli-sessions/settings");
    // A plain read: no method, so a GET.
    expect(init.method).toBeUndefined();

    apiFetch.mockResolvedValueOnce(json({ enabled: true }));
    await expect(fetchCliSessionsEnabled()).resolves.toBe(true);
  });

  it("rejects when the backend can't answer", async () => {
    apiFetch.mockResolvedValueOnce(new Response("db error", { status: 500 }));
    await expect(fetchCliSessionsEnabled()).rejects.toThrow();
  });

  it("rejects an answer that doesn't say on or off", async () => {
    apiFetch.mockResolvedValueOnce(json({}));
    await expect(fetchCliSessionsEnabled()).rejects.toThrow();
  });
});

describe("setCliSessionsEnabled", () => {
  it("saves the choice and answers with what the backend holds", async () => {
    apiFetch.mockResolvedValueOnce(json({ enabled: true }));
    await expect(setCliSessionsEnabled(true)).resolves.toBe(true);

    const { url, init } = sent();
    expect(url).toBe("/api/cli-sessions/settings");
    expect(init.method).toBe("PUT");
    expect(new Headers(init.headers).get("Content-Type")).toBe("application/json");
    expect(JSON.parse(init.body as string)).toEqual({ enabled: true });
  });

  it("sends off as off", async () => {
    apiFetch.mockResolvedValueOnce(json({ enabled: false }));
    await expect(setCliSessionsEnabled(false)).resolves.toBe(false);
    expect(JSON.parse(sent().init.body as string)).toEqual({ enabled: false });
  });

  it("rejects when the backend couldn't save it", async () => {
    apiFetch.mockResolvedValueOnce(new Response("db error", { status: 500 }));
    await expect(setCliSessionsEnabled(false)).rejects.toThrow();
  });
});

describe("markViewed", () => {
  it("posts to the row's viewed route", async () => {
    apiFetch.mockResolvedValueOnce(json({ ok: true }));
    await expect(markViewed("row-1")).resolves.toBeUndefined();

    const { url, init } = sent();
    expect(url).toBe("/api/sessions/row-1/viewed");
    expect(init.method).toBe("POST");
  });

  it("rejects when the backend doesn't know the row", async () => {
    apiFetch.mockResolvedValueOnce(new Response("session not found", { status: 404 }));
    await expect(markViewed("gone")).rejects.toThrow();
  });
});
