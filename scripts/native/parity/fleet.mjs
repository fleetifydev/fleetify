// The Fleet map: its words, its shape and its camera.

import { seeded } from "./renderer.mjs";

export const crate = "fleetify-viewmodel";

export async function record(renderer) {
  const text = await renderer.load("components/fleet/fleet-text.ts");
  const layout = await renderer.load("components/fleet/roots-layout.ts");
  const policy = await renderer.load("components/fleet/camera-policy.ts");
  const flight = await renderer.load("components/fleet/camera-flight.ts");
  return {
    collation: collation(),
    "fleet-text": texts(text),
    "fleet-layout": layouts(layout),
    "fleet-camera": cameras(policy),
    "fleet-flight": flights(flight),
  };
}

function collation() {
  const names = [
    "", " ", "a", "A", "b", "B", "z", "Z", "ä", "Ä", "æ", "ç", "Ç", "c", "C", "ı", "I", "i", "İ", "ş", "s", "ß", "ss",
    "ö", "o", "ø", "å", "ü", "u", "é", "e", "è", "resume", "résumé", "Résumé", "co-op", "coop", "co op", "CO-OP",
    "1", "2", "10", "file2", "file10", "file 2", "_x", "-x", ".x", "~x", "#x", "$x", "x_y", "x-y", "x.y", "xy",
    "日本", "中文", "한국", "ж", "Ж", "α", "Ω", "🚀 ship", "ship 🚀", "fleetify", "Fleetify", "fleetify-app", "fleetify app",
    "0f8fad5b-d9cb-469f-a165-70867728950e", "0f8fad5b-d9cb-469f-a165-70867728950f", "claude-code~0f8f", "codex~0f8f",
  ];
  return ["en-US", "tr-TR", "de-DE", "sv-SE", "ja-JP"].map(locale => ({
    locale,
    sorted: [...names].sort((a, b) => a.localeCompare(b, locale)),
  }));
}

function texts({ plain, gist, modelName, inWords, cleanQuery }) {
  const random = seeded(1);
  const lines = [
    "# Title", "## Sub `code`", "Some **bold** and __more__ text.", "- a bullet", "* another", "   - nested", "", "", "  ",
    "| a | b |", "|---|---|", "```ts", "```", "const x = 1;", "See [the docs](https://example.com/a_(b)) now.", "Done. Tests pass.",
    "Should I go on?", "#no space", "1. first", "-not a bullet", "a - b", "[ ] open", "ünïcode “quotes”", "\ttabbed", "***", "---",
  ];
  const passages = Array.from({ length: 80 }, () => Array.from({ length: random.int(1, 9) }, () => random.pick(lines)).join("\n"));
  const models = [
    "claude-sonnet-5-5", "claude-opus-4-1", "claude-opus-4-1-20250805", "claude-3-7-sonnet-latest", "gpt-5.3-codex", "gpt-4o", "GPT-5",
    "gpt", "o3-mini", "kimi-k2.6", "default", "gemini-2.5-pro", "opencode/big-pickle", "anthropic/claude-opus-5-5", "llama3.3:70b",
    "claude-opus-5[1m]", "deepseek chat", "x", "-", "", "claude-", "éa-b", "qwen3-coder-30b",
  ];
  const tools = [
    "Read", "NotebookRead", "View", "Write", "create_file", "Edit", "MultiEdit", "str_replace_editor", "Grep", "Glob", "LS", "WebSearch",
    "WebFetch", "browse_page", "Task", "Agent", "dispatch_to_agent", "TodoWrite", "mcp__x__y", "Skill", "findFiles", "",
  ];
  const inputs = [
    {}, { file_path: "/a/b/auth.ts" }, { path: "src/" }, { notebook_path: "x.ipynb" }, { file_path: "" }, { file_path: null, path: "a.rs" },
    { file_path: 5, path: "a.rs" }, { path: "/" }, { file_path: "C:\\x\\y.ts" },
  ];
  const commands = [
    "npm test", "cd app && npm run build", "FOO=1 BAR=2 cargo clippy -p x", "export A=1; cargo test", "git status", "git commit -m 'x'",
    "gh pr view 5", "rg -n foo src", "curl -s localhost", "npm run dev", "ls -la", "rm -rf dist", "echo hi", "", "pip install x", "go test ./...",
    "node script.mjs", "npx tsc --noEmit", "make", "cat package.json | head", "set -e; python main.py", "cd x", "tests/run.sh", "protest", "gitk",
    "mkdir -p a || true", "settle down", "A=1 ls", "npm ci", "docker run -it node", 5, null, ["npm", "test"], true, 1.5,
  ];
  const queries = ["abc", "a\u000bb", "\u0000x\u001f\u007f", "a\tb\nc", "ç\u0080"];
  return [
    ...[...lines, ...passages].map(input => ({ plain: input, is: plain(input) })),
    ...passages.map(input => ({ gist: input, is: gist(input) })),
    ...models.map(input => ({ model: input, is: modelName(input) })),
    ...tools.flatMap(name => inputs.map(input => ({ tool: name, input, is: inWords({ name, input }) }))),
    ...["Bash", "shell", "exec_command", "run_terminal"].flatMap((name, i) =>
      commands.filter((_, k) => i === 0 || k % 4 === i).map(command => ({ tool: name, input: { command }, is: inWords({ name, input: { command } }) }))),
    ...queries.map(input => ({ query: input, is: cleanQuery(input) })),
  ];
}

const box = b => [b.x, b.y, b.w, b.h];
const boxes = set => Object.fromEntries(Object.entries(set).map(([k, b]) => [k, box(b)]));

/** Fleets that change a little at a time, each laid out from where the last one stood. */
function layouts({ buildColumns, spillColumns, flatColumns, stackRows, layoutBranches, nodeState }) {
  const cases = [];
  for (const status of ["running", "waiting", "idle", "error", "starting", "stopped"]) {
    for (const pending of [false, true]) for (const streaming of [false, true]) cases.push({ status, pending, streaming, is: nodeState(status, pending, streaming) });
  }
  for (let seed = 1; seed <= 44; seed++) {
    const random = seeded(seed);
    const projects = ["app", "Api", "çark", "web-site", "z", "infra", "docs", "mobile", "ml"].slice(0, random.int(1, 9));
    const flat = random.chance(0.5);
    const card = flat ? 112 : undefined;
    const [W, H] = random.pick([[1440, 780], [1100, 640], [2400, 1200], [700, 900], [360, 150]]);
    let nth = 0;
    const session = sessions => {
      const project = random.pick(projects);
      const others = sessions.filter(s => s.project === project || random.chance(0.05));
      return {
        id: `s${(nth++).toString(36)}`,
        project,
        state: random.pick(["needs", "failed", "working", "working", "done", "done"]),
        parentId: others.length && random.chance(0.35) ? random.pick(others).id : random.chance(0.05) ? "gone" : null,
        createdAt: 1700000000000 + random.int(0, 12) * 1000,
      };
    };
    let sessions = [];
    for (let k = random.int(1, 22); k > 0; k--) sessions.push(session(sessions));
    // two that started each other
    if (random.chance(0.2) && sessions.length > 1) {
      const [a, b] = sessions;
      b.project = a.project; a.parentId = b.id; b.parentId = a.id;
    }
    const expanded = new Set(projects.filter(() => random.chance(0.2)));
    const size = {};
    const sized = (key, make) => (size[key] ??= make());
    let keep;
    for (let step = 0; step < 4; step++) {
      const total = buildColumns(sessions, expanded).reduce((n, c) => n + c.rows.length, 0);
      const maxRows = stackRows(total, W, H, card);
      let columns = spillColumns(buildColumns(sessions, expanded), maxRows);
      if (flat) columns = flatColumns(columns);
      const out = layoutBranches({
        W, H, card, hub: { w: 168, h: 64 }, keep,
        columns: columns.map(c => ({
          project: c.project,
          head: sized(`head:${c.project}`, () => ({ w: random.int(60, 380), h: c.lead ? 28 : 0 })),
          rows: c.rows.map(r => ({ id: r.id, depth: r.depth, box: sized(`s:${r.id}`, () => ({ w: random.pick([300, 316.5]), h: random.pick([82, 82, 112, 240]) })) })),
          fold: c.tail && (c.doneFolded || expanded.has(c.name)) ? sized(`fold:${c.project}`, () => ({ w: 120, h: 30 })) : undefined,
        })),
      });
      cases.push({
        fleet: seed, step, w: W, h: H, card: card ?? null, flat, kept: !!keep,
        sessions: sessions.map(s => [s.id, s.project, s.state, s.parentId, s.createdAt]),
        expanded: [...expanded],
        sizes: Object.fromEntries(Object.entries(size).map(([k, b]) => [k, [b.w, b.h]])),
        is: {
          maxRows,
          columns: columns.map(c => [c.project, c.name, c.lead, c.tail, c.doneFolded, c.rows.map(r => [r.id, r.state, r.depth, r.parent])]),
          hub: box(out.hub), heads: boxes(out.heads), rows: boxes(out.rows), folds: boxes(out.folds),
          sides: out.sides, cols: out.cols, gutters: out.gutters,
          rest: [out.band, out.bandBottom, out.reach, out.width, out.height],
        },
      });
      keep = random.chance(0.9) ? out : undefined;
      sessions = sessions.filter(() => !random.chance(0.12)).map(s => (random.chance(0.2) ? { ...s, state: random.pick(["needs", "working", "done"]) } : s));
      for (let k = random.int(0, step === 2 ? 14 : 2); k > 0; k--) sessions.push(session(sessions));
      if (!sessions.length) break;
      if (random.chance(0.4)) for (const id of Object.keys(size)) if (random.chance(0.2)) delete size[id];
    }
  }
  return cases;
}

/** JSON has no -Infinity: null stands for "never". */
const at = t => (t === -Infinity ? null : t);

function cameras({ decide, initialPolicy, drifted }) {
  const cases = [];
  const ids = ["a", "b", "c", "d"];
  for (let seed = 1; seed <= 48; seed++) {
    const random = seeded(seed);
    const some = p => ids.filter(() => random.chance(p));
    let state = initialPolicy(), now = 1000, waiting = [];
    const steps = [];
    for (let k = 0; k < 22; k++) {
      now += random.pick([100, 400, 1300, 2600, 9000, 31000]);
      const type = random.pick(["changes", "changes", "changes", "tick", "tick", "tick", "tick", "steer", "recenter", "return", "enter"]);
      const event = type === "changes" ? { type, needs: some(0.2), failed: some(0.15), fresh: some(0.15), resolved: waiting.filter(() => random.chance(0.4)) } : { type };
      waiting = [...waiting.filter(id => !(event.resolved ?? []).includes(id) && random.chance(0.9)), ...(event.needs ?? []).filter(id => !waiting.includes(id))];
      const inView = some(0.3);
      const moment = {
        now, waiting: [...waiting], inView, mayMove: random.chance(0.7), reading: random.chance(0.2),
        idleFor: random.pick([0, 5000, 31000, 61000, 121000]), liveOutOfView: random.chance(0.3),
        overviewStale: random.chance(0.4), layoutStill: random.pick([0, 599, 600, 5000]),
      };
      const [next, cmd] = decide(state, event, { ...moment, inView: id => inView.includes(id) });
      state = next;
      steps.push({
        event, moment,
        is: {
          base: state.base, attending: state.attendId, lastAutoAt: at(state.lastAutoAt), lastTargetAt: state.lastTargetAt,
          resumeIdle: state.resumeIdle, answeredAt: state.answeredAt, deferred: state.deferred,
          fly: cmd.kind === "none" ? null : cmd.frame === "live" ? "live" : `card:${cmd.frame.id}`,
        },
      });
    }
    cases.push({ steps });
  }
  const random = seeded(99);
  for (let k = 0; k < 60; k++) {
    const place = () => [random.int(-200, 200), random.int(-200, 200), random.int(5, 25) / 20];
    const now = place(), wants = random.chance(0.6) ? now.map(v => v * (1 + random.int(-15, 15) / 100)) : place();
    cases.push({ drift: [now, wants, 1200, 700], is: drifted(now, wants, 1200, 700) });
  }
  return cases;
}

function flights({ planFlight, stepFlight }) {
  const random = seeded(7);
  return Array.from({ length: 80 }, (_, k) => {
    const from = [random.int(-3000, 3000), random.int(-2000, 2000), random.int(200, 5000)];
    const to = k % 4 === 0 ? [from[0], from[1], random.int(200, 5000)]
      : k % 4 === 1 ? [from[0] + random.int(-40, 40), from[1] + random.int(-40, 40), from[2] * (1 + random.int(-10, 10) / 100)]
        : k % 8 === 2 ? [from[0] + 1e-7, from[1], from[2] * 2]
          : [random.int(-3000, 3000), random.int(-2000, 2000), random.int(200, 5000)];
    const who = random.pick(["user", "auto"]), reduced = random.chance(0.08);
    const f = planFlight(from, to, who, 5000, reduced);
    const times = [4000, 5000, 5000 + f.dur * 0.2, 5000 + f.dur * 0.5, 5000 + f.dur * 0.83, 5000 + f.dur, 9000];
    return { from, to, who, reduced, duration: f.dur, is: times.map(t => { const { view, done } = stepFlight(f, t); return [t, view, done]; }) };
  });
}
