/**
 * Offline defaults guard.
 *
 * A first launch that can't reach the model catalog takes its models from
 * defaults built into the app. The embedded catalog snapshot
 * (crates/fleetify-backend/assets/models-snapshot.json) supplies per-model
 * effort, not those model lists, but it records each provider's catalog
 * default. This test holds the built-in defaults to it:
 *
 * - Claude Code: the model picker's own list (fleetify-viewmodel's
 *   agents/models.rs), the label in the introduction to a new session
 *   (chat/introduction.rs) and the /compact summariser (compactor.rs);
 * - Anthropic API: the first model of its built-in list (catalog/models.rs).
 *
 * Refreshing the snapshot (docs/REMOTE_MODEL_CATALOG.md §3) fails this test
 * until those follow. Only the default moves: earlier defaults keep their
 * labels for the sessions that still use them.
 *
 *   node --test scripts/ci/offline-defaults.test.mjs
 */
import { describe, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));

/** A file in the repository, as text. */
const repoFile = (path) => readFileSync(join(ROOT, path), "utf8").replace(/\r\n/g, "\n");

const snapshot = JSON.parse(repoFile("crates/fleetify-backend/assets/models-snapshot.json"));

/** The models a provider's snapshot entry flags as its default. */
const defaultsOf = (provider) => snapshot.providers[provider]?.models.filter((m) => m.default) ?? [];

const claudeCodeDefaults = defaultsOf("claude-code");
const snapshotDefault = claudeCodeDefaults[0] ?? { id: "(no claude-code default)", label: "" };

describe("the built-in Claude Code default matches the catalog snapshot", () => {
  test("the snapshot flags exactly one Claude Code default", () => {
    assert.equal(snapshot.schemaVersion, 1);
    assert.equal(claudeCodeDefaults.length, 1);
  });

  test("the picker's own list has it, by its name, and flags it as the default", () => {
    const models = repoFile("crates/fleetify-viewmodel/src/agents/models.rs");
    const list = /\n {8}"claude-code",\n {8}"Claude Code",\n {8}&\[([\s\S]*?)\n {8}\],/.exec(models)?.[1] ?? "";
    const known = new Map([...list.matchAll(/known\("([^"]+)", "([^"]+)"/g)].map(([, id, label]) => [id, label]));
    assert.equal(known.get(snapshotDefault.id), snapshotDefault.label);
    const flagged = /is_default: matches!\(model\.id, ([^)]*)\)/.exec(models)?.[1] ?? "";
    const ids = [...flagged.matchAll(/"([^"]+)"/g)].map(([, id]) => id);
    assert.deepEqual(ids.filter((id) => known.has(id)), [snapshotDefault.id]);
  });

  test("the introduction to a new session has a label for it", () => {
    const introduction = repoFile("crates/fleetify-viewmodel/src/chat/introduction.rs");
    assert.ok(
      introduction.includes(`"${snapshotDefault.id}" => "${snapshotDefault.label}",`),
      `introduction.rs names no ${snapshotDefault.id}`,
    );
  });

  test("the /compact summariser runs it", () => {
    const compactor = repoFile("crates/fleetify-backend/src/services/compactor.rs");
    const model = /const SUMMARIZER_MODEL: &str = "([^"]+)";/.exec(compactor)?.[1];
    assert.equal(model, snapshotDefault.id, "SUMMARIZER_MODEL in compactor.rs");
  });
});

describe("the built-in Anthropic API default matches the catalog snapshot", () => {
  test("the Anthropic API's built-in list starts with the snapshot's anthropic default", () => {
    const anthropicDefaults = defaultsOf("anthropic");
    assert.equal(anthropicDefaults.length, 1);
    const catalog = repoFile("crates/fleetify-backend/src/providers/catalog/models.rs");
    const list = /const ANTHROPIC_API_MODELS: &\[ModelSpec\] = &\[([\s\S]*?)\n\];/.exec(catalog)?.[1] ?? "";
    const first = /id: "([^"]+)"/.exec(list)?.[1];
    assert.equal(first, anthropicDefaults[0]?.id, "first model of ANTHROPIC_API_MODELS in catalog/models.rs");
  });
});
