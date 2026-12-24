#!/usr/bin/env node
/**
 * Writes the icons and agent logos the GPUI app ships, from the same places
 * the React UI takes them: `lucide-react` and `ui/src/components/ui/agent-icons`.
 *
 *     npm ci
 *     node scripts/native/gpui-icons.mjs
 *
 * An icon is written with Lucide's own stroke width of 2; the app sets another
 * one while it loads the file (apps/gpui/src/assets.rs). The logos the React UI
 * draws in its own code (`provider-logo.tsx`) are in `assets/logos/drawn`,
 * written by hand.
 */
import { copyFileSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const lucide = join(root, "node_modules/lucide-react");
const logos = join(root, "ui/src/components/ui/agent-icons");
const out = join(root, "apps/gpui/assets");

/** The Lucide icons the app draws, by their file names there. */
const ICONS = [
  "arrow-up-right", "check", "chevron-down", "chevron-left", "chevron-right",
  "chevrons-up-down", "circle-question-mark", "ellipsis", "library", "log-out",
  "message-circle", "message-square", "minus", "monitor", "moon", "network",
  "panel-left", "pin", "pin-off", "plus", "repeat", "search", "settings",
  "sliders-horizontal", "square", "store", "sun", "user-round", "workflow", "x",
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

mkdirSync(join(out, "logos"), { recursive: true });
for (const name of readdirSync(logos)) copyFileSync(join(logos, name), join(out, "logos", name));
console.log(`${ICONS.length} icons, ${readdirSync(logos).length} logos`);
