// What the chat's scripts say (see chat.mjs). The frames are the backend's,
// with every field the client reads.

import { seeded } from "./renderer.mjs";

const S = "s1";
const START = Date.UTC(2026, 11, 20, 12);
const iso = ms => new Date(START + ms).toISOString();

const SESSIONS = [
  { id: "s1", title: "Fix the login page", project_path: "/home/me/shop", claude_session_id: null },
  { id: "s2", title: "Checkout tests", project_path: "/home/me/shop/tests", claude_session_id: null },
];
const FAR = { id: "box~s9", title: "Far away", project_path: "/srv/app", claude_session_id: null };

/** Writes a script down. Time goes on by itself, a tenth of a second a step. */
function script(name, write, { sessions = SESSIONS, servers } = {}) {
  const steps = [];
  let at = 0;
  let epoch = 1;
  const add = step => { steps.push({ at, ...step }); at += 100; };
  const session = sessions[0].id;
  const frame = (type, fields = {}, id = session) => add({ frame: { type, session_id: id, ...fields } });
  const s = {
    add, frame, session,
    wait: ms => { at += ms; add({}); },
    at: () => at,
    attach: (fields = {}, id = session) => frame("init", { epoch: fields.resumed ? epoch : ++epoch, seq: 1, state: fields.turn ? "running" : "idle", resumed: false, turn: null, ...fields }, id),
    turn: (meta = {}) => ({ started_at: iso(at), seq: 1, meta }),
    socket: up => add({ socket: up }),
    rows: rows => add({ rows }),
    send: (text, more = {}) => add({ send: { session, text, ...more } }),
    text: (text, more = {}) => frame("message_delta", { delta: { type: "text", text }, ...more }),
    thinking: (text, more = {}) => frame("thinking", { text, ...more }),
    tool: (tool_id, name, input = {}, more = {}) => frame("tool_start", { tool_id, name, input, ...more }),
    toolEnd: (tool_id, output = "ok", more = {}) => frame("tool_end", { tool_id, output, is_error: false, ...more }),
    accepted: (n, more = {}) => frame("command_accepted", { command_id: `@${n}`, kind: "send", queued: false, ...more }),
    rejected: (n, reason) => frame("command_rejected", { command_id: `@${n}`, reason }),
    done: (more = {}) => frame("status", { status: "done", ...more }),
    cost: (more = {}) => frame("cost", { usage: { input_tokens: 10, output_tokens: 20 }, cost_usd: 0.25, model: "claude-opus", ...more }),
    /** The first message, with the socket and everything the backend says to it. */
    begin: (text = "Hello") => {
      s.send(text);
      s.socket(true);
      s.attach();
      s.accepted(1);
      frame("status", { status: "running" });
      frame("init", { claude_session_id: "c1", model: "claude-opus", tools_count: 12 });
    },
    /** A window on an idle session, its messages read. */
    watch: rows => {
      add({ show: session });
      s.socket(true);
      s.attach();
      s.rows(rows);
    },
  };
  write(s);
  return { name, sessions, servers, steps };
}

const row = (id, role, text, ms, more = {}) => ({
  id, session_id: S, role, content: typeof text === "string" ? JSON.stringify([{ type: "text", text }]) : JSON.stringify(text),
  model: role === "assistant" ? "claude-opus" : null, usage_json: null, cost_usd: 0, timestamp: iso(ms), ...more,
});
const talk = (from, count, before = -3_600_000) => Array.from({ length: count }, (_, i) => {
  const n = from + i;
  return row(`m${n}`, n % 2 ? "assistant" : "user", `Message ${n}`, before + n * 1000);
});

const permission = (id, more = {}) => ({
  id, digest: `digest-${id}`, tool_name: "Bash", tool_description: "Run a command", command: "npm test", input: { command: "npm test" },
  can_always_allow: true, always_key: `Bash:npm test:${id}`, ...more,
});

export function chatScripts() {
  return [...turns(), ...tools(), ...prompts(), ...sending(), ...connection(), ...fleet(), ...cards(), ...drafts(), ...elsewhere(), ...mixed(), ...rough()];
}

function turns() {
  return [
    script("a turn", s => {
      s.begin("Say hello");
      s.thinking("  Let me ");
      s.thinking("think.  ");
      s.text("Hel");
      s.text("lo!");
      s.tool("t1", "Read", { file_path: "/a/b.ts" });
      s.toolEnd("t1", "contents");
      s.text("Done.");
      s.cost();
      s.done();
      s.send("And again");
      s.text("Again.");
      s.done();
      s.cost({ cost_usd: 0.5 });
      s.cost({ cost_usd: 0, usage: null });
    }),
    script("thinking alone", s => {
      s.begin();
      s.thinking("Only this");
      s.done();
      s.send("More");
      s.thinking(" \n ");
      s.done();
      s.cost();
    }),
    script("pages", s => {
      s.begin();
      s.text("As they say.");
      s.frame("citation", { url: "https://a.example", title: "A", snippet: null });
      s.frame("citation", { url: "" });
      s.frame("citation", { url: "https://c.example" });
      s.frame("search_result", { url: "https://b.example", title: "B", snippet: "b", date: "2026-01-01" });
      s.frame("search_result", { url: "https://d.example", title: "" });
      s.done();
      s.done();
    }),
    script("turns that go on", s => {
      s.begin();
      s.text("[[READ_AGENT:s2]]");
      s.cost({ continues: true });
      s.done({ continues: true });
      s.frame("agent_context_injected", { session_ids: ["s2"], continues: true });
      s.text("I have read it.");
      s.done();
    }),
    script("histories nobody announced", s => {
      s.begin();
      s.thinking("Hm.");
      s.text("Let me look.");
      s.frame("agent_context_injected", { session_ids: ["s2", "s3"], continues: true });
      s.frame("agent_context_injected", { session_ids: ["s2"], continues: false });
      s.text("Read.");
      s.cost();
    }),
    script("errors", s => {
      s.begin();
      s.text("I was about to");
      s.frame("error", { error: "The agent stopped" });
      s.send("Again");
      s.frame("error", { error: "Task failed twice" });
    }),
    script("a token that ran out", s => {
      s.begin();
      s.text("I was about to");
      s.frame("error", { error: "Unauthorized: token expired" });
    }),
    script("a session the backend doesn't have", s => {
      s.begin();
      s.text("Hm");
      s.frame("error", { error: "Session forbidden or not found" });
      s.wait(500);
      s.send("Hello?");
      s.attach();
    }),
    script("stopped", s => {
      s.begin();
      s.text("One, two");
      s.add({ stop: S });
      s.frame("command_accepted", { command_id: "@2", kind: "interrupt" });
      s.done();
      s.send("Go on");
      s.text("three");
      s.frame("runtime_state", { state: "stopped" });
      s.frame("runtime_state", { state: "idle" });
      s.add({ stop: S });
    }),
    script("models and commands", s => {
      s.watch([]);
      s.frame("available_models_update", { models: [{ id: "a", label: "A" }, { id: "b", label: "B" }], current_model: "b" });
      s.frame("slash_commands_update", { commands: [{ name: "init", description: "Set up" }] });
      s.frame("available_models_update", { models: [{ id: "a", label: "A" }], current_model: "a" });
    }),
  ];
}

function tools() {
  const start = (task_id, more = {}) => ({ task_id, tool_use_id: null, description: "Look around", task_type: "Explore", kind: "local_agent", ...more });
  return [
    script("tools", s => {
      s.begin();
      s.text("First I look.");
      s.thinking("Where?");
      s.tool("t1", "Bash", { command: "ls" }, { tool_kind: "execute" });
      s.frame("tool_update", { tool_id: "t1", input: { description: "List", timeout: 5 } });
      s.frame("tool_update", { tool_id: "nobody", input: { a: 1 } });
      s.tool("t2", "Grep");
      s.toolEnd("t2", "no such file", { is_error: true });
      s.toolEnd("t1", "a\nb");
      s.toolEnd("t9", "from nowhere");
      s.text("There.");
      s.done();
    }),
    script("subagents", s => {
      s.begin();
      s.tool("t1", "Task", { description: "Look around" });
      s.frame("subagent_start", start("a1", { tool_use_id: "t1" }));
      s.frame("subagent_start", start("a1", { description: "Twice" }));
      s.frame("subagent_start", start("a2", { tool_use_id: "t1" }));
      s.frame("subagent_start", start("a3", { description: null, task_type: null, kind: null }));
      const by = { parent_task_id: "a1" };
      s.thinking("I am small", by);
      s.text("Looking", by);
      s.text(" further", by);
      s.tool("u1", "Read", { file_path: "/x" }, by);
      s.frame("tool_update", { tool_id: "u1", input: { limit: 5 }, ...by });
      s.frame("tool_update", { tool_id: "u7", input: { q: 1 }, ...by });
      s.toolEnd("u1", "x", by);
      s.tool("u2", "Read", {}, { parent_task_id: "a9" });
      s.frame("subagent_progress", { task_id: "a1", total_tokens: 100, tool_uses: 2, duration_ms: 900, last_tool_name: "Read" });
      s.frame("subagent_progress", { task_id: "a9", total_tokens: 1, tool_uses: 1, duration_ms: 1, last_tool_name: null });
      s.frame("subagent_end", { task_id: "a1", status: "completed", summary: "Found it", total_tokens: 150, tool_uses: 3, duration_ms: 1000 });
      s.frame("subagent_end", { task_id: "a1", status: "failed", summary: null });
      s.frame("subagent_end", { task_id: "a3", status: "stopped", summary: null });
      s.toolEnd("t1", "Found it");
      s.add({ select: { session: S, id: "a3" } });
      s.done();
      s.add({ clear_done: S });
    }),
    script("what is left running", s => {
      s.begin();
      s.frame("subagent_start", start("b1", { description: "npm run dev", kind: "local_bash", task_type: null }));
      s.frame("subagent_start", start("a1"));
      s.frame("subagent_progress", { task_id: "a1", total_tokens: 7, tool_uses: 1, duration_ms: 90_000, last_tool_name: null });
      s.text("Both run.");
      s.done();
      s.add({ clear_done: S });
    }),
  ];
}

function prompts() {
  const own = (id, tool_name, input, more = {}) => ({ id, digest: `d-${id}`, tool_name, input, ...more });
  const servers = { s1: [{ slug: "web", connection_id: "c1", name: "Web server", policy: "ask" }], s2: [{ slug: "db", connection_id: "c2", name: "Database", policy: "auto" }] };
  return [
    script("prompts one after another", s => {
      s.begin();
      s.frame("tool_permission_request", permission("p1"));
      s.frame("tool_permission_request", permission("p2", { can_always_allow: false, always_key: null, server: { connection_id: "c1", name: "Web", policy: "ask" } }));
      s.frame("tool_permission_request", permission("p3", { tool_description: null, can_always_allow: null }));
      s.frame("tool_permission_request", permission("p2", { command: "npm run lint" }));
      s.frame("tool_permission_request", permission("p1", { command: "npm test -- -u" }));
      s.add({ answer: { session: S, id: "p1", approved: true, always: true } });
      s.add({ answer: { session: S, id: "p2", approved: false, always: false, message: "no" } });
      s.frame("prompt_resolved", { id: "p3", cancelled: false });
      s.text("Thanks.");
      s.done();
    }),
    script("prompts answered elsewhere", s => {
      s.begin();
      s.frame("tool_permission_request", permission("p1"));
      s.frame("tool_permission_request", permission("p2"));
      s.frame("prompt_resolved", { id: "p2", cancelled: false });
      s.frame("prompt_resolved", { id: null });
      s.frame("prompt_resolved", { id: "p1", cancelled: true });
      s.frame("tool_permission_request", permission("p4"));
      s.frame("tool_permission_request", permission("p5"));
      s.frame("prompt_resolved", { id: "p4", cancelled: false });
      s.add({ answer: { session: S, id: "p5", approved: true, always: false } });
    }),
    script("prompts of Fleetify's own agents", s => {
      s.begin();
      const asks = [
        ["run_command", { command: "ls -la" }], ["run_command", {}], ["edit_file", { path: "/a.ts" }], ["edit_file", {}],
        ["write_file", { content: "héllo 👋", path: "/b.ts" }], ["write_file", {}], ["read_file", { path: "/c" }], ["list_dir", {}],
        ["grep", { pattern: "x" }], ["glob", null], ["server_web__run_command", { command: "uptime" }], ["server_web__read_file", { path: "/etc/hosts" }],
        ["server_db__edit_file", { path: "/q.sql" }], ["server_gone__write_file", { content: "abc", path: "/z" }], ["my_tool", { a: [1, { b: "c" }] }],
      ];
      asks.forEach(([tool, input], n) => {
        s.frame("permission_request", own(`o${n}`, tool, input));
        s.add({ answer: { session: S, id: `o${n}`, approved: n % 2 === 0, always: true } });
      });
      s.frame("permission_request", own("o99", "server_web__grep", {}, { server: { connection_id: "c7", name: "Named", policy: "auto" } }));
    }, { servers }),
    script("questions", s => {
      s.begin();
      const questions = [
        { question: "Which one?", header: "Pick", multiSelect: false, options: [{ label: "A", description: "The first" }, { label: "B" }] },
        { question: "What name?", options: [], allowOther: true, placeholder: "a name", prefill: "main" },
      ];
      s.frame("ask_user_question", { id: "q1", digest: "dq1", questions });
      s.add({ questions: { session: S, id: "q1", answers: [{ header: "Pick", question: "Which one?", selected: ["A"] }, { question: "What name?", selected: ["dev"] }] } });
      s.frame("ask_user_question", { id: "q2", questions });
      s.add({ questions: { session: S, id: "q2", answers: null } });
      s.frame("ask_user_question", { id: "q3", digest: "dq3", questions });
      s.frame("prompt_resolved", { id: "q3", cancelled: false });
    }),
    script("an answer that came too late", s => {
      s.begin();
      s.frame("tool_permission_request", permission("p1"));
      s.add({ answer: { session: S, id: "p1", approved: true, always: false } });
      s.rejected(2, "expired");
      s.attach({ turn: s.turn({ assistant_message_id: "m9" }) });
      s.rows([row("u1", "user", "Hello", 0), row("m9", "assistant", "", 200)]);
      s.frame("tool_permission_request", permission("p1"));
      s.add({ answer: { session: S, id: "p1", approved: true, always: false } });
      s.rejected(3, "unknown_prompt");
      s.done();
    }),
  ];
}

function sending() {
  return [
    script("messages that wait", s => {
      s.begin("One");
      s.text("1");
      s.send("Two");
      s.send("Three", { images: [{ media_type: "image/png", data: "AAAA", preview: "data:image/png;base64,AAAA", name: "a.png" }] });
      s.wait(400);
      s.done();
      s.wait(400);
      s.accepted(2);
      s.text("2");
      s.done();
      s.wait(400);
      s.text("3");
      s.done();
    }),
    script("a stop drops what waits", s => {
      s.begin("One");
      s.text("1");
      s.send("Two");
      s.add({ quiet: { session: S, text: "Quiet" } });
      s.add({ stop: S, blink: true });
      s.wait(400);
      s.done();
      s.wait(400);
    }),
    ...["expired", "empty", "unsupported", "stopped", "invalid"].map(reason => script(`a message refused: ${reason}`, s => {
      s.send("Hello");
      s.socket(true);
      s.attach();
      s.rejected(1, reason);
      s.send("Hello again");
      s.accepted(2);
      s.text("Hi");
      s.done();
    })),
    ...["expired", "unsupported", "invalid"].map(reason => script(`a stop refused: ${reason}`, s => {
      s.begin();
      s.text("On and");
      s.add({ stop: S });
      s.rejected(2, reason);
      s.attach({ turn: s.turn({ assistant_message_id: "a1", exchange_message_ids: ["a0"] }) });
      s.text("On and on");
      s.rows([row("m1", "user", "Hello", 10), row("a0", "assistant", "Before", 20), row("a1", "assistant", "On", 30)]);
      s.done();
    })),
    script("a message cancelled", s => {
      s.begin("One");
      s.text("1");
      s.done();
      s.wait(300);
      s.send("Two");
      s.accepted(2, { queued: true });
      s.frame("send_cancelled", { command_id: "@2" });
      s.send("Three");
      s.text("3");
      s.frame("send_cancelled", { command_id: "@3" });
      s.done();
    }),
    script("images only, and nothing", s => {
      s.send("", { images: [{ media_type: "image/png", data: "AAAA" }] });
      s.socket(true);
      s.attach();
      s.accepted(1);
      s.text("A picture.");
      s.done();
      s.add({ quiet: { session: S, text: "To Fleet", fleet_turn: { auto_mode: true, roster: [{ title: "Checkout tests", id: "s2", project: "tests", status: "idle" }] } } });
      s.accepted(2);
      s.done();
    }),
  ];
}

function connection() {
  return [
    script("picked up where it was", s => {
      s.begin();
      s.text("One ");
      s.socket(false);
      s.wait(1500);
      s.socket(true);
      s.attach({ resumed: true, turn: s.turn() });
      s.text("two");
      s.done();
    }),
    script("started over", s => {
      s.watch(talk(1, 4));
      s.send("Next");
      s.accepted(1);
      s.text("One ");
      s.frame("tool_permission_request", permission("p1"));
      s.socket(false);
      s.wait(1500);
      s.socket(true);
      s.attach({ turn: s.turn({ assistant_message_id: "m6" }) });
      s.text("One ");
      s.rows([...talk(1, 4), row("@1", "user", "Next", 400), row("m6", "assistant", "One", 500)]);
      s.text("two");
      s.done();
    }),
    script("ended meanwhile", s => {
      s.watch(talk(1, 3));
      s.send("Next");
      s.accepted(1);
      s.text("One ");
      s.socket(false);
      s.wait(1500);
      s.socket(true);
      s.attach();
      s.rows([...talk(1, 3), row("@1", "user", "Next", 400), row("m6", "assistant", "One two", 500)]);
    }),
    script("no connection for long", s => {
      s.watch(talk(1, 2));
      s.send("Next");
      s.accepted(1);
      s.text("One ");
      s.socket(false);
      s.wait(33_000);
      s.socket(false);
      s.wait(5000);
      s.socket(true);
      s.attach({ turn: s.turn({ assistant_message_id: "m6" }) });
      s.rows([...talk(1, 2), row("@1", "user", "Next", 400), row("m6", "assistant", "One", 500)]);
      s.text("One two");
      s.done();
    }),
    script("no messages to be had", s => {
      s.watch(talk(1, 2));
      s.send("Next");
      s.accepted(1);
      s.text("One");
      s.frame("resync", { epoch: 9, seq: 4, state: "idle", resumed: false, turn: null });
      s.rows(null);
      s.frame("init", { epoch: 9, seq: 5, state: "running", resumed: true, turn: s.turn() });
      s.frame("init", { epoch: 9, seq: 5, state: "idle", resumed: true, turn: null });
      s.rows([...talk(1, 2), row("@1", "user", "Next", 400), row("m6", "assistant", "One", 500)]);
    }),
    script("sent without a connection", s => {
      s.watch(talk(1, 2));
      s.socket(false);
      s.send("Next");
      s.wait(1500);
      s.socket(true);
      s.attach();
      s.rows(talk(1, 2));
      s.accepted(1);
      s.text("Here.");
      s.done();
    }),
    script("sent before the messages came again", s => {
      s.watch(talk(1, 2));
      s.frame("resync", { epoch: 9, seq: 4, state: "idle", resumed: false, turn: null });
      s.send("Next");
      s.rows([...talk(1, 2), row("m5", "assistant", "From elsewhere", -100)]);
      s.accepted(1);
      s.text("Here.");
      s.done();
    }),
    script("a prompt left from before", s => {
      s.begin();
      s.text("One");
      s.done();
      s.frame("tool_permission_request", permission("p1"));
      s.frame("tool_permission_request", permission("p2"));
      s.socket(false);
      s.send("Next");
      s.wait(1500);
      s.socket(true);
      s.attach();
      s.rows([row("m1", "user", "Hello", 0), row("m2", "assistant", "One", 50)]);
      s.accepted(2);
      s.done();
    }),
    script("what only the app has stays", s => {
      s.watch(talk(1, 3));
      s.send("Next");
      s.rejected(1, "expired");
      s.frame("transcript_imported");
      s.rows([...talk(1, 3), row("m9", "assistant", "Written later", 60_000)]);
      s.frame("transcript_imported");
      s.frame("transcript_imported");
      s.rows(talk(1, 1));
      s.rows([...talk(2, 2), row("m9", "assistant", "Written later", 60_000), row("m10", "user", "Even later", 70_000)]);
    }),
    script("a terminal writes while a turn runs", s => {
      s.watch(talk(1, 3));
      s.frame("transcript_imported");
      s.send("Next");
      s.rows(talk(1, 5));
      s.frame("transcript_imported");
      s.done();
    }),
    script("rows of every kind", s => {
      s.watch([
        row("m1", "user", [{ type: "image", media_type: "image/png", data: "AA" }, { type: "text", text: "Look" }], -9000),
        row("m2", "assistant", [{ type: "thinking", text: "Hm", duration_ms: 1200 }, { type: "tool_use", tool_id: "t", tool_name: "Read", input: { a: 1 } }, { type: "tool_result", tool_id: "t", output: "x", is_error: false }], -8000, { cost_usd: 0.1 }),
        { ...row("m3", "assistant", "", -7000), content: "not a list" },
        row("m4", "system", [{ type: "from_the_future", what: { is: "this" } }], -6000),
        row("m5", "user", [{ type: "artifact", artifact_id: "f1", artifact_type: "code", name: "a.ts", content: "x", language: "ts", size_bytes: 1 }], -5000),
      ]);
    }),
    script("the subscription ends", s => {
      s.begin();
      s.text("One ");
      s.frame("subscription_ended");
      s.wait(1500);
      s.attach({ resumed: true, turn: s.turn() });
      s.text("two");
      s.done();
    }),
  ];
}

function fleet() {
  const ack = (target_id, task, more = {}) => ({ target_id, task, success: true, message: "", ...more });
  const stream = (kind, more = {}) => ({ target_id: "s2", kind, ...more });
  const LONG = `${"Test every page of the shop ".repeat(5)}\nand say what broke`;
  return [
    script("work given out", s => {
      s.begin("Have it tested");
      s.text("On it.");
      s.frame("dispatch_ack", ack("s2", LONG));
      s.frame("dispatch_progress", { target_id: "s2", agent_name: "Checkout tests", phase: "received" });
      s.frame("dispatch_stream", stream("message_delta", { text: "Star" }));
      s.frame("dispatch_stream", stream("message_delta", { text: "ting" }));
      s.frame("dispatch_stream", stream("thinking", { text: "Hm" }));
      s.frame("dispatch_stream", stream("tool_start", { tool_name: "Bash", tool_id: "x1" }));
      s.frame("dispatch_stream", stream("tool_end", { tool_name: "Bash", tool_id: "x1", output: "ok", is_error: false }));
      s.frame("dispatch_stream", stream("tool_start", { tool_name: "Read" }));
      s.frame("dispatch_stream", stream("cost", { total_tokens: 1200 }));
      s.frame("dispatch_stream", stream("tool_end", { tool_name: "Read", is_error: true }));
      s.frame("dispatch_stream", stream("cost", { total_tokens: 300 }));
      s.done();
      s.frame("dispatch_result", {
        target_id: "s2", target_name: "Checkout tests", project_path: "/home/me/shop/tests", task: LONG, success: true, summary: "All good",
        artifacts: [{ artifact_id: "f1", artifact_type: "report", name: "report.md", content: "# Good", language: "markdown", size_bytes: 6 }],
      });
      s.frame("agent_results_injected", { count: 1, request: "Have it tested" });
      s.text("It works.");
      s.done();
    }),
    script("work a tool gave out", s => {
      s.begin();
      s.frame("dispatch_ack", ack("s2", "", { tool_card: true }));
      s.frame("dispatch_ack", ack("ffffffff-aaaa", "Look"));
      s.frame("dispatch_ack", ack("ffffffff-aaaa", "Look again"));
      s.frame("dispatch_stream", stream("error", { error: "no" }));
      s.frame("dispatch_result", { target_id: "s2", task: "", success: false, summary: "" });
      s.frame("dispatch_result", { target_id: "ffffffff-aaaa", target_name: "Found", task: "Look", success: true, summary: "Seen" });
      s.done();
    }),
    script("work nobody came back from", s => {
      s.watch(talk(1, 2));
      s.send("Have it tested");
      s.accepted(1);
      s.frame("dispatch_ack", ack("s2", "Test it"));
      s.done();
      s.wait(540_000);
      s.wait(61_000);
      s.frame("dispatch_result", { target_id: "s2", task: "Test it", success: true, summary: "Late" });
    }),
    script("cards of work stay over a reload", s => {
      s.watch(talk(1, 2));
      s.send("Have it tested");
      s.accepted(1);
      s.frame("dispatch_ack", ack("s2", "Test it"));
      s.done();
      s.frame("resync", { epoch: 9, seq: 4, state: "idle", resumed: false, turn: null });
      s.rows([...talk(1, 2), row("@1", "user", "Have it tested", 400), row("m7", "assistant", "Given out", 500)]);
      s.frame("dispatch_result", { target_id: "s2", task: "Test it", success: true, summary: "Good" });
    }),
    script("a permission another session waits for", s => {
      s.begin();
      s.frame("dispatch_permission_request", { request_id: "r1", agent_id: "s2", agent_name: "Checkout tests", tool_name: "Bash", command: "rm x" });
      s.frame("dispatch_permission_request", { request_id: "r2", agent_id: "s2", agent_name: "Checkout tests", tool_name: "Bash", command: "rm y" });
      s.frame("tool_permission_request", permission("r1"));
      s.frame("dispatch_permission_resolved", { request_id: "r1", approved: true });
      s.frame("dispatch_permission_resolved", { request_id: "r2", approved: false });
    }),
    script("turns nobody typed", s => {
      s.watch(talk(1, 2));
      s.frame("dispatch_incoming", { text: "Do this for me", timestamp: iso(5) });
      s.text("Yes.");
      s.done();
      s.frame("dispatch_incoming", { text: "And this" });
      s.done();
      s.frame("agent_message_injected", { message_id: "x1", text: "[fleet:agent-message]\nFrom: s2 Checkout tests\n\nHello" });
      s.text("Hello.");
      s.frame("agent_message_injected", { message_id: "x1", text: "[fleet:agent-message]\nFrom: s2 Checkout tests\n\nHello" });
      s.text("Hello again.");
      s.done();
      s.frame("agent_results_injected", { count: 0 });
      s.done();
      s.frame("agent_results_injected", { count: 3, request: null });
      s.done();
    }),
    script("reports and a form", s => {
      s.begin();
      s.frame("agent_report", { agent_id: "s2", agent_name: "Checkout tests", message: "Half done", level: "info" });
      s.frame("agent_report", { agent_id: "s2", agent_name: "Checkout tests", message: "Slow", level: "warn" });
      s.frame("agent_report", { agent_id: "s2", agent_name: "Checkout tests", message: "Broken", level: "error" });
      s.frame("agent_report", { agent_id: "s2", agent_name: "Checkout tests", message: "?" });
      s.frame("spawn_form", { request_id: "f1", draft: { title: "New one", tool: "codex", project_path: "/p" }, gaps: [], status: "pending" });
      s.done();
    }),
  ];
}

function cards() {
  const login = (more = {}) => ({ provider: "claude-code", detail: "Not logged in", account_id: null, login_kind: "browser", ...more });
  const refusal = (reason, more = {}) => ({ reason, message: `No: ${reason}`, actions: ["test"], connection_id: "c1", server: "Web", provider_id: null, ...more });
  return [
    script("a container", s => {
      s.begin();
      s.frame("container_setup", { step: "image", detail: "Pulling", pct: 0.1 });
      s.frame("container_setup", { step: "image", detail: "Pulling", pct: 0.4 });
      s.frame("container_setup", { step: "image", detail: "Pulling", pct: 0.2 });
      s.frame("container_setup", { step: "image", detail: "Pulled", pct: null });
      s.frame("container_setup", { step: "start" });
      s.frame("container_setup", {});
      s.frame("container_setup_done", { error: null });
      s.text("Ready.");
      s.done();
    }),
    script("a shorter conversation", s => {
      s.watch([...talk(1, 3), { ...row("odd", "user", "When?", 0), timestamp: "some day" }]);
      s.send("[fleet:compaction]/compact");
      s.accepted(1);
      s.frame("compaction_status", { provider: "claude-code", command: "/compact" });
      s.frame("compaction_progress", { pct: 30, phase: "summarise" });
      s.frame("compaction_progress", { pct: 20, phase: "write" });
      s.frame("compaction_done", {
        pre_chars: 1000, post_chars: 100, pre_message_count: 3, compact_at: iso(900), model: "claude-opus", trigger: "manual",
        summary: "We talked.", summary_message_id: "sum1", summary_at: iso(950),
      });
      s.frame("compaction_progress", { pct: 90, phase: "late" });
      s.send("Go on");
      s.text("Yes.");
      s.done();
    }),
    script("a conversation that stayed as long", s => {
      s.watch(talk(1, 3));
      s.send("[fleet:compaction]/compact");
      s.accepted(1);
      s.frame("compaction_status", {});
      s.frame("compaction_done", { error: "Too short" });
      s.send("[fleet:compaction]/compact");
      s.frame("compaction_status", { provider: "gemini", command: "/compress" });
      s.frame("error", { error: "Crashed" });
      s.wait(300);
      s.frame("compaction_status", {});
      s.frame("compaction_done", { compact_at: iso(100_000), summary: "Short.", summary_message_id: "sum2" });
      s.frame("compaction_done", { compact_at: iso(200_000), summary: "", summary_message_id: null });
      s.frame("compaction_done", { pre_chars: 5 });
    }),
    script("signing in", s => {
      s.begin("Hello");
      s.frame("login_required", login());
      s.frame("login_required", login({ detail: "Still not" }));
      s.add({ signed_in: { provider: "codex", account: null } });
      s.add({ signed_in: { provider: "claude-code", account: "work" } });
      s.add({ signed_in: { provider: "claude-code", account: "system" } });
      s.accepted(2);
      s.text("Hello!");
      s.done();
      s.frame("login_required", login({ provider: "" }));
    }),
    script("signing in doesn't help", s => {
      s.add({ quiet: { session: S, text: "To Fleet", fleet_turn: { auto_mode: false, roster: [] } } });
      s.socket(true);
      s.attach();
      s.accepted(1);
      s.frame("login_required", login({ account_id: "work" }));
      s.add({ signed_in: { provider: "claude-code", account: "work" } });
      s.accepted(2);
      s.frame("login_required", login({ account_id: "work", detail: null }));
      s.frame("login_required", login({ account_id: "work", login_kind: null }));
      s.add({ signed_in: { provider: "codex", account: "work" } });
      s.add({ signed_in: { provider: "claude-code", account: "work" } });
    }),
    script("a page to sign in on", s => {
      s.begin();
      s.frame("auth_required", { provider: "antigravity", url: "https://sign.in", opened_in_browser: true });
      s.frame("auth_required", { provider: "antigravity", url: "https://sign.in/2" });
      s.text("Signed in.");
      s.text(" Good.");
      s.done();
    }),
    script("a server that isn't ready", s => {
      s.begin();
      s.frame("remote_refusal", refusal("offline"));
      s.send("Again");
      s.frame("remote_refusal", refusal("offline"));
      s.send("Again");
      s.frame("remote_refusal", refusal("no_agent", { provider_id: "codex", actions: [] }));
    }),
    ...[{ open: true, where: "terminal" }, { open: true, where: "background" }, { open: null, where: "terminal" }, { open: true, reason: "Because." }].map((open, n) => script(`open elsewhere, ${n + 1}`, s => {
      s.send(n % 2 ? "[fleet:compaction]/compact" : "Hello", n === 0 ? { images: [{ media_type: "image/png", data: "AAAA", name: "a.png" }] } : {});
      s.socket(true);
      s.attach();
      s.frame("external_open", open);
      s.frame("external_open", open);
    })),
  ];
}

function drafts() {
  return [
    script("a better draft", s => {
      s.watch(talk(1, 2));
      s.add({ enhance: { session: S, draft: "fix it" } });
      s.add({ enhance: { session: S, draft: "and that" } });
      s.accepted(1);
      s.frame("status", { status: "running" });
      s.thinking("Better?");
      s.text("Please ");
      s.text("fix it.");
      s.done();
      s.add({ enhance: { session: S, draft: "again" } });
      s.text("x");
      s.frame("enhance_done", { text: "Again, please." });
      s.done();
      s.add({ enhance: { session: S, draft: "again" } });
      s.frame("error", { error: "No" });
      s.add({ enhance: { session: S, draft: "again" } });
      s.rejected(4, "stopped");
      s.add({ enhance: { session: S, draft: "again" } });
      s.frame("external_open", { open: true, where: "background" });
      s.add({ enhance: { session: S, draft: "again" } });
      s.frame("remote_refusal", { reason: "offline", message: "No server", actions: [], connection_id: "c1", server: "Web" });
      s.add({ enhance: { session: S, draft: "again" } });
      s.wait(31_000);
      s.text("Too late");
    }),
    script("another agent writes meanwhile", s => {
      s.watch(talk(1, 2));
      s.add({ enhance: { session: S, draft: "fix it" } });
      s.frame("agent_message_injected", { message_id: "x1", text: "[fleet:agent-message]\nFrom: s2 Checkout tests\n\nHello" });
      s.text("Hello.");
      s.done();
      s.text("Fix it, please.");
      s.done();
      s.send("Next");
      s.text("Yes.");
      s.done();
    }),
  ];
}

function elsewhere() {
  return [
    script("another backend's session", s => {
      const id = FAR.id;
      s.watch([]);
      s.send("Hello");
      s.accepted(1);
      s.frame("dispatch_ack", { target_id: "s2", task: "x", success: true, message: "" });
      s.frame("spawn_form", { request_id: "f1", draft: {}, gaps: [], status: "pending" });
      s.frame("agent_report", { agent_id: "s2", agent_name: "x", message: "x", level: "info" });
      s.frame("auth_required", { provider: "a", url: "https://sign.in" });
      s.frame("login_required", { provider: "claude-code" });
      s.frame("external_open", { open: true, where: "terminal" });
      s.frame("dispatch_incoming", { text: "x" });
      s.text("Hi.");
      s.frame("tool_permission_request", permission("p1"));
      s.add({ answer: { session: id, id: "p1", approved: false, always: false, message: "  Use yarn  " } });
      s.frame("tool_permission_request", permission("p2"));
      s.add({ answer: { session: id, id: "p2", approved: true, always: false, message: "ignored" } });
      s.frame("error", { error: "Can't", command_id: "@3" });
      s.attach({ turn: s.turn() });
      s.rows([]);
      s.done();
    }, { sessions: [FAR, ...SESSIONS] }),
  ];
}

/** Turns put together by chance, the same on every run. */
function mixed() {
  return Array.from({ length: 40 }, (_, n) => script(`mixed ${n + 1}`, s => {
    const r = seeded(1000 + n);
    let calls = 0;
    let asked = 0;
    let commands = 1;
    s.begin(`Task ${n}`);
    const open = [];
    let thinks = false;
    const event = by => {
      const kind = r.int(0, 9);
      if (kind < 4) s.text(r.pick(["a", "Some words. ", "\n\n- item", "`code`", " ", "çok iyi 👋 "]), by);
      else if (kind < 6) { s.thinking(r.pick(["Hm. ", "Maybe ", "\n"]), by); thinks ||= !by.parent_task_id; }
      else if (kind < 8 || !open.length) { const id = `t${++calls}`; open.push([id, by]); if (!by.parent_task_id) thinks = false; s.tool(id, r.pick(["Read", "Bash", "mcp__fleet__remember", "Edit"]), r.pick([{}, { command: "ls -la" }, { file_path: "/a/b c/d.ts" }, { path: "/x/y.rs" }]), by); }
      else { const [id, owner] = open.splice(r.int(0, open.length - 1), 1)[0]; s.toolEnd(id, r.pick(["ok", "", "long\noutput"]), { is_error: r.chance(0.2), ...owner }); }
    };
    for (let turn = 0; turn < r.int(2, 4); turn++) {
      if (r.chance(0.5)) s.frame("subagent_start", { task_id: `a${turn}`, tool_use_id: `u${turn}`, description: r.pick(["Explore", "Fix it"]), task_type: "Explore", kind: "local_agent" });
      for (let i = 0; i < r.int(3, 14); i++) event(r.chance(0.25) ? { parent_task_id: `a${turn}` } : {});
      if (r.chance(0.3)) {
        const id = `p${++asked}`;
        s.frame("tool_permission_request", permission(id));
        if (r.chance(0.5)) { s.add({ answer: { session: S, id, approved: r.chance(0.5), always: r.chance(0.5) } }); commands++; }
        else s.frame("prompt_resolved", { id, cancelled: r.chance(0.3) });
      }
      if (r.chance(0.4)) s.frame("subagent_end", { task_id: `a${turn}`, status: r.pick(["completed", "failed", "stopped"]), summary: r.pick([null, "Did it"]), total_tokens: 5, tool_uses: 1, duration_ms: 10 });
      const end = r.int(0, 5);
      // Thoughts that a stop or an error cuts off are a known difference.
      if (thinks && end < 2) { const id = `t${++calls}`; s.tool(id, "Read"); s.toolEnd(id); }
      thinks = false;
      s.text(" End.");
      if (end === 0) { s.add({ stop: S }); commands++; }
      else if (end === 1) s.frame("error", { error: "It broke" });
      else { if (end > 3) s.cost({ cost_usd: r.int(0, 3) / 8 }); s.done(); }
      s.wait(200);
      s.send(`Next ${turn}`);
      commands++;
      if (r.chance(0.6)) s.accepted(commands);
    }
    s.text("The end.");
    s.done();
  }));
}

/** Everything at once, by chance: lost connections, reloads, sends that wait.
 *  What the backend says fits the turn that runs, as `running` has it. */
export function rough(count = 40, first = 1) {
  return Array.from({ length: count }, (_, n) => script(`rough ${first + n}`, s => {
    const r = seeded(50_000 + first + n);
    let next = 0;
    let running = false;
    let waiting = 0;
    /** The last message went out, and the backend said nothing of it yet. */
    let sent = false;
    let thinks = false;
    let shown = null;
    let open = [];
    const tasks = [];
    const given = [];
    const name = kind => `${kind}${++next}`;
    // Thoughts that an end cuts off are a known difference.
    const settle = () => {
      if (thinks) { const id = name("t"); s.tool(id, "Read"); s.toolEnd(id); }
      thinks = false;
    };
    /** The turn ended. A message that waited goes out a moment later. */
    const ended = () => {
      running = sent = thinks = false;
      open = [];
      if (!waiting) return;
      s.wait(200);
      waiting--;
      running = sent = true;
    };
    const send = act => {
      act();
      if (running) waiting++; else running = sent = true;
    };
    const stop = () => {
      settle();
      s.add({ stop: S, blink: true });
      s.frame("command_accepted", { command_id: "@last", kind: "interrupt" });
      waiting = 0;
      s.wait(200);
      ended();
    };
    const rows = () => r.chance(0.15) ? null : [
      ...talk(1, r.int(0, 5)),
      ...(r.chance(0.6) ? [row("@last", "user", "Sent", s.at() - 50)] : []),
      ...(r.chance(0.5) ? [row(`stored${s.at()}`, "assistant", "Stored", s.at())] : []),
    ];
    const attach = type => {
      const resumed = type === "init" && r.chance(0.4);
      const turn = running && (resumed || r.chance(0.6)) ? s.turn(r.chance(0.5) ? { assistant_message_id: name("m") } : {}) : null;
      s.frame(type, { epoch: 90 + ++next, seq: 4, state: turn ? "running" : "idle", resumed, turn });
      if (!resumed) { open = []; thinks = false; }
      if (!turn && !sent) ended();
    };
    const by = () => tasks.length && r.chance(0.3) ? { parent_task_id: r.pick(tasks) } : {};
    const during = act => () => { if (running && !sent) act(); };
    const answered = act => () => { if (sent) { act(); sent = false; } };
    const acts = [
      [12, during(() => s.text(r.pick(["a", "Some words. ", "\n\n- item", "`code`", " ", "çok iyi 👋 "]), by()))],
      [6, during(() => { const owner = by(); s.thinking(r.pick(["Hm. ", "Maybe ", "\n"]), owner); thinks ||= !owner.parent_task_id; })],
      [6, during(() => { const id = name("t"); const owner = by(); open.push([id, owner]); s.tool(id, r.pick(["Read", "Bash", "Edit"]), r.pick([{}, { command: "ls" }]), owner); if (!owner.parent_task_id) thinks = false; })],
      [5, () => { if (open.length) { const [id, owner] = open.splice(r.int(0, open.length - 1), 1)[0]; s.toolEnd(id, "ok", { is_error: r.chance(0.2), ...owner }); } }],
      [1, during(() => { const id = name("a"); tasks.push(id); s.frame("subagent_start", { task_id: id, tool_use_id: null, description: "Explore", task_type: "Explore", kind: r.pick(["local_agent", "local_bash"]) }); })],
      [1, () => { if (tasks.length) s.frame("subagent_end", { task_id: r.pick(tasks), status: r.pick(["completed", "failed"]), summary: "Did it", total_tokens: 5, tool_uses: 1, duration_ms: 10 }); }],
      [2, during(() => { shown = name("p"); s.frame("tool_permission_request", permission(shown)); })],
      [2, () => { if (shown) s.frame("prompt_resolved", { id: r.chance(0.8) ? shown : null, cancelled: r.chance(0.3) }); }],
      [2, during(() => { const id = r.pick(["s2", "s7"]); given.push(id); s.frame("dispatch_ack", { target_id: id, task: "Test it", success: true, message: "" }); })],
      [1, () => { if (given.length) s.frame("dispatch_stream", { target_id: r.pick(given), kind: "message_delta", text: "Going" }); }],
      [1, () => { if (given.length) s.frame("dispatch_result", { target_id: r.pick(given), task: "Test it", success: r.chance(0.7), summary: "Done" }); }],
      [5, () => send(() => s.send(name("Message ")))],
      [1, () => send(() => s.add({ quiet: { session: S, text: name("Quiet ") } }))],
      [6, answered(() => s.frame("command_accepted", { command_id: "@last", kind: "send", queued: false }))],
      [1, answered(() => { s.frame("command_rejected", { command_id: "@last", reason: r.pick(["expired", "empty", "unsupported", "stopped", "invalid"]) }); ended(); })],
      [1, answered(() => { s.frame("command_accepted", { command_id: "@last", kind: "send", queued: true }); s.frame("send_cancelled", { command_id: "@last" }); ended(); })],
      [6, during(() => { settle(); if (r.chance(0.2)) s.done({ continues: true }); else { s.done(); ended(); } })],
      // Nothing waits: it would go out between the two.
      [3, during(() => { if (!waiting) { settle(); s.cost({ cost_usd: r.int(0, 3) / 8 }); s.done(); ended(); } })],
      [2, stop],
      [1, during(() => { settle(); s.frame("error", { error: "It broke" }); ended(); })],
      [1, during(() => { settle(); s.frame("runtime_state", { state: "stopped" }); ended(); })],
      [2, () => { settle(); s.socket(false); s.wait(1500); s.socket(true); attach("init"); }],
      [1, () => { stop(); s.socket(false); s.wait(33_000); s.socket(true); attach("init"); }],
      [1, () => { settle(); attach("resync"); }],
      [4, () => s.rows(rows())],
      [1, () => s.frame("transcript_imported")],
      [1, () => { if (!running) { s.frame("agent_message_injected", { message_id: name("x"), text: "Hello" }); running = true; } }],
      [1, () => { if (!running) { s.frame("dispatch_incoming", { text: "Do this" }); running = true; } }],
      [1, () => { if (!running) { s.frame("agent_results_injected", { count: r.int(0, 2), request: null }); running = true; } }],
      [1, () => s.add({ clear_done: S })],
      [1, () => s.wait(r.pick([300, 2000, 40_000]))],
    ];
    const bag = acts.flatMap(([times, act]) => Array(times).fill(act));
    if (r.chance(0.5)) s.watch(talk(1, r.int(0, 4)));
    else { s.begin("Begin"); running = true; }
    for (let i = r.int(15, 60); i > 0; i--) r.pick(bag)();
  }));
}
