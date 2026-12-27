#!/usr/bin/env node
// Records what the React UI's logic answers, so the Rust port of it can be
// held to the same answers (docs/native/README.md, rule 2).
//
//   node scripts/native/parity-fixtures.mjs           write the fixtures
//   node scripts/native/parity-fixtures.mjs --check   fail if they are out of date
//
// The Rust tests read the files from the crates' tests/fixtures/.

import fs from "node:fs";
import path from "node:path";
import { openRenderer, repoRoot } from "./parity/renderer.mjs";
import { installBrowser } from "./parity/browser.mjs";
import * as chat from "./parity/chat.mjs";
import * as content from "./parity/content.mjs";
import * as fleet from "./parity/fleet.mjs";
import * as sessions from "./parity/sessions.mjs";

const AREAS = [content, fleet, sessions, chat];
const check = process.argv.includes("--check");

/** One case a line, so a change shows which case it changed. */
const format = cases => `[\n${cases.map(c => JSON.stringify(c)).join(",\n")}\n]\n`;

installBrowser();
const renderer = await openRenderer();
const stale = [];
try {
  for (const area of AREAS) {
    for (const [name, cases] of Object.entries(await area.record(renderer))) {
      const file = path.join(repoRoot, "crates", area.crate, "tests/fixtures", `${name}.json`);
      const text = format(cases);
      if (check) {
        const had = fs.existsSync(file) ? fs.readFileSync(file, "utf8") : null;
        if (had?.replaceAll("\r\n", "\n") !== text) stale.push(path.relative(repoRoot, file));
        continue;
      }
      fs.mkdirSync(path.dirname(file), { recursive: true });
      fs.writeFileSync(file, text);
      console.log(`${path.relative(repoRoot, file)}: ${cases.length} cases, ${Math.round(text.length / 1024)} KB`);
    }
  }
} finally {
  await renderer.close();
}
if (stale.length) {
  console.error(`Out of date, run node scripts/native/parity-fixtures.mjs:\n  ${stale.join("\n  ")}`);
  process.exitCode = 1;
}
