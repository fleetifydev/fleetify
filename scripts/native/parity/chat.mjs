// The chat: the real WebSocket client and chat store, driven by scripts of
// frames, clicks and lost connections on a clock of their own.
//
// A script is a list of steps, each `{ at, ... }` with the milliseconds since
// the script began and one of:
//
//   frame       a frame from the backend
//   socket      true: the socket the client opened is up; false: it closed
//   rows        the answer to the oldest request for messages, if there is one:
//               null for a failure
//   show        a session a window opens
//   send, quiet { session, text, images?, fleet_turn? }: a message, with and
//               without a bubble of its own
//   stop        a session
//   answer      { session, id, approved, always, message? }
//   questions   { session, id, answers }, null for skipped
//   enhance     { session, draft }
//   signed_in   { provider, account }
//   clear_done, select   the subagents' list
//   wait        nothing: the time goes on
//
// A step with `blink` isn't looked at: the React UI takes a moment longer there.
//
// What a step made of each session goes into its `is`, but only the parts that
// differ from the step before, and the commands it wrote into `wrote`. A part
// that is a list is `{ from, items }`, the items it has from that place on.
// IDs the client made up are numbered as they appear: `~1` for a message or a
// tool step, `@1` for a command. A script names a command's ID the same way, and
// `@last` is the last one.

import { chatScripts } from "./chat-scripts.mjs";

/** When every script begins. */
const START = Date.UTC(2026, 11, 20, 12);
/** A frame of the screen, within which the client gathers what is written. */
const FRAME = 16;

export const crate = "fleetify-viewmodel";

export async function record(renderer, scripts = chatScripts()) {
  const { useChatStore } = await renderer.load("stores/chat-store.ts");
  const { useAppStore } = await renderer.load("stores/app-store.ts");
  const { useRemoteStore } = await renderer.load("stores/remote-store.ts");
  const { useCliLoginStore, loginKey } = await renderer.load("stores/cli-login-store.ts");
  const { WSManager } = await renderer.load("services/ws-manager.ts");
  const { lastSends } = await renderer.load("services/ws/support.ts");
  const { fetchMessages } = await renderer.load("lib/api/sessions.ts");
  const { parseStoredMessages } = await renderer.load("lib/session-messages.ts");
  const { agentDetail, firstAsk } = await renderer.load("components/layout/agent-detail.ts");
  // Imported by the client on first use: here before the clock is replaced.
  await renderer.load("lib/posthog.ts");

  const stores = { useChatStore, useAppStore, useRemoteStore, useCliLoginStore };
  const first = Object.entries(stores).map(([, store]) => [store, store.getState()]);

  // A client listens for sign-ins as long as the app runs. Here each script
  // has its own client, so the one before must stop.
  const listening = [];
  const subscribe = useCliLoginStore.subscribe;
  useCliLoginStore.subscribe = heard => { const stop = subscribe(heard); listening.push(stop); return stop; };

  const run = async script => {
    for (const [store, state] of first) store.setState(state, true);
    lastSends.clear();
    const world = virtualWorld();
    try {
      useAppStore.setState({ sessions: script.sessions.map(s => ({ status: "idle", ...s })) });
      useRemoteStore.setState({ attachments: script.servers ?? {} });
      const manager = new WSManager();
      const ids = numbering(world);
      const enhanced = [];
      let known = {};
      const steps = [];
      for (const step of script.steps) {
        await world.until(START + step.at);
        await act(ids.named(step), { manager, world, enhanced }).catch(error => {
          throw new Error(`"${script.name}", at ${step.at} ms: ${error.message}`, { cause: error });
        });
        await world.until(START + step.at + FRAME);
        const now = step.blink ? known : look(script, enhanced, world);
        const { is, wrote } = ids.numbered({ is: differs(known, now), wrote: world.wrote() });
        known = now;
        steps.push({ ...step, ...(Object.keys(is).length && { is }), ...(wrote.length && { wrote }) });
      }
      return { name: script.name, sessions: script.sessions, servers: script.servers ?? {}, steps };
    } finally {
      for (const stop of listening.splice(0)) stop();
      world.end();
    }
  };

  const act = async (step, { manager, world, enhanced }) => {
    const chat = useChatStore.getState();
    const files = images => images?.map(i => ({ mimeType: i.media_type, data: i.data, preview: i.preview, name: i.name }));
    if (step.frame) world.receive(step.frame);
    else if (step.socket !== undefined) world.socket(step.socket);
    else if (step.rows !== undefined) world.answer(step.rows);
    else if (step.show) {
      // What the chat view does as it opens, in short.
      const id = step.show;
      useAppStore.setState({ activeSessionId: id });
      chat.ensureSession(id);
      if (!chat.sessions[id]?.isStreaming) {
        void fetchMessages(id, { limit: 50 }).then(rows => rows.length && useChatStore.getState().setMessages(id, parseStoredMessages(rows))).catch(() => {});
      }
      void manager.ensureConnected(id);
    }
    else if (step.send) {
      // What the message box does first: a finished compaction's note goes.
      const { session, text } = step.send;
      const pill = chat.sessions[session]?.compactionPill;
      if (pill && (text.startsWith("[fleet:compaction]") || pill.state !== "running")) chat.clearCompactionPill(session);
      void manager.send(step.send.session, step.send.text, files(step.send.images)).catch(() => {});
    }
    else if (step.quiet) void manager.sendInternal(step.quiet.session, step.quiet.text, files(step.quiet.images), { fleetTurn: step.quiet.fleet_turn }).catch(() => {});
    else if (step.stop) void manager.abort(step.stop);
    else if (step.answer) {
      const { session, id, approved, always, message } = step.answer;
      void manager.sendPermissionResponse(session, id, approved, always, message);
    }
    else if (step.questions) {
      const { session, id, answers } = step.questions;
      void manager.sendAskQuestionResponse(session, id, answers !== null, answers ?? []);
    }
    else if (step.enhance) {
      const { session, draft } = step.enhance;
      void manager.enhance(session, draft).then(ok => enhanced.push({ session, ok }), e => enhanced.push({ session, failed: e.message }));
    }
    else if (step.signed_in) {
      const { provider, account } = step.signed_in;
      const key = loginKey(provider, account);
      useCliLoginStore.setState({ logins: { [key]: { key, provider, phase: "success" } } });
    }
    else if (step.clear_done) chat.clearFinishedSubagents(step.clear_done);
    else if (step.select) chat.setSelectedSubagentTask(step.select.session, step.select.id);
    await world.settle();
  };

  /** What there is to see, by session. */
  const look = (script, enhanced, world) => {
    const chat = useChatStore.getState();
    const seen = {};
    for (const { id } of script.sessions) {
      const s = chat.getSession(id);
      const pill = s.compactionPill;
      seen[id] = clean({
        messages: s.messages.map(message),
        turn: { running: s.isStreaming, ready: s.sdkReady, since: s.streamStartTime },
        answer: s.contentSoFar,
        thinking: s.streamingThinking,
        calls: Object.entries(s.activeToolCalls),
        steps: s.processLog,
        // Both are allowed unless the backend says no.
        permission: s.permissionRequest && { ...s.permissionRequest, can_always_allow: s.permissionRequest.can_always_allow !== false },
        questions: s.askQuestion && { ...s.askQuestion, questions: s.askQuestion.questions.map(q => ({ ...q, allowOther: q.allowOther !== false })) },
        subagents: Object.values(s.subagentTasks).map(t => ({ ...t, activeToolCalls: Object.entries(t.activeToolCalls) })),
        subagent: s.selectedSubagentTaskId,
        compaction: pill,
        container: s.containerSetup,
        models: chat.dynamicModels[id],
        commands: chat.dynamicCommands[id] ?? [],
        draft: draft(chat.restoreDrafts[id]),
        status: useAppStore.getState().sessions.find(session => session.id === id)?.status,
        glance: glance(s),
      });
    }
    // Stamped as the text is drawn, up to a frame after it came.
    const drawn = at => at - (at - START) % 100;
    // The Rust side of this check leaves the phase and who woke the agent out.
    const dispatches = Object.entries(chat.dispatchPreviews).map(([id, { phase: _, autoWoken: __, ...d }]) => [id, { ...d, startedAt: drawn(d.startedAt), updatedAt: drawn(d.updatedAt) }]);
    seen[""] = clean({ asks: world.asks(), dispatches, enhanced: [...enhanced] });
    return seen;
  };

  const glance = s => ({ detail: agentDetail(s), first_ask: firstAsk(s) });

  const cases = [];
  for (const script of scripts) cases.push(await run(script));
  for (const [store, state] of first) store.setState(state, true);
  return { chat: cases };
}

const message = ({ id, role, content, model, cost_usd, usage, duration_ms, timestamp }) =>
  ({ id, role, content, model, cost_usd, usage, duration_ms, timestamp });

const draft = d => d && ({
  text: d.text,
  images: (d.attachments ?? []).map(a => ({ media_type: a.mimeType, data: a.data, preview: a.preview, name: a.name })),
});

/** Without what is null, undefined or false: all mean that it isn't there. */
function clean(value) {
  if (Array.isArray(value)) return value.map(clean);
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(Object.entries(value)
    .filter(([, v]) => v !== null && v !== undefined && v !== false)
    .map(([k, v]) => [k, clean(v)]));
}

/** The parts of each session that differ from `had`. */
function differs(had, now) {
  const all = {};
  for (const [id, parts] of Object.entries(now)) {
    const old = had[id] ?? {};
    const names = new Set([...Object.keys(old), ...Object.keys(parts)]);
    const changed = [...names].sort().filter(k => JSON.stringify(old[k]) !== JSON.stringify(parts[k]));
    if (changed.length) all[id] = Object.fromEntries(changed.map(k => [k, change(old[k], parts[k])]));
  }
  return all;
}

function change(old, now) {
  if (!Array.isArray(now)) return now ?? null;
  const same = now.findIndex((item, at) => JSON.stringify(item) !== JSON.stringify(old?.[at]));
  const from = same >= 0 ? same : now.length;
  return { from, items: now.slice(from) };
}

/** Numbers the IDs the client makes up, and finds them again. */
function numbering(world) {
  const given = new Map();
  let messages = 0;
  const number = made => {
    if (!given.has(made)) {
      const command = world.commands.indexOf(made);
      given.set(made, command >= 0 ? `@${command + 1}` : `~${++messages}`);
    }
    return given.get(made);
  };
  const strings = (value, change) => {
    if (typeof value === "string") return change(value);
    if (Array.isArray(value)) return value.map(v => strings(v, change));
    if (value === null || typeof value !== "object") return value;
    // In one order on both sides, so the numbers are the same.
    return Object.fromEntries(Object.keys(value).sort().map(k => [k, strings(value[k], change)]));
  };
  return {
    // Some cards are named by the time and `Math.random`.
    numbered: value => strings(value, text => text.replace(/made-\d+|(?<=^[a-z-]+-)\d{13}-i$/g, number)),
    named: step => strings(step, text => (/^@\d+$/.test(text) ? world.commands[Number(text.slice(1)) - 1] : text === "@last" ? world.commands.at(-1) : null) ?? text),
  };
}

/** A clock, a socket, a backend and made-up IDs in place of the real ones. */
function virtualWorld() {
  const real = {
    Date: globalThis.Date, setTimeout, clearTimeout, setInterval, clearInterval,
    requestAnimationFrame: globalThis.requestAnimationFrame, cancelAnimationFrame: globalThis.cancelAnimationFrame,
    fetch: globalThis.fetch, WebSocket: globalThis.WebSocket, fleetify: globalThis.fleetify, random: Math.random,
  };
  const uuid = Object.getOwnPropertyDescriptor(globalThis.crypto, "randomUUID");
  let now = START;
  let nextTimer = 1;
  const timers = new Map();
  const settle = async () => { for (let i = 0; i < 12; i++) await new Promise(done => setImmediate(done)); };

  class VirtualDate extends real.Date {
    constructor(...args) { if (args.length) super(...args); else super(now); }
    static now() { return now; }
  }
  const timer = (run, after, every) => { const id = nextTimer++; timers.set(id, { run, at: now + Math.max(after ?? 0, 0), every }); return id; };
  globalThis.Date = VirtualDate;
  globalThis.setTimeout = (run, after, ...args) => timer(() => run(...args), after);
  globalThis.setInterval = (run, every, ...args) => timer(() => run(...args), every, every);
  globalThis.requestAnimationFrame = run => timer(() => run(now), FRAME);
  globalThis.clearTimeout = globalThis.clearInterval = globalThis.cancelAnimationFrame = id => void timers.delete(id);
  Math.random = () => 0.5;

  let made = 0;
  globalThis.crypto.randomUUID = () => `made-${++made}`;

  const sockets = [];
  const commands = [];
  let written = [];
  class VirtualSocket {
    static CONNECTING = 0; static OPEN = 1; static CLOSING = 2; static CLOSED = 3;
    readyState = 0;
    constructor() { sockets.push(this); }
    close() { this.readyState = 3; }
    send(text) {
      const { type, command_id, expires_at, ...rest } = JSON.parse(text);
      // How it follows sessions is the connection's, and a command written
      // again is the same one.
      if (!command_id || commands.includes(command_id)) return;
      commands.push(command_id);
      written.push({ type, ttl: expires_at - now, ...rest });
    }
  }
  globalThis.WebSocket = VirtualSocket;
  globalThis.fleetify = { getAccessToken: async () => ({ token: "t" }), getApiToken: async () => "t" };

  const requests = [];
  globalThis.fetch = url => new Promise((resolve, reject) => {
    if (!/\/sessions\/[^/]+\/messages/.test(String(url))) { reject(new TypeError("no network")); return; }
    requests.push({ resolve, reject });
  });

  return {
    commands,
    asks: () => requests.length,
    settle,
    wrote: () => written.splice(0),
    async until(at) {
      await settle();
      for (;;) {
        const due = [...timers].filter(([, t]) => t.at <= at).sort(([a, s], [b, t]) => s.at - t.at || a - b)[0];
        if (!due) break;
        const [id, t] = due;
        now = Math.max(now, t.at);
        if (t.every) t.at = now + t.every; else timers.delete(id);
        t.run();
        await settle();
      }
      now = at;
    },
    socket(open) {
      const socket = sockets.at(-1);
      if (!socket) throw new Error("the client opened no socket");
      if (open) {
        if (socket.readyState !== 0) throw new Error("the client opened no new socket");
        socket.readyState = 1;
        socket.onopen?.({});
      } else {
        socket.readyState = 3;
        socket.onclose?.({});
      }
    },
    receive(frame) {
      const socket = sockets.at(-1);
      if (socket?.readyState !== 1) throw new Error("no socket is open");
      socket.onmessage?.({ data: JSON.stringify(frame) });
    },
    answer(rows) {
      const request = requests.shift();
      if (!request) return;
      if (rows === null) request.reject(new TypeError("no network"));
      else request.resolve(new Response(JSON.stringify(rows), { status: 200, headers: { "content-type": "application/json" } }));
    },
    end() {
      Object.assign(globalThis, {
        Date: real.Date, setTimeout: real.setTimeout, clearTimeout: real.clearTimeout, setInterval: real.setInterval, clearInterval: real.clearInterval,
        requestAnimationFrame: real.requestAnimationFrame, cancelAnimationFrame: real.cancelAnimationFrame,
        fetch: real.fetch, WebSocket: real.WebSocket, fleetify: real.fleetify,
      });
      Math.random = real.random;
      if (uuid) Object.defineProperty(globalThis.crypto, "randomUUID", uuid); else delete globalThis.crypto.randomUUID;
    },
  };
}
