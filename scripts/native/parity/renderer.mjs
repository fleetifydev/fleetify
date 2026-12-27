// Loads modules of the React renderer in Node, so their results can be
// recorded. Vite compiles them as it does for the app: the `@` alias and
// TypeScript, with no browser behind it.

import path from "node:path";
import { createServer } from "vite";

export const repoRoot = path.resolve(import.meta.dirname, "../../..");
const ui = path.join(repoRoot, "ui");

/** @returns {Promise<{ load(file: string): Promise<any>, close(): Promise<void> }>} */
export async function openRenderer() {
  const server = await createServer({
    configFile: false,
    envFile: false,
    root: ui,
    appType: "custom",
    logLevel: "error",
    cacheDir: path.join(repoRoot, "node_modules/.vite-native-parity"),
    resolve: {
      alias: [
        { find: "@", replacement: path.join(ui, "src") },
        { find: /^react-dom$/, replacement: path.join(import.meta.dirname, "react-dom.mjs") },
      ],
    },
    define: { __APP_VERSION__: JSON.stringify("0.0.0") },
    optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, hmr: false, watch: null, ws: false },
  });
  return {
    load: file => server.ssrLoadModule(`/src/${file}`),
    close: () => server.close(),
  };
}

/** Random numbers that are the same on every run (mulberry32). */
export function seeded(seed) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const int = (lo, hi) => lo + Math.floor(next() * (hi - lo + 1));
  return {
    next,
    int,
    chance: p => next() < p,
    pick: list => list[int(0, list.length - 1)],
  };
}
