/** Text for Fleet's quiet lines: markdown marks taken out, model ids said the way people say them. */
import { CLI_MODEL_LABELS } from "@/lib/picker-groups";
import { stripStreamingTokens } from "@/components/chat/message/directive-text";

/** Text without markdown marks, for one quiet line: **bold**, `code`, # headings, list bullets, [links](…). */
export const plain = (s: string) => s
  .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
  .replace(/(\*\*|__|`)/g, "")
  .replace(/^#+\s*/gm, "")
  .replace(/^\s*[-*]\s+/gm, "")
  .trim();

/** A reply's gist, for the one line Fleet speaks in: its last paragraph of prose (where it says what it did, or asks),
 *  without markdown marks; tables and code are left out, and `more` says there is more to read than the line.
 *  Fleet's directives come out first: a reply that ends on its question block (`[[ASK]]…[[/ASK]]`) or on a
 *  spawn would otherwise give that block, raw, as its last paragraph. */
export function gist(md: string): { text: string; more: boolean } {
  const paras: string[][] = [[]];
  let fence = false, more = false;
  for (const raw of stripStreamingTokens(md).split("\n")) {
    const line = raw.trim();
    if (line.startsWith("```")) { fence = !fence; more = true; continue; }
    if (fence || line.startsWith("|")) { more = true; continue; }
    if (!line) { if (paras[paras.length - 1]!.length) paras.push([]); continue; }
    paras[paras.length - 1]!.push(line);
  }
  const prose = paras.filter(p => p.length);
  return { text: plain(prose[prose.length - 1]?.join(" ") ?? ""), more: more || prose.length > 1 };
}

/** A model id as people say it: claude-sonnet-5-5 → Sonnet 5.5, gpt-5.3-codex → GPT-5.3 Codex. */
export function modelName(id: string | null | undefined): string {
  if (!id) return "";
  const known = CLI_MODEL_LABELS[id];
  if (known) return known;
  const words = id.replace(/^claude-/, "").replace(/-(\d+)-(\d+)(?=$|-)/, " $1.$2").split(/[-\s]+/);
  return words.map(w => (/^gpt/i.test(w) ? w.toUpperCase() : w.charAt(0).toUpperCase() + w.slice(1))).join(" ").replace(/^GPT (\d)/, "GPT-$1");
}

const fileOf = (p: string) => p.split("/").filter(Boolean).pop() ?? p;
/** A tool call in words, as a person would say what the agent is doing: "Searching the code", "Running tests",
 *  "Editing auth.ts". Never the raw command line: what a shell command is for is read from it. */
export function inWords(e: { name: string; input: Record<string, unknown> }): string {
  const n = e.name.toLowerCase(), i = e.input;
  const file = typeof (i.file_path ?? i.path ?? i.notebook_path) === "string" ? fileOf(String(i.file_path ?? i.path ?? i.notebook_path)) : "";
  if (/^(read|notebookread|view)/.test(n)) return file ? `Reading ${file}` : "Reading files";
  if (/^write|^create/.test(n)) return file ? `Writing ${file}` : "Writing a file";
  if (/^(edit|multiedit|notebookedit|str_replace)/.test(n)) return file ? `Editing ${file}` : "Editing a file";
  if (/^(grep|glob|ls|search|find)/.test(n)) return "Searching the code";
  if (/^websearch/.test(n)) return "Searching the web";
  if (/^(webfetch|fetch|browse)/.test(n)) return "Reading a web page";
  if (/^(task|agent|dispatch)/.test(n)) return "Working with a helper agent";
  if (/^(todowrite|todo)/.test(n)) return "Planning";
  if (/^(bash|shell|exec|run|terminal)/.test(n)) {
    // the command itself, without the cd and env set-up in front of it
    const cmd = String(i.command ?? "").split(/&&|;|\|\|/).map(x => x.trim()).filter(x => x && !/^(cd|export|source|set)\b/.test(x)).join(" ").replace(/^(\w+=\S+\s+)+/, "");
    const has = (re: RegExp) => re.test(cmd);
    if (has(/\b(test|tests|jest|vitest|pytest|mocha|playwright|cypress)\b|cargo test|go test/)) return "Running tests";
    if (has(/\b(lint|eslint|clippy|prettier|fmt|tsc|typecheck|mypy|ruff)\b/)) return "Checking the code";
    if (has(/\b(build|webpack|bundle|compile|make)\b/)) return "Building";
    if (has(/\b(install|add|ci)\b/) && has(/\b(npm|pnpm|yarn|bun|pip|cargo|brew|apt|gem|go)\b/)) return "Installing packages";
    if (has(/^git\b|\bgh\b/)) return has(/\b(commit|push|merge|rebase|pr)\b/) ? "Committing and pushing" : "Looking at git";
    if (has(/\b(rg|grep|ag|ack|fd)\b/)) return "Searching the code";
    if (has(/\b(curl|wget|http)\b/)) return "Calling the network";
    if (has(/\b(dev|serve|start|run)\b/) && has(/\b(npm|pnpm|yarn|bun|cargo|python|node)\b/)) return "Running the app";
    if (has(/^(ls|find|cat|head|tail|tree|pwd|wc|file|stat)\b/)) return "Looking through files";
    if (has(/^(rm|mv|cp|mkdir|touch|chmod)\b/)) return "Moving files around";
    return "Running a command";
  }
  return e.name;
}

/** A search query as typed, without the control characters a shortcut can slip into a field: macOS
 *  turns ⌘K in a focused field into a vertical tab (U+000B), which shows as a crossed box. */
export function cleanQuery(s: string): string {
  // eslint-disable-next-line no-control-regex
  return s.replace(/[\u0000-\u001f\u007f]/g, "");
}
