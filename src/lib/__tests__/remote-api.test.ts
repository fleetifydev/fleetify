/**
 * The renderer's calls to the saved-servers API
 * (crates/fleetify-backend/src/routers/remote.rs): what each one sends, what
 * it gives back, and the backend's own words when it refuses.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { API_TOKEN_QUERY, resetApiTokenForTests } from "@/lib/api-token";
import {
  connectServer,
  createConnection,
  deleteConnection,
  listServerDir,
  openRemoteSocket,
  probeServer,
  testConnection,
  updateConnection,
  type RemoteConnectionView,
} from "@/lib/remote-api";

type Bridge = NonNullable<Window["fleetify"]>;

/** Install a `window.fleetify` with only the calls a test needs. */
function bridge(calls: Partial<Bridge>): void {
  (window as { fleetify?: Partial<Bridge> }).fleetify = calls;
}

/** A stubbed fetch that answers every request with `status` and `body`
 *  (JSON, unless it is a string or absent). */
function answering(status: number, body?: unknown) {
  const fetchMock = vi.fn(async (_input: RequestInfo | URL, _init?: RequestInit) =>
    new Response(
      body === undefined ? null : typeof body === "string" ? body : JSON.stringify(body),
      { status },
    ));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

/** Method, URL and parsed JSON body of the `n`-th request. */
function request(fetchMock: ReturnType<typeof answering>, n = 0) {
  const [input, init] = fetchMock.mock.calls[n] ?? [];
  const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
  return { method: init?.method ?? "GET", url: String(input), body };
}

const STAGING: RemoteConnectionView = {
  id: "c1",
  user_id: "u1",
  name: "staging",
  kind: "ssh",
  ssh_alias: null,
  host: "10.0.0.5",
  user: "ubuntu",
  port: null,
  identity_file: null,
  default_path: null,
  default_mode: "run",
  policy: "ask",
  forward_api_keys: false,
  created_at: "2026-11-29T10:00:00+00:00",
  updated_at: "2026-11-29T10:00:00+00:00",
  state: { kind: "disconnected" },
  probe: null,
};

beforeEach(() => {
  resetApiTokenForTests();
  delete (window as { fleetify?: unknown }).fleetify;
});

afterEach(() => {
  vi.unstubAllGlobals();
  delete (window as { fleetify?: unknown }).fleetify;
});

describe("remote API calls", () => {
  it("saves a server and changes it, sending JSON", async () => {
    const fetchMock = answering(200, STAGING);

    await expect(createConnection({ name: "staging", host: "10.0.0.5", user: "ubuntu" })).resolves.toEqual(STAGING);
    expect(request(fetchMock)).toEqual({
      method: "POST",
      url: "/api/remote/connections",
      body: { name: "staging", host: "10.0.0.5", user: "ubuntu" },
    });
    expect(new Headers(fetchMock.mock.calls[0]?.[1]?.headers).get("Content-Type")).toBe("application/json");

    await updateConnection("c1", { default_path: null });
    expect(request(fetchMock, 1)).toEqual({
      method: "PATCH",
      url: "/api/remote/connections/c1",
      body: { default_path: null },
    });
  });

  it("throws the backend's validation message", async () => {
    answering(400, "That host name isn't valid.");
    await expect(createConnection({ name: "x", host: "-oProxyCommand" })).rejects.toThrow("That host name isn't valid.");
  });

  it("explains a name that is taken", async () => {
    answering(409, { error: "duplicate_name" });
    await expect(createConnection({ name: "staging", host: "h" })).rejects.toThrow("You already have a server with that name.");
  });

  it("removes a server, or names the sessions that keep it", async () => {
    const fetchMock = answering(204);
    await expect(deleteConnection("c1")).resolves.toEqual({ ok: true });
    expect(request(fetchMock)).toMatchObject({ method: "DELETE", url: "/api/remote/connections/c1" });

    answering(409, { error: "in_use", sessions: [{ id: "s1", title: "api fix" }] });
    await expect(deleteConnection("c1")).resolves.toEqual({ ok: false, sessions: [{ id: "s1", title: "api fix" }] });
  });

  it("throws the server's error when a probe or a listing fails", async () => {
    const failure = { error: { kind: "unreachable", message: "Can't reach staging.", detail: "ssh: connect: refused" } };
    answering(502, failure);
    await expect(probeServer("c1")).rejects.toThrow("Can't reach staging.");

    const fetchMock = answering(502, failure);
    await expect(listServerDir("c1", null)).rejects.toThrow("Can't reach staging.");
    expect(request(fetchMock)).toEqual({ method: "POST", url: "/api/remote/connections/c1/list-dir", body: { path: null } });
  });

  it("lists a folder as the server names it", async () => {
    const listing = { path: "/home/ubuntu", entries: [{ name: "app", type: "folder", size: null }] };
    const fetchMock = answering(200, listing);
    await expect(listServerDir("c1", "~")).resolves.toEqual(listing);
    expect(request(fetchMock).body).toEqual({ path: "~" });
  });

  it("gives a failed test back as an answer, and a connect as the state it ends in", async () => {
    const failed = { ok: false, error: { kind: "auth_failed", message: "staging refused the sign-in.", detail: "" } };
    answering(200, failed);
    await expect(testConnection({ name: "staging", host: "h" })).resolves.toEqual(failed);

    const fetchMock = answering(200, { state: { kind: "connected", latency_ms: 34, since: "x" } });
    await expect(connectServer("c1")).resolves.toEqual({ kind: "connected", latency_ms: 34, since: "x" });
    expect(request(fetchMock)).toMatchObject({ method: "POST", url: "/api/remote/connections/c1/connect" });
  });
});

describe("openRemoteSocket", () => {
  function captureSockets(): string[] {
    const urls: string[] = [];
    vi.stubGlobal("WebSocket", class {
      constructor(url: string) {
        urls.push(url);
      }
    });
    return urls;
  }

  it("opens /ws/remote with the user's token and the API token", async () => {
    bridge({
      getApiToken: async () => "run-token",
      getAccessToken: async () => ({ token: "jwt", expiresAt: 0 }),
    });
    const urls = captureSockets();

    await openRemoteSocket();

    expect(urls).toHaveLength(1);
    const url = new URL(urls[0] ?? "");
    expect(url.pathname).toBe("/ws/remote");
    expect(url.searchParams.get("token")).toBe("jwt");
    expect(url.searchParams.get(API_TOKEN_QUERY)).toBe("run-token");
  });

  it("asks for a fresh token once, then refuses to open without one", async () => {
    const getAccessToken = vi.fn(async () => null);
    bridge({ getApiToken: async () => "run-token", getAccessToken });
    const urls = captureSockets();

    await expect(openRemoteSocket()).rejects.toThrow("No access token — sign in required");

    expect(getAccessToken).toHaveBeenCalledTimes(2);
    expect(getAccessToken).toHaveBeenLastCalledWith({ force: true });
    expect(urls).toEqual([]);
  });
});
