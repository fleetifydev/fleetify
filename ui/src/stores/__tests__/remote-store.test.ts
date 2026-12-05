/**
 * The renderer's live view of the user's saved servers: the list from the
 * API, kept current by the `/ws/remote` socket (a snapshot, then state,
 * probe, prompt and prompt_closed events), the prompt answers sent back on
 * it, and the one-time import of the old Remote tab's hosts.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetApiTokenForTests } from "@/lib/api-token";
import type { ConnState, ProbeResult, PromptRequest, RemoteConnectionView } from "@/lib/remote-api";
import { useRemoteStore } from "../remote-store";

type Bridge = NonNullable<Window["fleetify"]>;

/** A WebSocket the test drives: it is open at once, records what the store
 *  sends, and `emit` delivers a frame from the backend. */
class FakeSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSED = 3;
  static instances: FakeSocket[] = [];
  readonly url: string;
  readyState = FakeSocket.OPEN;
  sent: string[] = [];
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;

  constructor(url: string) {
    this.url = url;
    FakeSocket.instances.push(this);
  }

  send(data: string) {
    this.sent.push(data);
  }

  close() {
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.();
  }

  emit(frame: unknown) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }
}

type Route = (init?: RequestInit) => Response;

/** Stubs fetch with one handler per `"METHOD /path"`; anything else is a 404. */
function serve(routes: Record<string, Route>) {
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const route = routes[`${init?.method ?? "GET"} ${String(input)}`];
    return route ? route(init) : new Response("Not found.", { status: 404 });
  });
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

/** The requests made to `"METHOD /path"`. */
const callsTo = (fetchMock: ReturnType<typeof serve>, route: string) =>
  fetchMock.mock.calls.filter(([input, init]) => `${init?.method ?? "GET"} ${String(input)}` === route);

function view(id: string, name: string, state: ConnState = { kind: "disconnected" }, probe: ProbeResult | null = null): RemoteConnectionView {
  return {
    id,
    user_id: "u1",
    name,
    kind: "ssh",
    ssh_alias: null,
    host: `${name}.test`,
    user: "ubuntu",
    port: null,
    identity_file: null,
    default_path: null,
    default_mode: "run",
    policy: "ask",
    forward_api_keys: false,
    created_at: "2026-11-29T10:00:00+00:00",
    updated_at: "2026-11-29T10:00:00+00:00",
    state,
    probe,
  };
}

const PROBE: ProbeResult = {
  platform: "posix",
  os: "Linux Ubuntu 24.04.1 LTS",
  arch: "x86_64",
  shell: "/bin/bash",
  home: "/home/ubuntu",
  path: "/usr/bin",
  agents: [],
  probed_at: "2026-11-29T10:00:00+00:00",
};

const CONNECTED: ConnState = { kind: "connected", latency_ms: 34, since: "2026-11-29T10:00:00+00:00" };

function prompt(id: string, interactive = true): PromptRequest {
  return {
    id,
    connection_id: "c1",
    kind: { kind: "password" },
    text: "ubuntu@staging.test's password: ",
    interactive,
    direct: false,
  };
}

const snapshot = (over: { states?: unknown[]; probes?: unknown[]; prompts?: unknown[] } = {}) => ({
  type: "snapshot",
  states: [],
  probes: [],
  prompts: [],
  ...over,
});

const state = () => useRemoteStore.getState();

/** Runs `init` and waits for the socket it opens. */
async function started(): Promise<FakeSocket> {
  state().init();
  await vi.waitFor(() => expect(FakeSocket.instances).toHaveLength(1));
  return FakeSocket.instances[0]!;
}

beforeEach(() => {
  resetApiTokenForTests();
  state().stop();
  localStorage.clear();
  FakeSocket.instances = [];
  vi.stubGlobal("WebSocket", FakeSocket);
  (window as { fleetify?: Partial<Bridge> }).fleetify = {
    getApiToken: async () => "run-token",
    getAccessToken: async () => ({ token: "jwt", expiresAt: 0 }),
  };
});

afterEach(() => {
  state().stop();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  localStorage.clear();
  delete (window as { fleetify?: unknown }).fleetify;
});

describe("useRemoteStore", () => {
  it("applies the socket snapshot and later state events", async () => {
    serve({ "GET /api/remote/connections": () => json([view("c1", "staging")]) });
    const socket = await started();
    await vi.waitFor(() => expect(state().loaded).toBe(true));
    expect(socket.url).toContain("/ws/remote?token=jwt");

    socket.emit(snapshot({ states: [{ id: "c1", state: { kind: "connecting" } }] }));
    expect(state().states.c1).toEqual({ kind: "connecting" });
    expect(state().connections[0]?.state).toEqual({ kind: "connecting" });

    socket.emit({ type: "state", id: "c1", state: CONNECTED });
    expect(state().states.c1).toEqual(CONNECTED);
    expect(state().connections[0]?.state).toEqual(CONNECTED);

    socket.emit({ type: "probe", id: "c1", probe: PROBE });
    expect(state().probes.c1).toEqual(PROBE);
    expect(state().connections[0]?.probe).toEqual(PROBE);
  });

  it("replaces states, probes and prompts with each snapshot", async () => {
    serve({ "GET /api/remote/connections": () => json([view("c1", "staging")]) });
    const socket = await started();
    await vi.waitFor(() => expect(state().loaded).toBe(true));
    socket.emit(snapshot({
      states: [{ id: "c1", state: CONNECTED }],
      probes: [{ id: "c1", probe: PROBE }],
      prompts: [prompt("p1"), prompt("p2")],
    }));
    state().focusPrompt("p1");
    expect(state().connections[0]?.probe).toEqual(PROBE);

    // Sent again after the socket fell behind: what it no longer lists is gone.
    socket.emit(snapshot({ states: [{ id: "c1", state: { kind: "disconnected" } }], prompts: [prompt("p2")] }));

    expect(state().states).toEqual({ c1: { kind: "disconnected" } });
    expect(state().probes).toEqual({});
    expect(state().prompts.map((p) => p.id)).toEqual(["p2"]);
    expect(state().focusedPromptId).toBeNull();
    expect(state().connections[0]).toMatchObject({ state: { kind: "disconnected" }, probe: null });
  });

  it("adds each prompt once, in order, and drops it when it closes", async () => {
    serve({ "GET /api/remote/connections": () => json([]) });
    const socket = await started();
    socket.emit(snapshot({ prompts: [prompt("p1")] }));

    socket.emit({ type: "prompt", prompt: prompt("p1") });
    socket.emit({ type: "prompt", prompt: prompt("p2", false) });
    expect(state().prompts.map((p) => p.id)).toEqual(["p1", "p2"]);

    state().focusPrompt("p2");
    socket.emit({ type: "prompt_closed", id: "p2" });
    expect(state().prompts.map((p) => p.id)).toEqual(["p1"]);
    expect(state().focusedPromptId).toBeNull();
  });

  it("answers a prompt over the socket and keeps nothing of the answer", async () => {
    serve({ "GET /api/remote/connections": () => json([]) });
    const socket = await started();
    socket.emit(snapshot({ prompts: [prompt("p1"), prompt("p2")] }));
    state().focusPrompt("p1");

    state().answerPrompt("p1", "hunter2");
    state().answerPrompt("p2", null);

    expect(socket.sent.map((s) => JSON.parse(s))).toEqual([
      { type: "prompt_answer", id: "p1", answer: "hunter2" },
      { type: "prompt_answer", id: "p2", answer: null },
    ]);
    expect(state().prompts).toEqual([]);
    expect(state().focusedPromptId).toBeNull();
    expect(JSON.stringify(state())).not.toContain("hunter2");
  });

  it("imports legacy localStorage hosts once and clears them", async () => {
    const hosts = [{ id: "h1", host: "10.0.0.5", user: "ubuntu", port: 22 }];
    localStorage.setItem("fleet:ssh-hosts", JSON.stringify(hosts));
    localStorage.setItem("fleet:ssh-hosts-hidden", JSON.stringify(["cfg:pi"]));
    let imported = false;
    const fetchMock = serve({
      "GET /api/remote/connections": () => json(imported ? [view("c1", "10.0.0.5")] : []),
      "POST /api/remote/import": () => {
        imported = true;
        return json({ imported: 1, skipped: 0 });
      },
    });

    await started();
    await vi.waitFor(() => expect(localStorage.getItem("fleet:ssh-hosts")).toBeNull());
    expect(localStorage.getItem("fleet:ssh-hosts-hidden")).toBeNull();
    const posts = callsTo(fetchMock, "POST /api/remote/import");
    expect(posts).toHaveLength(1);
    expect(JSON.parse(String(posts[0]?.[1]?.body))).toEqual({ hosts });
    // The imported server shows without waiting for anything else.
    await vi.waitFor(() => expect(state().connections.map((c) => c.name)).toEqual(["10.0.0.5"]));

    state().init();
    await new Promise((done) => setTimeout(done, 0));
    expect(callsTo(fetchMock, "POST /api/remote/import")).toHaveLength(1);
  });

  it("keeps the legacy hosts when the import fails, and tries again on the next init", async () => {
    const hosts = JSON.stringify([{ host: "10.0.0.5", user: "ubuntu" }]);
    localStorage.setItem("fleet:ssh-hosts", hosts);
    localStorage.setItem("fleet:ssh-hosts-hidden", "[]");
    let importWorks = false;
    const fetchMock = serve({
      "GET /api/remote/connections": () => json([]),
      "POST /api/remote/import": () => (importWorks ? json({ imported: 1, skipped: 0 }) : new Response("db error", { status: 500 })),
    });

    await started();
    await vi.waitFor(() => expect(callsTo(fetchMock, "POST /api/remote/import")).toHaveLength(1));
    await new Promise((done) => setTimeout(done, 0));
    expect(localStorage.getItem("fleet:ssh-hosts")).toBe(hosts);
    expect(localStorage.getItem("fleet:ssh-hosts-hidden")).toBe("[]");

    importWorks = true;
    state().init();
    await vi.waitFor(() => expect(localStorage.getItem("fleet:ssh-hosts")).toBeNull());
    expect(callsTo(fetchMock, "POST /api/remote/import")).toHaveLength(2);
    expect(FakeSocket.instances).toHaveLength(1);
  });

  it("opens one socket however often init runs, and reconnects 2 s after it closes", async () => {
    vi.useFakeTimers();
    serve({ "GET /api/remote/connections": () => json([]) });
    const first = await started();
    state().init();
    await vi.advanceTimersByTimeAsync(5000);
    expect(FakeSocket.instances).toHaveLength(1);

    first.close();
    await vi.advanceTimersByTimeAsync(1900);
    expect(FakeSocket.instances).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(200);
    expect(FakeSocket.instances).toHaveLength(2);

    // A frame from the old socket no longer counts.
    first.emit(snapshot({ prompts: [prompt("p1")] }));
    expect(state().prompts).toEqual([]);
  });

  it("tries the socket again in 2 s while there is no sign-in token", async () => {
    vi.useFakeTimers();
    serve({ "GET /api/remote/connections": () => json([]) });
    let token: string | null = null;
    (window as { fleetify?: Partial<Bridge> }).fleetify = {
      getApiToken: async () => "run-token",
      getAccessToken: async () => (token ? { token, expiresAt: 0 } : null),
    };

    state().init();
    await vi.advanceTimersByTimeAsync(100);
    expect(FakeSocket.instances).toHaveLength(0);

    token = "jwt";
    await vi.advanceTimersByTimeAsync(2000);
    expect(FakeSocket.instances).toHaveLength(1);
  });

  it("keeps the live state over an older list while the socket is up", async () => {
    let list = [view("c1", "staging")];
    serve({ "GET /api/remote/connections": () => json(list) });
    const socket = await started();
    await vi.waitFor(() => expect(state().loaded).toBe(true));
    socket.emit(snapshot({ states: [{ id: "c1", state: CONNECTED }], probes: [{ id: "c1", probe: PROBE }] }));

    // The list was read before the last event; a new server comes with its own.
    list = [view("c1", "staging"), view("c2", "box", { kind: "connecting" })];
    await state().refresh();

    expect(state().connections.map((c) => [c.id, c.state.kind, c.probe !== null])).toEqual([
      ["c1", "connected", true],
      ["c2", "connecting", false],
    ]);
  });

  it("stops on sign-out, and the next init starts over with a socket of its own", async () => {
    vi.useFakeTimers();
    const fetchMock = serve({ "GET /api/remote/connections": () => json([view("c1", "staging")]) });
    const first = await started();
    await vi.waitFor(() => expect(state().loaded).toBe(true));
    first.emit(snapshot({ states: [{ id: "c1", state: CONNECTED }], prompts: [prompt("p1")] }));
    state().focusPrompt("p1");

    state().stop();

    expect(first.readyState).toBe(FakeSocket.CLOSED);
    expect(state()).toMatchObject({ connections: [], states: {}, probes: {}, prompts: [], focusedPromptId: null, loaded: false });
    await vi.advanceTimersByTimeAsync(5000);
    expect(FakeSocket.instances).toHaveLength(1);

    state().init();
    await vi.waitFor(() => expect(FakeSocket.instances).toHaveLength(2));
    await vi.waitFor(() => expect(state().loaded).toBe(true));
    expect(callsTo(fetchMock, "GET /api/remote/connections")).toHaveLength(2);

    // The signed-out account's socket no longer counts.
    first.emit(snapshot({ prompts: [prompt("p9")] }));
    first.emit({ type: "prompt", prompt: prompt("p8") });
    expect(state().prompts).toEqual([]);
    expect(state().connections[0]?.state).toEqual({ kind: "disconnected" });
  });

  it("reads the list again when the socket names a server it doesn't have", async () => {
    let listWorks = false;
    serve({
      "GET /api/remote/connections": () => (listWorks ? json([view("c1", "staging")]) : new Response("db error", { status: 500 })),
    });
    const socket = await started();
    await new Promise((done) => setTimeout(done, 0));
    expect(state().loaded).toBe(false);

    listWorks = true;
    socket.emit(snapshot({ states: [{ id: "c1", state: CONNECTED }] }));

    await vi.waitFor(() => expect(state().loaded).toBe(true));
    expect(state().connections.map((c) => [c.name, c.state.kind])).toEqual([["staging", "connected"]]);
  });

  it("takes a saved server's own state and probe, and forgets a removed one", async () => {
    serve({ "GET /api/remote/connections": () => json([view("c2", "box")]) });
    const socket = await started();
    await vi.waitFor(() => expect(state().loaded).toBe(true));
    socket.emit(snapshot({ states: [{ id: "c2", state: CONNECTED }], probes: [{ id: "c2", probe: PROBE }] }));

    // An edit that changed the destination: the old server's probe is gone.
    state().upsert(view("c2", "box", { kind: "disconnected" }, null));
    state().upsert(view("c1", "Alpha"));
    expect(state().connections.map((c) => [c.name, c.state.kind, c.probe])).toEqual([
      ["Alpha", "disconnected", null],
      ["box", "disconnected", null],
    ]);
    expect(state().probes).toEqual({});

    state().remove("c2");
    expect(state().connections.map((c) => c.id)).toEqual(["c1"]);
    expect(state().states.c2).toBeUndefined();
  });

  it("shows a probe from the dialog's Test on a saved server until it has one of its own", async () => {
    serve({ "GET /api/remote/connections": () => json([view("c1", "staging")]) });
    const socket = await started();
    await vi.waitFor(() => expect(state().loaded).toBe(true));
    const probeOf = () => state().connections.find((c) => c.id === "c1")?.probe;

    state().upsert(view("c1", "staging"));
    state().seedProbe("c1", PROBE);
    expect(probeOf()).toEqual(PROBE);
    // Neither a read of the list nor a snapshot without a probe of its own drops it.
    await state().refresh();
    socket.emit(snapshot({ states: [{ id: "c1", state: CONNECTED }] }));
    expect(probeOf()).toEqual(PROBE);

    // Its own probe replaces it.
    const own = { ...PROBE, os: "Linux Ubuntu 26.04 LTS" };
    socket.emit({ type: "probe", id: "c1", probe: own });
    expect(probeOf()).toEqual(own);

    // Saved again (a new destination, say), it starts with no probe.
    state().seedProbe("c1", PROBE);
    state().upsert(view("c1", "staging", { kind: "disconnected" }, null));
    expect(probeOf()).toBeNull();
    state().seedProbe("c1", PROBE);
    state().remove("c1");
    state().upsert(view("c1", "staging"));
    expect(probeOf()).toBeNull();
  });
});
