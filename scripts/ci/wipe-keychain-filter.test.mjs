/**
 * Tests for scripts/wipe/keychain-filter.mjs, which says which credentials
 * `npm run wipe` takes for Fleetify's.
 *
 *   node --test scripts/ci/wipe-keychain-filter.test.mjs
 */
import { describe, test } from "node:test";
import assert from "node:assert/strict";

import {
  isFleetifyKeychainTarget,
  parseMacKeychainDump,
  parseSecretToolDump,
} from "../wipe/keychain-filter.mjs";

describe("isFleetifyKeychainTarget", () => {
  test("matches the legacy Fleetify service", () => {
    assert.equal(isFleetifyKeychainTarget("Fleetify"), true);
  });
  test("matches Fleetify-GitHub", () => {
    assert.equal(isFleetifyKeychainTarget("Fleetify-GitHub"), true);
  });
  test("matches Fleetify-Provider-<id> (the bug)", () => {
    assert.equal(isFleetifyKeychainTarget("Fleetify-Provider-anthropic"), true);
    assert.equal(isFleetifyKeychainTarget("Fleetify-Provider-openai"), true);
    assert.equal(isFleetifyKeychainTarget("Fleetify-Provider-antigravity-sdk"), true);
  });
  test("matches Fleetify/<user> keyring-crate form", () => {
    assert.equal(isFleetifyKeychainTarget("Fleetify/jackson"), true);
  });
  test("strips the LegacyGeneric:target= wrapper Windows uses", () => {
    assert.equal(isFleetifyKeychainTarget("LegacyGeneric:target=Fleetify-Provider-anthropic"), true);
  });
  test("rejects unrelated targets", () => {
    assert.equal(isFleetifyKeychainTarget("Microsoft_Office"), false);
    assert.equal(isFleetifyKeychainTarget("github.com"), false);
    assert.equal(isFleetifyKeychainTarget(""), false);
  });
  test("rejects substrings that aren't Fleetify-anchored", () => {
    assert.equal(isFleetifyKeychainTarget("NotFleetify"), false);
    assert.equal(isFleetifyKeychainTarget("something/Fleetify"), false);
  });
});

describe("parseMacKeychainDump", () => {
  test("returns every Fleetify* svce value, deduped", () => {
    const dump = [
      `"svce"<blob>="Fleetify"`,
      `"acct"<blob>="jackson"`,
      `"svce"<blob>="Fleetify-Provider-anthropic"`,
      `"svce"<blob>="iCloud"`,
      `"svce"<blob>="Fleetify-Provider-anthropic"`,
    ].join("\n");
    assert.deepEqual(parseMacKeychainDump(dump), [
      "Fleetify",
      "Fleetify-Provider-anthropic",
    ]);
  });
  test("returns an empty array when nothing matches", () => {
    assert.deepEqual(parseMacKeychainDump('"svce"<blob>="iCloud"'), []);
  });
});

describe("parseSecretToolDump", () => {
  test("returns every Fleetify* service attribute, deduped", () => {
    const dump = [
      `[/org/freedesktop/secrets/collection/login/1]`,
      `attribute.service = Fleetify`,
      `attribute.account = jackson`,
      ``,
      `[/org/freedesktop/secrets/collection/login/2]`,
      `attribute.service = Fleetify-Provider-openai`,
      ``,
      `[/org/freedesktop/secrets/collection/login/3]`,
      `attribute.service = Fleetify`,
      ``,
      `[/org/freedesktop/secrets/collection/login/4]`,
      `attribute.service = unrelated`,
    ].join("\n");
    assert.deepEqual(parseSecretToolDump(dump), [
      "Fleetify",
      "Fleetify-Provider-openai",
    ]);
  });
  test("returns an empty array when nothing matches", () => {
    assert.deepEqual(parseSecretToolDump("attribute.service = unrelated"), []);
  });
});
