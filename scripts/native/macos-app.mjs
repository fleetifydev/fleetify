#!/usr/bin/env node
// Builds the SwiftUI app, and runs it. Needs a Mac with Xcode and XcodeGen
// (docs/native/README.md#running-the-macos-app).
//
//   npm run dev:macos               # build it and run it
//   npm run dev:macos -- 17         # the same, in development slot 17
//   npm run build:macos             # only build it
//   npm run build:macos -- --release
//
// Development instances run next to each other and next to an installed
// Fleetify: each slot has a port, 8865 + slot, and a folder,
// ~/.fleetify-native-<slot>. The slot comes from the worktree's name, as for
// `npm run dev:tauri:wt`, and is 0 in the main checkout
// (docs/native/adr/0003-process-model.md).
//
// Without a sign-in, unless FLEETIFY_NOAUTH=0 is set. A release build isn't run:
// it has no such mode, and can't be signed for others here.

import os from "node:os";
import path from "node:path";
import { parseArgs } from "node:util";

import { resolveSlot } from "../dev-tauri-env.mjs";
import { buildCore, run } from "./macos-core.mjs";

const app = path.resolve(import.meta.dirname, "../../apps/macos");

/** Builds the app and returns the path of its bundle. */
function build(options) {
  const configuration = options.release ? "Release" : "Debug";
  const products = path.join(app, "build/xcode");
  buildCore(options);
  run("xcodegen", ["generate", "--spec", path.join(app, "project.yml")]);
  run("xcodebuild", [
    ...["-project", path.join(app, "Fleetify.xcodeproj"), "-scheme", "Fleetify", "-configuration", configuration],
    ...["-destination", options.release ? "generic/platform=macOS" : `platform=macOS,arch=${process.arch === "x64" ? "x86_64" : "arm64"}`],
    ...["-derivedDataPath", products, "-quiet", "build"],
  ]);
  return path.join(products, "Build/Products", configuration, "Fleetify.app");
}

/** The environment of development slot `slot`. */
function slotEnv(slot) {
  return {
    ...process.env,
    FLEETIFY_HOME: path.join(os.homedir(), `.fleetify-native-${slot}`),
    FLEETIFY_BACKEND_PORT: String(8865 + slot),
    FLEETIFY_NOAUTH: process.env.FLEETIFY_NOAUTH ?? "1",
  };
}

try {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      "build-only": { type: "boolean" },
      release: { type: "boolean" },
      entry: { type: "string" },
      "manifest-path": { type: "string" },
    },
  });
  if (values.release && !values["build-only"]) throw new Error("--release goes with `npm run build:macos`");
  const { slot, source } = resolveSlot(positionals, "dev:macos");
  const bundle = build({ release: values.release, entry: values.entry, manifestPath: values["manifest-path"] });
  if (values["build-only"]) {
    console.log(`[macos-app] built ${bundle}`);
  } else {
    const env = slotEnv(slot);
    console.log(`[macos-app] slot ${slot} (${source}): port ${env.FLEETIFY_BACKEND_PORT}, ${env.FLEETIFY_HOME}`);
    run(path.join(bundle, "Contents/MacOS/Fleetify"), [], { env });
  }
} catch (error) {
  console.error(`[macos-app] ${error.message}`);
  process.exitCode = 1;
}
