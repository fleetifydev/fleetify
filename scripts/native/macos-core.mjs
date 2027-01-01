#!/usr/bin/env node
// Builds what the SwiftUI app takes from the Rust side
// (docs/native/adr/0005-swift-bridge.md). Needs a Mac with Xcode.
//
//   node scripts/native/macos-core.mjs             # debug, for this Mac only
//   node scripts/native/macos-core.mjs --release   # release, Apple silicon and Intel
//
// It writes to apps/macos/build, which isn't committed:
//
//   FleetifyCore/    a Swift package: the core as an XCFramework, and its Swift
//   sidecars/        the MCP servers that go into the app
//   App.xcconfig     the version and the oldest macOS, for the Xcode project
//
// Run it again after a change to Rust code; Xcode builds the rest by itself.
//
// Another build of the app picks its own parts (Fleet's features, session
// backends) in a crate like apps/macos/core. It names that crate, and the
// workspace the crate is in when that isn't this one:
//
//   --entry <crate> [--manifest-path <Cargo.toml>]

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";

import { SIDECARS, stagedPath } from "../build-sidecars.mjs";

const repo = path.resolve(import.meta.dirname, "../..");
const out = path.join(repo, "apps/macos/build");

/** The oldest macOS the app runs on (docs/native/adr/0013-minimum-os.md). */
const MACOS = "14.0";
const TARGETS = { arm64: "aarch64-apple-darwin", x64: "x86_64-apple-darwin" };

/** The Swift module, and the C module under it (crates/fleetify-bindgen/swift.toml). */
const MODULE = "FleetifyCore";
const C_MODULE = "FleetifyCoreFFI";

/** Runs a program from the repository's root, and throws when it fails. */
export function run(program, args, options = {}) {
  const done = spawnSync(program, args, { cwd: repo, stdio: "inherit", ...options });
  if (done.error?.code === "ENOENT") throw new Error(`${program} isn't installed`);
  if (done.error) throw done.error;
  if (done.status !== 0) throw new Error(`${program} ${args[0]} failed`);
  return done.stdout;
}

/** The app's version, which every crate of this repository has. */
export function version() {
  const cargo = fs.readFileSync(path.join(repo, "Cargo.toml"), "utf8");
  const found = /^\[workspace\.package\][^[]*?^version = "([^"]+)"/ms.exec(cargo);
  if (!found) throw new Error("Cargo.toml has no workspace version");
  return found[1];
}

/**
 * Builds all of it: for this Mac only, or with `release` for both kinds.
 *
 * @param {{ release?: boolean, entry?: string, manifestPath?: string }} [options]
 */
export function buildCore({ release = false, entry = "fleetify-macos", manifestPath = path.join(repo, "Cargo.toml") } = {}) {
  if (process.platform !== "darwin") throw new Error("this needs a Mac with Xcode");
  const targets = release ? Object.values(TARGETS) : [TARGETS[process.arch]];
  // C code in the core is compiled for the same macOS as the app.
  const env = { ...process.env, MACOSX_DEPLOYMENT_TARGET: MACOS };
  // Cargo runs in the repository's root, and the path may be from elsewhere.
  manifestPath = path.resolve(manifestPath);
  const metadata = JSON.parse(
    run("cargo", ["metadata", "--no-deps", "--format-version", "1", "--manifest-path", manifestPath], {
      stdio: ["ignore", "pipe", "inherit"],
      maxBuffer: Infinity,
    }),
  );
  if (!metadata.packages.some((one) => one.name === entry)) throw new Error(`there is no crate ${entry} in ${manifestPath}`);

  const built = targets.map((target) =>
    buildLibrary({ entry, manifestPath, target, release, env, targetDir: metadata.target_directory }),
  );
  writePackage(built);
  buildSidecars(targets, release, env);
  fs.writeFileSync(
    path.join(out, "App.xcconfig"),
    `// Written by scripts/native/macos-core.mjs.\nMARKETING_VERSION = ${version()}\nMACOSX_DEPLOYMENT_TARGET = ${MACOS}\n`,
  );
}

/** The core for one kind of Mac, and what a program that links it links too. */
function buildLibrary({ entry, manifestPath, target, release, env, targetDir }) {
  const profile = release ? "release" : "debug";
  const dir = path.join(targetDir, target, profile);
  // Next to the library: cargo leaves both alone when nothing has changed.
  const linked = path.join(dir, `${entry}.native-libs`);
  fs.mkdirSync(dir, { recursive: true });
  run(
    "cargo",
    [
      ...["rustc", "--lib", "-p", entry, "--manifest-path", manifestPath, "--target", target],
      ...(release ? ["--release", "--locked"] : []),
      ...["--", `--print=native-static-libs=${linked}`],
    ],
    { env },
  );
  return {
    library: path.join(dir, `lib${entry.replaceAll("-", "_")}.a`),
    links: linkerSettings(fs.readFileSync(linked, "utf8")),
  };
}

/** Rust's linker arguments (`-framework Security -liconv`), as Package.swift writes them. */
function linkerSettings(args) {
  const settings = [];
  const words = args.split(/\s+/).filter(Boolean);
  while (words.length) {
    const word = words.shift();
    if (word === "-framework") settings.push(`.linkedFramework("${words.shift()}")`);
    else if (word.startsWith("-l")) settings.push(`.linkedLibrary("${word.slice(2)}")`);
    else throw new Error(`the core wants to be linked with ${word}, which this script doesn't know`);
  }
  return settings;
}

/** The Swift package around the libraries in `built`. */
function writePackage(built) {
  const dir = path.join(out, MODULE);
  const sources = path.join(dir, "Sources", MODULE);
  const framework = path.join(dir, `${C_MODULE}.xcframework`);
  const parts = path.join(out, "parts");
  // In a folder with the module's name, where clang looks for it too: Xcode puts
  // the headers of all such frameworks in one place, and two module.modulemap
  // files there would be one too many.
  const headers = path.join(parts, "headers");
  const generated = path.join(headers, C_MODULE);
  for (const old of [parts, sources, framework]) fs.rmSync(old, { recursive: true, force: true });
  for (const made of [generated, sources]) fs.mkdirSync(made, { recursive: true });

  run("cargo", [
    ...["run", "-q", "-p", "fleetify-bindgen", "--"],
    ...["--swift-sources", "--headers", "--modulemap", "--modulemap-filename", "module.modulemap"],
    ...["--module-name", C_MODULE, "--config", "crates/fleetify-bindgen/swift.toml"],
    ...[built[0].library, generated],
  ]);
  for (const file of fs.readdirSync(generated).filter((name) => name.endsWith(".swift"))) {
    fs.renameSync(path.join(generated, file), path.join(sources, file));
  }

  const library = path.join(parts, path.basename(built[0].library));
  join(built.map((one) => one.library), library);
  run("xcodebuild", ["-create-xcframework", "-library", library, "-headers", headers, "-output", framework]);
  fs.rmSync(parts, { recursive: true });

  const links = [...new Set(built.flatMap((one) => one.links))].sort();
  const manifest = `// swift-tools-version: 6.0
// Written by scripts/native/macos-core.mjs.
import PackageDescription

let package = Package(
    name: "${MODULE}",
    platforms: [.macOS("${MACOS}")],
    products: [.library(name: "${MODULE}", targets: ["${MODULE}"])],
    targets: [
        .binaryTarget(name: "${C_MODULE}", path: "${C_MODULE}.xcframework"),
        .target(
            name: "${MODULE}",
            dependencies: ["${C_MODULE}"],
            linkerSettings: [
                ${links.join(",\n                ")},
            ]
        ),
    ]
)
`;
  // Only when it differs: Xcode reads the whole package again when it changes.
  const file = path.join(dir, "Package.swift");
  if (!fs.existsSync(file) || fs.readFileSync(file, "utf8") !== manifest) fs.writeFileSync(file, manifest);
}

/** The MCP servers, under the names the backend looks for next to the app's program. */
function buildSidecars(targets, release, env) {
  for (const target of targets) {
    run("node", ["scripts/build-sidecars.mjs", ...(release ? ["--release"] : []), "--target", target], { env });
  }
  const dir = path.join(out, "sidecars");
  fs.mkdirSync(dir, { recursive: true });
  for (const { bin } of SIDECARS) {
    join(targets.map((triple) => path.resolve(repo, stagedPath({ bin, triple, env }))), path.join(dir, bin));
  }
}

/** One file for every kind of Mac that `files` were built for. */
function join(files, to) {
  run("lipo", ["-create", ...files, "-output", to]);
}

if (process.argv[1] === import.meta.filename) {
  try {
    const { values } = parseArgs({
      options: { release: { type: "boolean" }, entry: { type: "string" }, "manifest-path": { type: "string" } },
    });
    buildCore({ release: values.release, entry: values.entry, manifestPath: values["manifest-path"] });
  } catch (error) {
    console.error(`[macos-core] ${error.message}`);
    process.exitCode = 1;
  }
}
