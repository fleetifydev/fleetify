#!/usr/bin/env node
/**
 * Writes the icons that both native apps ship, into `apps/gpui/assets/icons`,
 * from `lucide-react`.
 *
 *     npm ci
 *     node scripts/native/gpui-icons.mjs
 *
 * An icon is written with Lucide's own stroke width of 2; the app sets another
 * one while it loads the file (apps/gpui/src/assets.rs). `github.svg`, which
 * Lucide no longer has, is written by hand.
 *
 * Nothing writes the logos in `apps/gpui/assets/logos`: those of the agents and
 * the routers, many of which came from LobeHub's icons, those in `drawn`, which
 * are written by hand, and the marks of MCP servers in `brands`, which are from
 * Simple Icons 16.40.0 (simpleicons.org, CC0-1.0).
 */
import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const lucide = join(root, "node_modules/lucide-react");
const out = join(root, "apps/gpui/assets/icons");

/** The Lucide icons the app draws, by their file names there. */
const ICONS = [
  "activity", "apple", "arrow-down-wide-narrow", "arrow-left", "arrow-right",
  "arrow-right-left",
  "arrow-up",
  "arrow-up-right", "at-sign", "beer", "book-bookmark", "book-open", "bookmark",
  "bookmark-check", "bot", "box", "braces", "brain", "bug", "cable", "chart-column",
  "chart-no-axes-column",
  "check", "chevron-down", "chevron-left", "chevron-right", "chevron-up", "chevrons-down-up",
  "chevrons-up-down",
  "circle", "circle-arrow-down", "circle-check", "circle-check-big", "circle-exclamation-point", "circle-question-mark",
  "circle-slash", "circle-stop", "circle-x", "clipboard", "clock", "clock-3", "cloud", "code-xml", "coffee", "cog", "command", "container",
  "copy", "corner-down-left", "cpu", "database", "download", "ellipsis",
  "ellipsis-vertical", "external-link", "eye", "eye-off", "file", "file-archive",
  "file-braces", "file-braces-corner", "file-code", "file-code-corner", "file-diff", "file-pen", "file-plus",
  "file-question-mark", "file-text", "film", "flask-conical", "folder", "folder-git-2",
  "folder-input", "folder-open", "folder-plus", "folder-search", "folder-tree",
  "funnel", "gauge", "gem", "git-branch", "git-fork", "git-merge", "git-pull-request", "git-pull-request-draft", "globe",
  "hammer", "hard-drive", "hash", "hexagon", "hourglass", "image", "inbox", "info", "key-round",
  "laptop", "layers", "layout-grid", "layout-template", "library", "lightbulb", "link", "link-horizontal", "list", "list-checks", "list-plus", "list-todo",
  "loader-circle", "locate", "lock", "log-in", "log-out", "message-circle",
  "message-square", "message-square-text", "messages-square", "mic", "minimize-2", "minus",
  "monitor", "moon", "mouse-pointer-2", "network", "notebook-pen", "octagon-x", "package",
  "package-open", "palette", "panel-left", "panel-right", "paperclip", "pencil", "pencil-line", "pin",
  "pin-off", "play", "plug", "plus", "power", "radio", "refresh-cw", "repeat", "replace",
  "rotate-ccw", "rotate-ccw-clock", "rotate-cw", "route",
  "scan-eye", "scissors", "scroll-text", "search", "search-code", "send", "server", "settings",
  "settings-2", "share", "share-2", "shield", "shield-check", "shield-exclamation-point",
  "ship", "slash", "sliders-horizontal", "smartphone", "sparkles", "star", "sticky-note", "code", "file-image", "arrows-to-axis-dashed-horizontal", "square", "square-mouse-pointer",
  "square-terminal", "store", "sun", "terminal", "text-search", "timer", "trash",
  "triangle-exclamation-point", "type", "undo-2", "upload", "user", "user-round", "variable", "volume-2",
  "wand-sparkles", "webhook", "workflow", "wrench", "x", "zap",
];

const attributes = (values) =>
  Object.entries(values)
    .filter(([name]) => name !== "key")
    .map(([name, value]) => ` ${name}="${value}"`)
    .join("");

mkdirSync(out, { recursive: true });
for (const name of ICONS) {
  const file = pathToFileURL(join(lucide, `dist/esm/icons/${name}.mjs`));
  const { __iconData } = await import(file);
  const shapes = __iconData.node.map(([tag, values]) => `<${tag}${attributes(values)}/>`);
  writeFileSync(
    join(out, `${name}.svg`),
    `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${shapes.join("")}</svg>\n`,
  );
}
copyFileSync(join(lucide, "LICENSE"), join(out, "LICENSE"));
console.log(`${ICONS.length} icons`);
