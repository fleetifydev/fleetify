/**
 * How a tool call reads in one line: durations, shell commands described in
 * words, short file paths, the row summary, and each tool's icon, colour
 * and verb.
 */
import React from "react";
import { ChevronRight, Terminal, FileText, Globe, Search, Cpu, CheckSquare, FolderSearch, Pencil, Wrench, Brain, MoveHorizontal, Trash2, MessagesSquare, Users } from "lucide-react";
import { formatTokens } from "@/lib/format";
import { humanizeToolName, parseServerTool } from "@/lib/tool-names";
import { useAppStore } from "@/stores/app-store";

/* ── Formatters ── */
export function fmtTokens(n: number): string {
  return formatTokens(n);
}
export function fmtDuration(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60), rs = s % 60;
  return rs > 0 ? `${m}m ${rs}s` : `${m}m`;
}
/* fmtCost intentionally removed — per-message cost was pulled out of
   the footer per the user's "summary should be calmer, no dollars"
   note. Session-level spend still renders elsewhere (budget pill /
   workspace footer). Re-add this if a future surface needs to render
   one message's dollar cost. */

/* ── Tool helpers ── */
/* Strip the boilerplate shell wrapper agents almost always wrap their
   real command in. e.g. `/bin/zsh -lc 'cd makeup-check-api && pip install'`
   collapses to just `cd makeup-check-api && pip install`. Without this
   every Bash row in the chat reads `Run /bin/zsh -lc '...'` and the
   actually-interesting bit is hidden 20 chars to the right + truncated. */
export function stripShellWrapper(cmd: string): string {
  if (!cmd) return cmd;
  // /bin/zsh -lc '...' / bash -lc "..." / sh -c '...' / etc.
  const m = cmd.match(
    /^(?:\/(?:bin|usr\/bin)\/)?(?:bash|zsh|sh|dash)\s+-[lic]+\s+(['"])([\s\S]+)\1\s*$/,
  );
  if (m && m[2]) return m[2].trim();
  return cmd;
}

/** One step's line, in parts: the verb ("Searched for"), what it acted on
 *  ("AI_PROVIDER | openai"), whether that reads as code (mono), and an
 *  edit's line counts. */
export type RowParts = { verb: string; target?: string; mono?: boolean; add?: number; del?: number };

/** A grep / rg pattern as a reader sees it: basic-regex alternation
 *  (`a\|b`) spelled `a | b`. */
export function prettyPattern(p: string): string {
  return p.replace(/\\\|/g, " | ").replace(/\s{2,}/g, " ").trim();
}

/* Heuristic-based natural-language summary for shell commands. Maps
   common invocations to a short verb + target so the step reads like a
   log entry ("Installed fastapi") instead of a raw command fragment
   ("pip install -U fastapi uvicorn …"). Returns null when no pattern
   matches — caller falls back to the literal command. The patterns are
   ordered by specificity. */
function describeShellCommand(cmd: string): RowParts | null {
  const c = cmd.trim().replace(/\s+/g, " ");

  // Package managers
  const pip = c.match(/(?:^|&&\s*|;\s*)(?:python\s+-m\s+)?pip\s+install\s+(-U\s+|--upgrade\s+|-e\s+)?([^\s|;]+)/);
  if (pip) {
    const pkg = pip[2];
    if (pkg === ".") return { verb: "Installed", target: "the package (editable)" };
    return { verb: "Installed", target: pkg, mono: true };
  }
  if (/(?:^|&&\s*|;\s*)(?:npm|pnpm|bun|yarn)\s+install\b/.test(c)) return { verb: "Installed", target: "dependencies" };
  if (/(?:^|&&\s*|;\s*)cargo\s+(?:build|install)\b/.test(c)) return { verb: "Built", target: "the Rust project" };
  if (/(?:^|&&\s*|;\s*)go\s+(?:build|install|mod\s+tidy)\b/.test(c)) return { verb: "Built", target: "the Go project" };

  // Network / ports
  const lsof = c.match(/lsof\s+-iTCP:(\d+)/);
  if (lsof) return { verb: "Checked port", target: lsof[1], mono: true };
  const curl = c.match(/curl\s+[^|]*?https?:\/\/([^\s/'"]+)(\/[^\s|'"]*)?/);
  if (curl) return { verb: "Requested", target: `${curl[1]}${curl[2] || ""}`.slice(0, 80), mono: true };

  // Git
  if (/git\s+diff\b.*\|\s*wc\s+-l/.test(c)) return { verb: "Counted", target: "diff lines" };
  const gitDiff = c.match(/git\s+diff\s+([^\s|;]+)/);
  if (gitDiff) return { verb: "Diffed", target: gitDiff[1], mono: true };
  if (/^git\s+status\b/.test(c)) return { verb: "Checked", target: "git status" };
  if (/^git\s+log\b/.test(c)) return { verb: "Read", target: "the git log" };
  if (/^git\s+commit\b/.test(c)) return { verb: "Committed", target: "changes" };
  if (/^git\s+push\b/.test(c)) return { verb: "Pushed", target: "to the remote" };

  // Filesystem reads
  const cat = c.match(/^cat\s+([^\s|;]+)/);
  if (cat) return { verb: "Viewed", target: basename(cat[1]!) };
  const head = c.match(/^head\s+-n?\s*(\d+)\s+([^\s|;]+)/);
  if (head) return { verb: `Read the first ${head[1]} lines of`, target: basename(head[2]!) };
  const tail = c.match(/^tail\s+-n?\s*(\d+)\s+([^\s|;]+)/);
  if (tail) return { verb: `Read the last ${tail[1]} lines of`, target: basename(tail[2]!) };
  const sed = c.match(/sed\s+-n\s+['"]?([\d,]+)p['"]?\s+([^\s|;]+)/);
  if (sed) return { verb: `Read lines ${sed[1]!.replace(",", "–")} of`, target: basename(sed[2]!) };
  const ls = c.match(/^ls\s+(?:-[A-Za-z]+\s+)*([^\s|;]*)/);
  if (ls) return ls[1] ? { verb: "Listed", target: ls[1], mono: true } : { verb: "Listed", target: "the folder" };

  // Search
  const rg = c.match(/(?:^|&&\s*)(?:rg|grep)\s+(?:-[A-Za-z]+\s+)*['"]([^'"]+)['"]/);
  if (rg) return { verb: "Searched for", target: prettyPattern(rg[1]!), mono: true };
  const find = c.match(/^find\s+(\S+).*?-name\s+['"]?([^'"\s]+)/);
  if (find) return { verb: "Found", target: find[2], mono: true };

  // Docker / process
  if (/docker\s+ps\b/.test(c)) return { verb: "Listed", target: "containers" };
  if (/docker\s+inspect\b/.test(c)) return { verb: "Inspected", target: "a container" };
  if (/docker\s+(?:build|compose\s+up|run)\b/.test(c)) return { verb: "Ran", target: "docker" };

  // Python ad-hoc
  if (/python3?\s+-c\s+/.test(c) || /python3?\s+-?\s*<<\s*['"]?\w+/.test(c)) return { verb: "Ran", target: "a Python snippet" };

  // Activated venv chain → use whatever comes AFTER the activate
  const afterVenv = c.match(/\.\s+\.?\s*venv\/bin\/activate\s*&&\s*(.+)/);
  if (afterVenv && afterVenv[1]) return describeShellCommand(afterVenv[1].trim());

  // cd → describe what's after the cd
  const afterCd = c.match(/^cd\s+[^\s&;]+\s*&&\s*(.+)/);
  if (afterCd && afterCd[1]) return describeShellCommand(afterCd[1].trim());

  return null;
}

/** The command a shell step ran, as a reader wants it: no shell wrapper, no
 *  leading `cd <dir> &&`, no machine paths, first line only. */
export function shellCommandLine(raw: string): string {
  const cleaned = shortenFleetPath(stripShellWrapper(raw));
  const first = (cleaned.split("\n")[0] ?? "").trim();
  return first.replace(/^cd\s+[^\s&;]+\s*&&\s*/, "");
}

/** Strip directory portion of a path so the row stays scannable.
 *  "/Users/foo/bar/baz/qux.tsx" → "qux.tsx". Keeps short relative
 *  paths intact since those are already readable. */
function basename(p: string): string {
  const parts = p.split("/");
  return parts[parts.length - 1] || p;
}

/** Collapse Fleetify's machine-path noise inside ANY string (a shell command,
 *  a summary, a path) to its repo-relative form: everything up to and including
 *  `…/.fleetify-worktrees/<uuid>/` or `…/clones/<host>/<owner>/<repo>/` is
 *  dropped, so `find /Users/x/.fleetify-wt-97/clones/github.com/o/r/.fleetify-
 *  worktrees/<uuid>/app/models …` reads as `find app/models …`. */
export function shortenFleetPath(text: string): string {
  // Each pattern starts only where a word starts ((?<!\S)) and grows lazily to the marker, so it stays linear. The old
  // `\S*` tried every position of a word and scanned to its end: on a long run with no spaces (a base64 image an agent
  // read, 100 KB in one "word") that is ~10^10 steps, and a session holding a few of them froze the app for minutes.
  if (!/\.fleetify-worktrees\/|\/clones\//i.test(text)) return text;
  return text
    .replace(/(?<!\S)\S*?\/\.fleetify-worktrees\/[0-9a-f-]{8,}\//gi, "")
    .replace(/(?<!\S)\S*?\/clones\/[^/\s]+\/[^/\s]+\/[^/\s]+\//gi, "");
}

/** Turn a long absolute path into a clean, human-scannable one: strip the
 *  Fleetify worktree UUID segment and the `…/clones/<host>/<owner>/<repo>/`
 *  prefix so a cloned-repo file shows as `app/config.py` instead of a
 *  60-char machine path, then keep only the last few segments. Returns the
 *  directory part (dimmed) and the file name (highlighted) separately. */
export function prettyFilePath(full: string): { dir: string; name: string } {
  let p = full.replace(/\\/g, "/");
  // Drop a `.fleetify-worktrees/<uuid>/` segment (pure noise to the reader).
  p = p.replace(/\/\.fleetify-worktrees\/[0-9a-f-]{8,}\//i, "/");
  // Collapse a clone path down to the repo-relative part.
  const clone = p.match(/\/clones\/[^/]+\/[^/]+\/[^/]+\/(.+)$/);
  if (clone?.[1]) p = clone[1];
  const segs = p.split("/").filter(Boolean);
  const name = segs.pop() ?? p;
  // Keep at most the last 2 dirs; prefix "…/" when we trimmed deeper.
  let dirSegs = segs;
  let truncated = false;
  if (segs.length > 2) {
    dirSegs = segs.slice(-2);
    truncated = true;
  }
  const dir = dirSegs.length ? `${truncated ? "…/" : ""}${dirSegs.join("/")}/` : "";
  return { dir, name };
}

/** One step's line in parts (see RowParts). Examples:
 *    Bash       → "Searched for" "useState"   /   "Ran" "npm test"
 *    Edit       → "Edited" "config.py" +12 −3
 *    Read       → "Read" "main.tsx"
 *    WebSearch  → "Searched the web for" "sqlite WAL"
 *    TodoWrite  → "Updated the plan"
 */
export function rowParts(
  toolName: string,
  input: Record<string, unknown>,
  serverName?: (slug: string) => string,
): RowParts {
  // An attached server's tool: "staging · run_command" and its key
  // argument. Before the MCP branch, which would read it as a plain MCP
  // server, and the "command" one, which would drop the server.
  if (parseServerTool(toolName)) {
    const verb = humanizeToolName(toolName, serverName);
    const arg = [input?.command, input?.path, input?.pattern, input?.remote_path].find(
      (v): v is string => typeof v === "string" && v.length > 0,
    );
    if (!arg) return { verb };
    return { verb, target: (arg.split("\n")[0] ?? "").slice(0, 80), mono: true };
  }
  // The fleet dispatch tools agents write to each other with: the agent a
  // message went to, by its title when the id names a session here.
  if (/(^|__)send_message$/.test(toolName)) {
    const to = typeof input?.agent === "string" ? input.agent.trim() : "";
    if (!to) return { verb: "Sent a message" };
    const session = useAppStore.getState().sessions.find(s => s.id === to);
    return { verb: "Sent a message to", target: session?.title?.trim() || to };
  }
  if (/(^|__)list_agents$/.test(toolName)) return { verb: "Listed the agents" };
  // MCP tools (e.g. mcp__fleet_browser__read_page) get a friendly label —
  // "Browser read page" — plus a key arg, instead of the raw id. Handled
  // first so a browser-navigate's `url` doesn't fall into the "Fetched …" path.
  if (toolName.startsWith("mcp__")) {
    const label = humanizeToolName(toolName);
    const url = input?.url;
    if (typeof url === "string" && url) {
      try { return { verb: label, target: new URL(url).host, mono: true }; } catch { return { verb: label }; }
    }
    const sel = input?.selector;
    if (typeof sel === "string" && sel) return { verb: label, target: sel.slice(0, 40), mono: true };
    return { verb: label };
  }
  if ("command" in input) {
    const line = shellCommandLine(String(input.command));
    const described = describeShellCommand(line);
    if (described) return described;
    return line ? { verb: "Ran", target: line.slice(0, 160), mono: true } : { verb: "Ran a command" };
  }
  if ("file_path" in input) {
    const file = basename(String(input.file_path));
    if (toolName === "Edit" || toolName === "MultiEdit") {
      const oldText = String(input.old_string ?? "");
      const newText = String(input.new_string ?? "");
      return {
        verb: "Edited", target: file,
        add: newText ? newText.split("\n").length : 0,
        del: oldText ? oldText.split("\n").length : 0,
      };
    }
    if (toolName === "Write") {
      return { verb: "Wrote", target: file, add: String(input.content ?? "").split("\n").length };
    }
    if (toolName === "Read") return { verb: "Read", target: file };
    return { verb: "Opened", target: file };
  }
  if ("pattern" in input) {
    const pat = prettyPattern(String(input.pattern)).slice(0, 80);
    if (toolName === "Glob") return { verb: "Found files matching", target: pat, mono: true };
    return { verb: "Searched for", target: pat, mono: true };
  }
  if ("query" in input) {
    const q = String(input.query ?? "").trim();
    if (!q) return { verb: "Browsed the web" };  // Codex webSearch with action:other has no query
    return { verb: "Searched the web for", target: q.slice(0, 80) };
  }
  if ("url" in input) {
    const u = String(input.url);
    try { return { verb: "Fetched", target: new URL(u).host + new URL(u).pathname.replace(/\/$/, ""), mono: true }; }
    catch { return { verb: "Fetched", target: basename(u), mono: true }; }
  }
  if (toolName === "TodoWrite" || toolName === "TodoRead") return { verb: "Updated the plan" };
  if (toolName === "Agent" && "description" in input) {
    return { verb: "Dispatched", target: String(input.description).slice(0, 80) };
  }
  if ("prompt" in input) return { verb: String(input.prompt).slice(0, 90) };
  return { verb: `Used ${humanizeToolName(toolName || "a tool")}` };
}

/** One step as a single line of text: rowParts joined. */
export function rowSummary(
  toolName: string,
  input: Record<string, unknown>,
  serverName?: (slug: string) => string,
): string {
  const p = rowParts(toolName, input, serverName);
  const target = p.target ? (p.verb.endsWith("for") && !p.mono ? ` "${p.target}"` : ` ${p.target}`) : "";
  const stats = p.add || p.del ? `  +${p.add ?? 0}${p.del !== undefined ? ` -${p.del}` : ""}` : "";
  return `${p.verb}${target}${stats}`;
}

export function getToolMeta(toolName: string, toolKind?: string): { icon: React.ReactNode; color: string; verb: string } {
  // Claude tools — keyed by tool_name
  const claudeTools: Record<string, { icon: React.ReactNode; color: string; verb: string }> = {
    Bash:      { icon: <Terminal size={11} />,     color: "var(--c-med)",          verb: "Run"    },
    Read:      { icon: <FileText size={11} />,     color: "var(--c-ghost)",        verb: "Read"   },
    Edit:      { icon: <Pencil size={11} />,       color: "rgba(96,165,250,0.65)", verb: "Edit"   },
    Write:     { icon: <FileText size={11} />,     color: "rgba(96,165,250,0.65)", verb: "Write"  },
    Glob:      { icon: <FolderSearch size={11} />, color: "var(--c-ghost)",        verb: "Glob"   },
    Grep:      { icon: <Search size={11} />,       color: "var(--c-ghost)",        verb: "Search" },
    Agent:     { icon: <Cpu size={11} />,          color: "rgba(251,146,60,0.65)", verb: "Agent"  },
    WebFetch:  { icon: <Globe size={11} />,        color: "var(--c-ghost)",        verb: "Fetch"  },
    WebSearch: { icon: <Globe size={11} />,        color: "var(--c-ghost)",        verb: "Web"    },
    TodoWrite: { icon: <CheckSquare size={11} />,  color: "var(--c-ghost)",        verb: "Tasks"  },
    TodoRead:  { icon: <CheckSquare size={11} />,  color: "var(--c-ghost)",        verb: "Tasks"  },
  };
  if (claudeTools[toolName]) return claudeTools[toolName];

  // The fleet dispatch tools that let agents write to each other, under
  // whatever prefix the agent gives them (`mcp__fleet_dispatch__send_message`
  // in Claude Code).
  if (/(^|__)send_message$/.test(toolName)) return { icon: <MessagesSquare size={11} />, color: "var(--c-ghost)", verb: "Message" };
  if (/(^|__)list_agents$/.test(toolName)) return { icon: <Users size={11} />, color: "var(--c-ghost)", verb: "Agents" };

  // Fleetify agentic catalog — snake_case tool names emitted by the
  // shared `crates/fleetify-backend/src/agentic/` executor when an
  // HTTP-provider session is dispatched through `drive_agentic_loop`.
  // Names map 1:1 to the same icons / verbs as Claude's PascalCase
  // equivalents above so a user moving between providers sees the same
  // visual vocabulary.
  const agenticTools: Record<string, { icon: React.ReactNode; color: string; verb: string }> = {
    read_file:   { icon: <FileText size={11} />,     color: "var(--c-ghost)",        verb: "Read"   },
    edit_file:   { icon: <Pencil size={11} />,       color: "rgba(96,165,250,0.65)", verb: "Edit"   },
    write_file:  { icon: <FileText size={11} />,     color: "rgba(96,165,250,0.65)", verb: "Write"  },
    list_dir:    { icon: <FolderSearch size={11} />, color: "var(--c-ghost)",        verb: "List"   },
    grep:        { icon: <Search size={11} />,       color: "var(--c-ghost)",        verb: "Search" },
    glob:        { icon: <FolderSearch size={11} />, color: "var(--c-ghost)",        verb: "Glob"   },
    run_command: { icon: <Terminal size={11} />,     color: "var(--c-med)",          verb: "Run"    },
  };
  if (agenticTools[toolName]) return agenticTools[toolName];
  // An attached server's tools read as their local counterparts, so a
  // group says "ran 2 commands"; a transfer moves a file.
  const server = parseServerTool(toolName);
  if (server) {
    if (server.tool === "upload" || server.tool === "download") {
      return { icon: <MoveHorizontal size={11} />, color: "var(--c-ghost)", verb: "Move" };
    }
    const meta = agenticTools[server.tool];
    if (meta) return meta;
  }

  // Gemini tools — keyed by ACP `kind`
  const kindMap: Record<string, { icon: React.ReactNode; color: string; verb: string }> = {
    read:    { icon: <FileText size={11} />,        color: "var(--c-ghost)",        verb: "Read"   },
    edit:    { icon: <Pencil size={11} />,          color: "rgba(96,165,250,0.65)", verb: "Edit"   },
    execute: { icon: <Terminal size={11} />,        color: "var(--c-med)",          verb: "Run"    },
    search:  { icon: <Search size={11} />,          color: "var(--c-ghost)",        verb: "Search" },
    fetch:   { icon: <Globe size={11} />,           color: "var(--c-ghost)",        verb: "Fetch"  },
    move:    { icon: <MoveHorizontal size={11} />,  color: "var(--c-ghost)",        verb: "Move"   },
    delete:  { icon: <Trash2 size={11} />,          color: "rgba(239,68,68,0.65)",  verb: "Delete" },
    think:   { icon: <Brain size={11} />,           color: "rgba(142,117,178,0.65)",verb: "Think"  },
    other:   { icon: <Wrench size={11} />,          color: "var(--c-ghost)",        verb: "Tool"   },
  };
  if (toolKind && kindMap[toolKind]) return kindMap[toolKind];

  // Fallback
  return { icon: <ChevronRight size={11} />, color: "var(--c-ghost)", verb: toolName || "Tool" };
}
