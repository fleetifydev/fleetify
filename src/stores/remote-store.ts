/**
 * The user's saved servers as the renderer sees them, for Settings →
 * Remote, the source picker and the prompt dialog.
 *
 * `init` (App calls it once the signed-in shell shows) reads the list and
 * opens `/ws/remote`, which keeps it current: a snapshot on open, and again
 * whenever the socket fell behind, then each server's state and probe
 * changes and ssh's questions to the user. `answerPrompt` sends the user's
 * answer back on the socket; answers are never kept here. The socket is
 * opened again 2 s after it closes or fails to open. `init` also imports the
 * old Remote tab's hosts from localStorage, once. `stop` (on sign-out)
 * closes the socket and forgets everything: the backend fixes the socket's
 * user when it opens, so the next account needs a socket of its own.
 *
 * The views in `connections` carry the live state and probe: consumers read
 * them alone. `states` and `probes` hold what the socket last said, by id.
 * A server saved right after a successful "Test connection" shows what the
 * test found (`seedProbe`) until it has a probe of its own: saving doesn't
 * connect, so it has none yet.
 */
import { create } from "zustand";
import { serverNameFor } from "@/lib/tool-names";
import {
  getAttachments,
  importLegacyHosts,
  listConnections,
  openRemoteSocket,
  putAttachments,
  type AttachmentInput,
  type AttachmentView,
  type ConnState,
  type ProbeResult,
  type PromptRequest,
  type RemoteConnectionView,
  type RemoteFrame,
} from "@/lib/remote-api";

/** How long after the socket closes, or fails to open, it is tried again. */
const RECONNECT_MS = 2000;
/** The old Remote tab's hosts, and the ssh config hosts it hid. */
const LEGACY_HOSTS_KEY = "fleet:ssh-hosts";
const LEGACY_HIDDEN_KEY = "fleet:ssh-hosts-hidden";

export interface RemoteStore {
  connections: RemoteConnectionView[];
  states: Record<string, ConnState>;
  probes: Record<string, ProbeResult>;
  /** What the dialog's Test found, by server id: shown while the server
   *  has no probe of its own. */
  seeds: Record<string, ProbeResult>;
  /** ssh's questions waiting for the user, oldest first. */
  prompts: PromptRequest[];
  /** The prompt the user asked to see (a background one, from "Open"). */
  focusedPromptId: string | null;
  /** The list has been read. */
  loaded: boolean;
  /** Each session's attached servers, by session id, as the backend last
   *  said: the Servers chip and the tool cards read them. */
  attachments: Record<string, AttachmentView[]>;
  /** Reads session `sessionId`'s attached servers again. Rejects with the
   *  backend's message. */
  loadAttachments(sessionId: string): Promise<AttachmentView[]>;
  /** Makes `items` session `sessionId`'s attached servers and keeps the
   *  backend's answer. Rejects with the backend's message. */
  saveAttachments(sessionId: string, items: AttachmentInput[]): Promise<AttachmentView[]>;
  /** Reads the list, opens the socket and imports the old hosts. Safe to
   *  call again: one socket, one list read; only a failed import is
   *  tried again. */
  init(): void;
  /** Reads the list again. Rejects with the backend's message. */
  refresh(): Promise<void>;
  /** Answers prompt `id` (null cancels) and drops it. */
  answerPrompt(id: string, answer: string | null): void;
  focusPrompt(id: string | null): void;
  /** A server as the API just returned it, saved or changed. A probe
   *  seeded for it before goes. */
  upsert(view: RemoteConnectionView): void;
  /** Shows `probe`, from a Test of server `id`'s destination, until the
   *  server has a probe of its own. */
  seedProbe(id: string, probe: ProbeResult): void;
  /** A server that was removed. */
  remove(id: string): void;
  /** Closes the socket and forgets everything, so that `init` starts over
   *  for whoever signs in next. */
  stop(): void;
}

type Data = Pick<
  RemoteStore,
  "connections" | "states" | "probes" | "seeds" | "prompts" | "focusedPromptId" | "loaded" | "attachments"
>;

const EMPTY: Data = {
  connections: [],
  states: {},
  probes: {},
  seeds: {},
  prompts: [],
  focusedPromptId: null,
  loaded: false,
  attachments: {},
};

// The one socket, and what it has said. Module state: the store is global.
let started = false;
let socket: WebSocket | null = null;
let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
/** A snapshot came on the open socket: its states are the newest known. */
let live = false;
/** Counts list reads: only the latest one's answer is applied. */
let reads = 0;
let importing = false;
/** Bumped by `stop`, so nothing from before it lands after it. */
let epoch = 0;
/** Counts each session's attachment reads and saves: only the latest
 *  one's answer is kept. */
const attachmentCalls: Record<string, number> = {};

/** `view` with what the socket said about it. A server the socket hasn't
 *  reported keeps its own state and probe. One with no probe shows its
 *  seeded one, if any. */
function withLive(
  view: RemoteConnectionView,
  states: Record<string, ConnState>,
  probes: Record<string, ProbeResult>,
  seeds: Record<string, ProbeResult>,
): RemoteConnectionView {
  const reported = Object.hasOwn(states, view.id);
  const state = reported ? states[view.id]! : view.state;
  const own = Object.hasOwn(probes, view.id) ? probes[view.id]! : reported ? null : view.probe;
  const probe = own ?? seeds[view.id] ?? null;
  return state === view.state && probe === view.probe ? view : { ...view, state, probe };
}

/** By name, ignoring case, as the backend lists them. */
function byName(views: RemoteConnectionView[]): RemoteConnectionView[] {
  const key = (v: RemoteConnectionView) => v.name.toLowerCase();
  return [...views].sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0));
}

/** Makes `view`'s state and probe the known ones. */
function record(view: RemoteConnectionView, states: Record<string, ConnState>, probes: Record<string, ProbeResult>) {
  states[view.id] = view.state;
  if (view.probe) probes[view.id] = view.probe;
  else delete probes[view.id];
}

export const useRemoteStore = create<RemoteStore>((set, get) => {
  /** Keeps `call`'s answer as session `sessionId`'s attached servers, unless
   *  a later call for the session, or a `stop`, came since. */
  const keepAttachments = async (sessionId: string, call: Promise<AttachmentView[]>) => {
    const n = (attachmentCalls[sessionId] = (attachmentCalls[sessionId] ?? 0) + 1);
    const at = epoch;
    const views = await call;
    if (at === epoch && attachmentCalls[sessionId] === n) {
      set((s) => ({ attachments: { ...s.attachments, [sessionId]: views } }));
    }
    return views;
  };

  /** The list again, where nothing waits on the outcome. */
  const refreshQuietly = () => {
    get().refresh().catch(() => {});
  };

  const apply = (frame: RemoteFrame) => {
    switch (frame.type) {
      case "snapshot": {
        live = true;
        const states = Object.fromEntries((frame.states ?? []).map((s) => [s.id, s.state]));
        const probes = Object.fromEntries((frame.probes ?? []).map((p) => [p.id, p.probe]));
        const prompts = frame.prompts ?? [];
        set((s) => ({
          states,
          probes,
          prompts,
          focusedPromptId: prompts.some((p) => p.id === s.focusedPromptId) ? s.focusedPromptId : null,
          connections: s.connections.map((v) => withLive(v, states, probes, s.seeds)),
        }));
        // A server the list doesn't have, or no list yet: read it again.
        const { loaded, connections } = get();
        if (!loaded || Object.keys(states).some((id) => !connections.some((c) => c.id === id))) {
          refreshQuietly();
        }
        return;
      }
      case "state":
      case "probe":
        set((s) => {
          const states = frame.type === "state" ? { ...s.states, [frame.id]: frame.state } : s.states;
          const probes = frame.type === "probe" ? { ...s.probes, [frame.id]: frame.probe } : s.probes;
          return {
            states,
            probes,
            connections: s.connections.map((v) => (v.id === frame.id ? withLive(v, states, probes, s.seeds) : v)),
          };
        });
        return;
      case "prompt":
        set((s) => (s.prompts.some((p) => p.id === frame.prompt.id) ? s : { prompts: [...s.prompts, frame.prompt] }));
        return;
      case "prompt_closed":
        // Usually gone already: answering drops it.
        set((s) => (s.prompts.some((p) => p.id === frame.id) || s.focusedPromptId === frame.id
          ? {
              prompts: s.prompts.filter((p) => p.id !== frame.id),
              focusedPromptId: s.focusedPromptId === frame.id ? null : s.focusedPromptId,
            }
          : s));
        return;
      // "error": the backend refused the token and closes the socket; the
      // reconnect asks for a token again.
    }
  };

  const scheduleReconnect = (at: number) => {
    if (at !== epoch || reconnectTimer !== null) return;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      openSocket(at);
    }, RECONNECT_MS);
  };

  const openSocket = (at: number) => {
    openRemoteSocket().then(
      (ws) => {
        if (at !== epoch) {
          ws.close();
          return;
        }
        socket = ws;
        ws.onmessage = (ev: MessageEvent) => {
          if (socket !== ws || typeof ev.data !== "string") return;
          let frame: RemoteFrame;
          try {
            frame = JSON.parse(ev.data) as RemoteFrame;
          } catch {
            return;
          }
          apply(frame);
        };
        ws.onclose = () => {
          if (socket !== ws) return;
          socket = null;
          live = false;
          scheduleReconnect(at);
        };
      },
      // No sign-in token yet, most likely.
      () => scheduleReconnect(at),
    );
  };

  /** The old Remote tab's hosts, sent to the backend; removed only once it
   *  has them, so a failed import is tried again on the next `init`. */
  const importLegacy = () => {
    if (importing) return;
    let hosts: unknown;
    try {
      const raw = localStorage.getItem(LEGACY_HOSTS_KEY);
      hosts = raw === null ? null : JSON.parse(raw);
    } catch {
      return;
    }
    if (!Array.isArray(hosts) || hosts.length === 0) return;
    importing = true;
    const at = epoch;
    importLegacyHosts(hosts)
      .then(
        ({ imported }) => {
          try {
            localStorage.removeItem(LEGACY_HOSTS_KEY);
            localStorage.removeItem(LEGACY_HIDDEN_KEY);
          } catch { /* the backend skips hosts it already has */ }
          if (imported > 0 && at === epoch) refreshQuietly();
        },
        () => { /* kept for the next init */ },
      )
      .finally(() => {
        if (at === epoch) importing = false;
      });
  };

  return {
    ...EMPTY,

    init() {
      importLegacy();
      if (started) return;
      started = true;
      refreshQuietly();
      openSocket(epoch);
    },

    async refresh() {
      const read = ++reads;
      const list = await listConnections();
      if (read !== reads) return;
      set((s) => {
        const states = { ...s.states };
        const probes = { ...s.probes };
        for (const view of list) {
          // While the socket is up, what it said is newer than the list.
          if (!(live && Object.hasOwn(states, view.id))) record(view, states, probes);
        }
        return { states, probes, loaded: true, connections: list.map((v) => withLive(v, states, probes, s.seeds)) };
      });
    },

    answerPrompt(id, answer) {
      if (socket?.readyState === WebSocket.OPEN) {
        socket.send(JSON.stringify({ type: "prompt_answer", id, answer }));
      }
      // Gone either way: a prompt still waiting comes back with the
      // snapshot when the socket opens again.
      set((s) => ({
        prompts: s.prompts.filter((p) => p.id !== id),
        focusedPromptId: s.focusedPromptId === id ? null : s.focusedPromptId,
      }));
    },

    focusPrompt(id) {
      set({ focusedPromptId: id });
    },

    loadAttachments(sessionId) {
      return keepAttachments(sessionId, getAttachments(sessionId));
    },

    saveAttachments(sessionId, items) {
      return keepAttachments(sessionId, putAttachments(sessionId, items));
    },

    upsert(view) {
      set((s) => {
        // The API's answer to the user's change is the newest: an edit to
        // the destination drops the old server's probe, with no event.
        const states = { ...s.states };
        const probes = { ...s.probes };
        const seeds = { ...s.seeds };
        record(view, states, probes);
        delete seeds[view.id];
        return { states, probes, seeds, connections: byName([...s.connections.filter((c) => c.id !== view.id), view]) };
      });
    },

    seedProbe(id, probe) {
      set((s) => {
        const seeds = { ...s.seeds, [id]: probe };
        return {
          seeds,
          connections: s.connections.map((v) => (v.id === id ? withLive(v, s.states, s.probes, seeds) : v)),
        };
      });
    },

    remove(id) {
      set((s) => {
        const states = { ...s.states };
        const probes = { ...s.probes };
        const seeds = { ...s.seeds };
        delete states[id];
        delete probes[id];
        delete seeds[id];
        return { states, probes, seeds, connections: s.connections.filter((c) => c.id !== id) };
      });
    },

    stop() {
      epoch += 1;
      reads += 1;
      started = false;
      live = false;
      importing = false;
      if (reconnectTimer !== null) clearTimeout(reconnectTimer);
      reconnectTimer = null;
      const ws = socket;
      socket = null;
      ws?.close();
      set(EMPTY);
    },
  };
});

/** Names an attached server's slug: by session `sessionId`'s servers first,
 *  then any session's, else the slug itself. For tool cards and permission
 *  cards, which carry only the tool's name. */
export function useServerNames(sessionId?: string | null): (slug: string) => string {
  const attachments = useRemoteStore((s) => s.attachments);
  return (slug) => serverNameFor(attachments, slug, sessionId);
}
