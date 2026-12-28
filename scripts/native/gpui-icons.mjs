#!/usr/bin/env node
/**
 * Writes the icons and agent logos the GPUI app ships, from the same places
 * the React UI takes them: `lucide-react`, and `agent-icons` and `router-icons`
 * in `ui/src/components/ui`. The brands of MCP servers come from
 * `ui/src/lib/brand-icons.ts`.
 *
 *     npm ci
 *     node scripts/native/gpui-icons.mjs
 *
 * An icon is written with Lucide's own stroke width of 2; the app sets another
 * one while it loads the file (apps/gpui/src/assets.rs). `github.svg`, which
 * Lucide no longer has, is written by hand after
 * `ui/src/components/brand/github-icon.ts`. The logos the React UI
 * draws in its own code (`provider-logo.tsx`, `logo-mark.tsx`) are in `assets/logos/drawn`,
 * written by hand.
 */
import { copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const lucide = join(root, "node_modules/lucide-react");
/** Where the logos are, by the folder of `assets/logos` they go to. */
const LOGOS = { "": "agent-icons", routers: "router-icons" };
const out = join(root, "apps/gpui/assets");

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

mkdirSync(join(out, "icons"), { recursive: true });
for (const name of ICONS) {
  const file = pathToFileURL(join(lucide, `dist/esm/icons/${name}.mjs`));
  const { __iconData } = await import(file);
  const shapes = __iconData.node.map(([tag, values]) => `<${tag}${attributes(values)}/>`);
  writeFileSync(
    join(out, "icons", `${name}.svg`),
    `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${shapes.join("")}</svg>\n`,
  );
}
copyFileSync(join(lucide, "LICENSE"), join(out, "icons/LICENSE"));

let count = 0;
for (const [to, from] of Object.entries(LOGOS)) {
  const logos = join(root, "ui/src/components/ui", from);
  mkdirSync(join(out, "logos", to), { recursive: true });
  for (const name of readdirSync(logos)) {
    copyFileSync(join(logos, name), join(out, "logos", to, name));
    count += 1;
  }
}

/** The brands of MCP servers, from Simple Icons (CC0). */
const brands = readFileSync(join(root, "ui/src/lib/brand-icons.ts"), "utf8");
mkdirSync(join(out, "logos/brands"), { recursive: true });
for (const [, name, path] of brands.matchAll(/^export const si(\w+): BrandIcon = .* path: "([^"]+)" \};$/gm)) {
  writeFileSync(
    join(out, "logos/brands", `${name.toLowerCase()}.svg`),
    `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="${path}"/></svg>\n`,
  );
  count += 1;
}
console.log(`${ICONS.length} icons, ${count} logos`);
