// Collects what colours code: the grammars and the two themes that the app's
// React UI uses with Shiki (ui/src/lib/shiki.ts), in one file for
// fleetify-content. Run it again after an update of Shiki:
//
//   node scripts/native/code-grammars.mjs
//
// The grammars come from `@shikijs/langs` (MIT), which has the licence of each
// in its own package `tm-grammars`; the themes from `@shikijs/themes` (MIT).
import { copyFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const out = join(root, "crates/fleetify-content/assets/code.json.gz");

/** The languages that `ui/src/lib/shiki.ts` loads. */
const LANGUAGES = [
  "shellscript", "typescript", "tsx", "javascript", "jsx", "python", "rust", "go", "ruby", "java",
  "kotlin", "swift", "c", "cpp", "csharp", "php", "json", "json5", "jsonc", "yaml", "toml",
  "markdown", "mdx", "css", "scss", "html", "xml", "sql", "graphql", "vue", "svelte", "ini", "lua",
  "docker",
];

const load = async (path) => (await import(pathToFileURL(join(root, "node_modules", path)))).default;

const grammars = new Map();
for (const language of LANGUAGES) {
  // Each comes with those that it has in it.
  for (const grammar of await load(`@shikijs/langs/dist/${language}.mjs`)) {
    grammars.set(grammar.name, grammar);
  }
}

const theme = async (name) => {
  const { colors, tokenColors } = await load(`@shikijs/themes/dist/${name}.mjs`);
  const rules = tokenColors
    .filter(({ scope }) => scope)
    .map(({ scope, settings: { foreground, fontStyle } }) => ({
      scope: [scope].flat(),
      foreground,
      fontStyle,
    }));
  return { foreground: colors["editor.foreground"], rules };
};

const all = {
  grammars: [...grammars.values()].map(
    ({ name, scopeName, aliases, patterns, repository, injections, injectionSelector, injectTo }) => ({
      name, scopeName, aliases, patterns, repository, injections, injectionSelector, injectTo,
    }),
  ),
  dark: await theme("github-dark"),
  light: await theme("github-light"),
};
const packed = gzipSync(JSON.stringify(all), { level: 9 });
// No system's name in the header: the file is the same wherever it is made.
packed[9] = 0xff;
writeFileSync(out, packed);
copyFileSync(join(root, "node_modules/@shikijs/langs/LICENSE"), join(dirname(out), "LICENSE-shiki"));
console.log(`${grammars.size} grammars, ${packed.length} bytes`);
