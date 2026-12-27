// The session list: the real sidebar, drawn outside a browser and read back.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fromHtml } from "hast-util-from-html";
import React, { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { seeded } from "./renderer.mjs";

export const crate = "fleetify-viewmodel";

const NOW = Date.UTC(2026, 11, 20, 12);
const MINUTE = 60_000;

export async function record(renderer) {
  const { useAppStore } = await renderer.load("stores/app-store.ts");
  const { useChatStore } = await renderer.load("stores/chat-store.ts");
  const { Sidebar } = await renderer.load("components/layout/sidebar.tsx");
  const { agentDetail, firstAsk } = await renderer.load("components/layout/agent-detail.ts");
  const { planSessionDrop } = await renderer.load("lib/sidebar-dnd.ts");

  const realNow = Date.now;
  Date.now = () => NOW;
  // Outside a browser a store shows what it started with. Here, what it holds.
  const { useSyncExternalStore } = React;
  React.useSyncExternalStore = (_, get) => get();
  try {
    const draw = ({ sessions, chats, options }) => {
      localStorage.setItem("fleet:folded-nests", JSON.stringify(options.folded_nests));
      localStorage.setItem("fleet:folded-groups", JSON.stringify(options.folded_groups));
      localStorage.setItem("fleet:group-by", options.group_by);
      localStorage.setItem("fleet:routines:spawned:v1", JSON.stringify(options.hidden));
      useAppStore.setState({
        sessions, appMode: options.mode, sidebarSearchVal: options.search, sidebarSortBy: options.sort_by, staffSessionId: null,
        activeSessionId: options.open[0] ?? null, splitPaneIds: options.open.length > 1 ? options.open : [],
      });
      useChatStore.setState({ sessions: chats });
      return read(renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(Sidebar))));
    };
    const glance = chat => ({
      streaming: chat.isStreaming,
      asks_permission: chat.permissionRequest != null,
      detail: agentDetail(chat),
      first_ask: firstAsk(chat),
      subagents: Object.values(chat.subagentTasks).map(t => ({ id: t.id, title: t.description || t.taskType || "Sub-agent", state: t.status })),
    });
    return {
      "session-list": lists().map(input => ({
        now: NOW,
        sessions: input.sessions,
        chats: Object.fromEntries(Object.entries(input.chats).map(([id, chat]) => [id, glance(chat)])),
        options: input.options,
        is: draw(input),
      })),
      "session-line": lines(agentDetail),
      "session-drop": drops(planSessionDrop),
    };
  } finally {
    Date.now = realNow;
    React.useSyncExternalStore = useSyncExternalStore;
    localStorage.clear();
  }
}

/** The list's lines, as the sidebar shows them. */
function read(html) {
  const lines = [];
  const has = (node, cls) => node.properties?.className?.includes(cls);
  const text = node => node.type === "text" ? node.value : (node.children ?? []).map(text).join("");
  const find = (node, cls) => {
    for (const child of node.children ?? []) {
      const found = has(child, cls) ? child : find(child, cls);
      if (found) return found;
    }
    return null;
  };
  const walk = node => {
    if (has(node, "side-grp")) {
      const alert = !!find(node, "side-grp__alert");
      lines.push(["group", text(find(node, "side-grp__name")), Number(text(find(node, "side-grp__n"))), has(node, "is-folded"), alert]);
    } else if (has(node, "side-subgrp")) {
      lines.push(["pinned-group", text(node)]);
    } else if (has(node, "agent-row")) {
      const title = text(find(node, "agent-row__t"));
      const ago = find(node, "agent-row__ago");
      if (has(node, "is-sub")) {
        lines.push(["subagent", title, text(ago) || "Running"]);
        return;
      }
      const nest = find(node, "agent-row__nest");
      const line = find(node, "agent-row__l2");
      lines.push([
        "session", title, line && text(line), node.properties.className.find(c => c.startsWith("s-")).slice(2),
        has(node, "is-on"), has(node, "is-nested"), nest ? Number(text(nest)) : 0, !!nest && has(nest, "is-hidden"), ago ? text(ago) : "",
      ]);
    } else {
      node.children?.forEach(walk);
    }
  };
  walk(fromHtml(html, { fragment: true }));
  return lines;
}

function lists() {
  const random = seeded(21);
  const titles = ["Fix login", "fix logout", "Çeviri", "shop", "api", "Zebra", "über", "Add tests", "add Tests", "İstanbul", "shop (fork)", "Fix login (fork)"];
  const folders = ["/home/me/shop", "/home/me/api", "/work/shop/", "C:\\code\\web", "", "/", "ssh://box/srv/app"];
  const statuses = ["idle", "idle", "running", "waiting", "error", "starting", "stopped", "queued"];
  const say = text => ({ id: "m", role: "assistant", content: [{ type: "text", text }] });
  const ask = text => ({ id: "u", role: "user", content: [{ type: "text", text }] });
  const chat = () => ({
    messages: random.pick([[], [ask("Make it *fast*\nplease")], [ask("  "), ask("Second ask"), say("# Done\nAll good")], [say("")]]),
    streamingText: random.chance(0.2) ? "Reading files\nNow the **tests**\n" : "",
    isStreaming: random.chance(0.2),
    activeToolCalls: random.chance(0.2) ? { t1: { name: "Bash", input: { command: "npm test" } } } : {},
    permissionRequest: random.chance(0.15) ? { tool_name: "Edit", input: { file_path: "/a/b/c_d.ts" } } : null,
    askQuestion: random.chance(0.1) ? { questions: [{ question: "Which one?" }] } : null,
    subagentTasks: random.chance(0.2)
      ? Object.fromEntries(Array.from({ length: random.int(1, 3) }, (_, i) => [`t${i}`, { id: `t${i}`, description: random.pick(["Look around", ""]), taskType: random.pick(["explore", null]), status: random.pick(["running", "completed", "failed", "stopped"]) }]))
      : {},
  });
  return Array.from({ length: 160 }, (_, at) => {
    const ids = Array.from({ length: random.int(0, 14) }, (_, i) => `s${i}`);
    const sessions = ids.map(id => ({
      id,
      title: random.pick(titles),
      project_path: random.pick(folders),
      tool: random.chance(0.12) ? "higgsfield" : random.pick(["claude-code", "codex-cli", "ollama"]),
      status: random.pick(statuses),
      pinned: random.chance(0.25),
      parent_id: random.chance(0.3) ? random.pick([...ids, "gone"]) : null,
      worktree_branch: random.chance(0.25) ? "feat/x" : null,
      external_state: random.chance(0.15) ? random.pick(["working", "idle", "needs_you"]) : null,
      created_at: new Date(NOW - random.int(0, 40 * 1440) * MINUTE).toISOString(),
      last_accessed: random.chance(0.6) ? new Date(NOW - random.int(-1, 3000) * MINUTE - 30_000).toISOString().replace("Z", "+00:00") : null,
    }));
    return {
      sessions,
      chats: Object.fromEntries(ids.filter(() => random.chance(0.5)).map(id => [id, chat()])),
      options: {
        mode: random.chance(0.1) ? "studio" : "workspace",
        search: random.chance(0.2) ? random.pick(["fix", "ADD", "İ", "zz", "shop"]) : "",
        sort_by: ["recent", "status", "name"][at % 3],
        group_by: ["project", "status", "none"][Math.floor(at / 3) % 3],
        folded_groups: random.chance(0.4) ? [random.pick(["shop", "api", "Working", "Your turn", "web"])] : [],
        folded_nests: ids.filter(() => random.chance(0.2)),
        open: ids.filter(() => random.chance(0.15)),
        hidden: ids.filter(() => random.chance(0.05)),
      },
    };
  });
}

/** One line of a text, as a row shows what an agent said. */
function lines(agentDetail) {
  const texts = [
    "plain", "  \n\n second line \nthird", "**bold** and `code`", "# Title", "> quote", "- a list", "rate_limit.rs is __important__", "_a_ b_c _d", "___", "a ___ b",
    "x".repeat(90), "x".repeat(91), "é".repeat(120), `x${"🚀".repeat(60)}`, "tab\tand\u00a0space", "*_*", "#include <a.h>", "a\r\nb",
  ];
  return texts.map(text => ({ text, is: agentDetail({ messages: [{ role: "assistant", content: [{ type: "text", text }] }], streamingText: "", activeToolCalls: {} }) }));
}

function drops(planSessionDrop) {
  const random = seeded(22);
  return Array.from({ length: 60 }, () => {
    const list = Array.from({ length: random.int(1, 7) }, (_, i) => ({ id: `s${i}`, group: random.pick(["a", "b"]), pinned: random.chance(0.4) }));
    const id = () => random.chance(0.05) ? "gone" : random.pick(list).id;
    const [dragged, target] = [id(), id()];
    const { kind, ids } = planSessionDrop(list, dragged, target);
    return { list, dragged, target, is: ids ? { kind, order: ids } : { kind } };
  });
}
