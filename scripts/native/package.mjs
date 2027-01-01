#!/usr/bin/env node
// Packs the native apps (docs/native/adr/0010-packaging-signing-updates.md):
// the GPUI app on Linux and Windows, the SwiftUI app on macOS.
//
//   node scripts/native/package.mjs deb
//   node scripts/native/package.mjs rpm | appimage      # Linux
//   node scripts/native/package.mjs nsis                # Windows
//   node scripts/native/package.mjs dmg                 # macOS
//   node scripts/native/package.mjs dmg --kind aarch64 | x64
//
// It builds the app and its MCP servers as a release first, and writes to
// target/native-packages, with the names that the releases have. What it makes is
// unsigned; on macOS it is signed for that Mac only. It installs nothing,
// downloads nothing, and says which tool is missing. What each one needs:
//
//   deb        dpkg-deb, and readelf from binutils
//   rpm        rpmbuild
//   appimage   appimagetool, and the runtime it puts in front (--runtime <file>,
//              from github.com/AppImage/type2-runtime)
//   nsis       makensis (NSIS 3)
//   dmg        Xcode and XcodeGen
//
// Another build of the app picks its own parts in a program of its own. It builds
// that, and names it:
//
//   --program <file>    instead of building apps/gpui
//   --app <Fleetify.app>  instead of building apps/macos
//   --notices <file>    THIRD-PARTY-NOTICES, which a release makes
//
// On macOS, for a release:
//
//   --kind <aarch64|x64>  for one kind of Mac, as a disk image and as the .app.tar.gz
//                       that the updates take
//   --sign <identity>   the certificate in the keychain to sign with
//
// --debug packs a debug build of the GPUI app, to try the definitions with.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";

import { SIDECARS } from "../build-sidecars.mjs";
import { run, version } from "./macos-core.mjs";

const repo = path.resolve(import.meta.dirname, "../..");
const target = path.resolve(repo, process.env.CARGO_TARGET_DIR ?? "target");
const out = path.join(target, "native-packages");
const packaging = path.join(repo, "apps/gpui/packaging");
const icons = path.join(repo, "src-tauri/icons");

const SUMMARY = "A command center for AI agents.";
/** Where the app is on Linux. Its MCP servers have to be beside it. */
const HOME = "usr/lib/fleetify";

/**
 * The packages with the libraries that the program links to, and those that are
 * loaded as it runs. A second name is the one since Ubuntu 24.04 and Debian 13.
 */
const DEB_LIBRARIES = {
  "libasound.so.2": "libasound2t64 | libasound2",
  "libdbus-1.so.3": "libdbus-1-3",
  "libgcc_s.so.1": "libgcc-s1",
  "libstdc++.so.6": "libstdc++6",
  "libxcb.so.1": "libxcb1",
  "libfontconfig.so.1": "libfontconfig1",
  "libfreetype.so.6": "libfreetype6",
};
/** These come with the libc6 package, whose version is read from the program. */
const LIBC = /^(libc|libm|libdl|libpthread|librt|ld-linux.*)\.so/;
const DEB_LOADED = ["libegl1", "libwayland-client0", "xkb-data"];
/**
 * The libraries that the Linux packages bring, each with the Debian package it is
 * taken from. Many systems lack the one for X11's keyboards, and the updater of
 * 0.4.0 installs a package without what it asks for: the app wouldn't start any
 * more. That library works with the libxkbcommon it was built with alone.
 */
const OWN_LIBRARIES = {
  "libxkbcommon.so.0": "libxkbcommon0",
  "libxkbcommon-x11.so.0": "libxkbcommon-x11-0",
  "libxcb-xkb.so.1": "libxcb-xkb1",
};

/** Runs a tool that may not be there, and returns what it says. */
function read(program, args) {
  const done = spawnSync(program, args, { encoding: "utf8", maxBuffer: 1 << 28 });
  if (done.error) throw new Error(`${program} isn't installed`);
  if (done.status !== 0) throw new Error(`${program} failed: ${done.stderr}`);
  return done.stdout;
}

/** Whether `program` is there, before anything is built for it. */
function needs(program, ...args) {
  if (spawnSync(program, args, { stdio: "ignore" }).error) throw new Error(`${program} isn't installed`);
}

function write(file, text, mode = 0o644) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
  fs.chmodSync(file, mode);
}

function copy(from, to, mode = 0o644) {
  fs.mkdirSync(path.dirname(to), { recursive: true });
  fs.copyFileSync(from, to);
  fs.chmodSync(to, mode);
}

/** The licences, as every package of the Tauri app has them. */
function legal(folder, notices) {
  for (const name of ["LICENSE", "NOTICE", "LICENSES/Apache-2.0.txt", "LICENSES/MIT.txt", "LICENSES/FSL-1.1-ALv2.txt"]) {
    copy(path.join(repo, name), path.join(folder, name));
  }
  if (notices) copy(notices, path.join(folder, "THIRD-PARTY-NOTICES"));
  else console.warn("[package] without THIRD-PARTY-NOTICES: not for others (--notices)");
}

/** Lays out the GPUI app in `folder`, called `name` there. */
function program(folder, name, format, { program: own, notices, debug }) {
  const suffix = process.platform === "win32" ? ".exe" : "";
  // So that Windows needs no runtime of Visual C++.
  const flags = process.platform === "win32" && !debug ? { CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS: "-C target-feature=+crt-static" } : {};
  const env = { ...process.env, ...flags };
  const packages = SIDECARS.flatMap(({ pkg }) => ["-p", pkg]);
  const build = ["build", "--locked", ...(debug ? [] : ["--release"])];
  const built = path.join(target, debug ? "debug" : "release");
  run("cargo", [...build, ...packages], { env });
  if (!own) run("cargo", [...build, "-p", "fleetify-gpui", "--bin", "fleetify-gpui"], { env });
  copy(own ?? path.join(built, `fleetify-gpui${suffix}`), path.join(folder, name + suffix), 0o755);
  for (const { bin } of SIDECARS) {
    copy(path.join(built, bin + suffix), path.join(folder, bin + suffix), 0o755);
  }
  // How the app knows that it was installed, and what it updates with
  // (crates/fleetify-desktop/src/updater/package.rs).
  write(path.join(folder, "package-format"), `${format}\n`);
  legal(path.join(folder, "legal"), notices);
}

/** Puts this system's copies of [OWN_LIBRARIES] and their licences beside the program. */
function ownLibraries(folder) {
  const app = path.join(folder, "fleetify");
  // Where apps/gpui/build.rs has the program look.
  if (!/\(RPATH\).*\[\$ORIGIN\/lib\]/.test(read("readelf", ["-d", app]))) {
    throw new Error("the program doesn't look for its libraries in lib/ beside it: it needs the RPATH $ORIGIN/lib");
  }
  const found = new Map([...read("ldd", [app]).matchAll(/^\s*(\S+) => (\/\S+)/gm)].map(([, name, file]) => [name, file]));
  for (const [library, pkg] of Object.entries(OWN_LIBRARIES)) {
    if (!found.has(library)) throw new Error(`${library} isn't installed`);
    copy(fs.realpathSync(found.get(library)), path.join(folder, "lib", library));
    const licence = `/usr/share/doc/${pkg}/copyright`;
    if (fs.existsSync(licence)) copy(licence, path.join(folder, "legal/LICENSES", `${pkg}.txt`));
    else console.warn(`[package] without the licence of ${library}: not for others (${licence} is missing)`);
  }
}

/** Lays out what a Linux package puts into the system. */
function linux(format, options) {
  if (process.arch !== "x64") throw new Error("the Linux app is for x86_64");
  needs("readelf", "--version");
  const staged = path.join(out, format);
  fs.rmSync(staged, { recursive: true, force: true });
  program(path.join(staged, HOME), "fleetify", format, options);
  ownLibraries(path.join(staged, HOME));
  fs.mkdirSync(path.join(staged, "usr/bin"), { recursive: true });
  // Under the Tauri app's name as well: that app starts itself again by it once
  // its updater has put this package in its place.
  for (const name of ["fleetify", "fleetify-app"]) {
    fs.symlinkSync("../lib/fleetify/fleetify", path.join(staged, "usr/bin", name));
  }
  copy(path.join(packaging, "linux/Fleetify.desktop"), path.join(staged, "usr/share/applications/Fleetify.desktop"));
  for (const [size, file] of [["32x32", "32x32.png"], ["128x128", "128x128.png"], ["256x256", "128x128@2x.png"]]) {
    copy(path.join(icons, file), path.join(staged, "usr/share/icons/hicolor", size, "apps/fleetify.png"));
  }
  openFolders(staged);
  return staged;
}

/** Gives the folders the rights they have in a system, whatever umask is here. */
function openFolders(staged) {
  fs.chmodSync(staged, 0o755);
  for (const entry of fs.readdirSync(staged, { recursive: true, withFileTypes: true })) {
    if (entry.isDirectory()) fs.chmodSync(path.join(entry.parentPath, entry.name), 0o755);
  }
}

/** What the package needs of the system, read from its programs. */
function debDepends(folder) {
  const packages = new Set(DEB_LOADED);
  let libc = [2, 0];
  const own = Object.keys(OWN_LIBRARIES);
  for (const name of ["fleetify", ...SIDECARS.map(({ bin }) => bin), ...own.map((library) => `lib/${library}`)]) {
    const file = path.join(folder, name);
    for (const [, library] of read("readelf", ["-d", file]).matchAll(/\(NEEDED\).*\[(.+)\]/g)) {
      if (LIBC.test(library) || own.includes(library)) continue;
      if (!DEB_LIBRARIES[library]) throw new Error(`no package is known for ${library}, which ${name} links to`);
      packages.add(DEB_LIBRARIES[library]);
    }
    for (const [, major, minor] of read("readelf", ["-V", file]).matchAll(/GLIBC_(\d+)\.(\d+)/g)) {
      const found = [Number(major), Number(minor)];
      if (found[0] > libc[0] || (found[0] === libc[0] && found[1] > libc[1])) libc = found;
    }
  }
  return [`libc6 (>= ${libc.join(".")})`, ...[...packages].sort()].join(", ");
}

function deb(options) {
  needs("dpkg-deb", "--version");
  const staged = linux("deb", options);
  const files = fs.readdirSync(staged, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile());
  const size = files.reduce((all, file) => all + fs.statSync(path.join(file.parentPath, file.name)).size, 0);
  copy(path.join(repo, "LICENSE"), path.join(staged, "usr/share/doc/fleetify/copyright"));
  write(
    path.join(staged, "DEBIAN/control"),
    [
      "Package: fleetify",
      `Version: ${version()}`,
      "Architecture: amd64",
      "Maintainer: Fleetify",
      `Installed-Size: ${Math.ceil(size / 1024)}`,
      `Depends: ${debDepends(path.join(staged, HOME))}`,
      "Recommends: libvulkan1, mesa-vulkan-drivers",
      "Section: devel",
      "Priority: optional",
      "Homepage: https://fleetify.dev",
      `Description: ${SUMMARY}`,
      " Run Claude Code, Codex, OpenCode and other AI coding agents side by side from",
      " one desktop app. Give each session its own git worktree, follow every session's",
      " status and spend in the Fleet hub, and open pull requests without leaving",
      " Fleetify.",
      "",
    ].join("\n"),
  );
  openFolders(staged);
  const file = path.join(out, `Fleetify_${version()}_amd64.deb`);
  // The same wherever it is made: Ubuntu's own default is zstd.
  run("dpkg-deb", ["--root-owner-group", "-Zxz", "--build", staged, file]);
  return file;
}

function rpm(options) {
  needs("rpmbuild", "--version");
  const staged = linux("rpm", options);
  const top = path.join(out, "rpmbuild");
  run("rpmbuild", [
    ...["-bb", "--target", "x86_64", "--define", `_topdir ${top}`],
    ...["--define", `app_version ${version()}`, "--define", `staged ${staged}`],
    path.join(packaging, "linux/fleetify.spec"),
  ]);
  const file = path.join(out, `Fleetify-${version()}-1.x86_64.rpm`);
  copy(path.join(top, "RPMS/x86_64", `fleetify-${version()}-1.x86_64.rpm`), file);
  return file;
}

function appimage(options) {
  needs("appimagetool", "--version");
  if (!options.runtime) throw new Error("--runtime <file> is missing: appimagetool would download it");
  const staged = linux("appimage", options);
  copy(path.join(packaging, "linux/AppRun"), path.join(staged, "AppRun"), 0o755);
  // At the top as well: install.sh and the desktops look there.
  copy(path.join(packaging, "linux/Fleetify.desktop"), path.join(staged, "Fleetify.desktop"));
  copy(path.join(icons, "128x128@2x.png"), path.join(staged, "fleetify.png"));
  fs.symlinkSync("fleetify.png", path.join(staged, ".DirIcon"));
  const file = path.join(out, `Fleetify_${version()}_amd64.AppImage`);
  run("appimagetool", ["--no-appstream", "--runtime-file", path.resolve(options.runtime), staged, file], {
    env: { ...process.env, ARCH: "x86_64" },
  });
  return file;
}

function nsis(options) {
  needs("makensis", "-VERSION");
  const staged = path.join(out, "nsis");
  fs.rmSync(staged, { recursive: true, force: true });
  program(staged, "Fleetify", "nsis", options);
  const file = path.join(out, `Fleetify_${version()}_x64-setup.exe`);
  const defines = { VERSION: version(), STAGED: staged, ICON: path.join(icons, "icon.ico"), OUT: file };
  run("makensis", [...Object.entries(defines).map(([name, value]) => `-D${name}=${value}`), path.join(packaging, "windows/fleetify.nsi")]);
  return file;
}

/** The kinds of Mac, by the names that the releases have for them. */
const MACS = { aarch64: "arm64", x64: "x86_64" };

/**
 * The app in a disk image, and with `kind` for that kind of Mac alone, and then
 * also as its updates have it.
 */
function dmg({ app: own, notices, sign = "-", kind }) {
  if (kind !== undefined && !Object.hasOwn(MACS, kind)) throw new Error(`the kind of Mac is ${Object.keys(MACS).join(" or ")}`);
  needs("hdiutil", "help");
  if (!own) run("node", [path.join(import.meta.dirname, "macos-app.mjs"), "--build-only", "--release"]);
  const built = own ?? path.join(repo, "apps/macos/build/xcode/Build/Products/Release/Fleetify.app");
  const staged = path.join(out, "dmg");
  fs.rmSync(staged, { recursive: true, force: true });
  fs.mkdirSync(staged, { recursive: true });
  const app = path.join(staged, "Fleetify.app");
  run("ditto", [...(kind ? ["--arch", MACS[kind]] : []), built, app]);
  write(path.join(app, "Contents/Resources/package-format"), "app\n");
  if (notices) copy(notices, path.join(app, "Contents/Resources/legal/THIRD-PARTY-NOTICES"));
  signApp(app, sign);
  const named = path.join(out, `Fleetify_${version()}_${kind ?? "universal"}`);
  const made = [`${named}.dmg`];
  if (kind) {
    // Without what macOS notes beside a file, which would be files of their own.
    run("tar", ["--no-mac-metadata", "--no-xattrs", "-czf", `${named}.app.tar.gz`, "-C", staged, "Fleetify.app"]);
    made.push(`${named}.app.tar.gz`);
  }
  fs.symlinkSync("/Applications", path.join(staged, "Applications"));
  run("hdiutil", ["create", "-volname", "Fleetify", "-srcfolder", staged, "-format", "UDZO", "-ov", made[0]]);
  return made.join(" and ");
}

/**
 * Signs `app` with `identity`: what was added isn't covered by the signature that
 * Xcode made. The programs inside come first, since the app's signature is over
 * theirs.
 *
 * Signing for this Mac alone (`-`) keeps what Xcode chose. For others the app gets
 * the hardened runtime, which Xcode leaves out without a certificate, and its own
 * entitlements alone: Xcode adds one that lets a debugger in.
 */
function signApp(app, identity) {
  // Apple's own certificates want the time in there too, and notarization asks for it.
  const time = identity.startsWith("Developer ID") ? "--timestamp" : "--timestamp=none";
  const programs = path.join(app, "Contents/MacOS");
  const always = ["--force", "--sign", identity, time];
  for (const { bin } of SIDECARS) run("codesign", [...always, "--options", "runtime", path.join(programs, bin)]);
  const kept = ["--preserve-metadata=identifier,entitlements,flags,runtime"];
  const hardened = ["--options", "runtime", "--entitlements", path.join(repo, "apps/macos/Fleetify/Fleetify.entitlements")];
  run("codesign", [...always, ...(identity === "-" ? kept : hardened), app]);
  run("codesign", ["--verify", "--deep", "--strict", app]);
}

const FORMATS = { deb: ["linux", deb], rpm: ["linux", rpm], appimage: ["linux", appimage], nsis: ["win32", nsis], dmg: ["darwin", dmg] };

try {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      program: { type: "string" },
      app: { type: "string" },
      notices: { type: "string" },
      runtime: { type: "string" },
      sign: { type: "string" },
      kind: { type: "string" },
      debug: { type: "boolean" },
    },
  });
  const [format, ...rest] = positionals;
  if (!FORMATS[format] || rest.length) throw new Error(`say what to make: ${Object.keys(FORMATS).join(", ")}`);
  const [platform, make] = FORMATS[format];
  if (process.platform !== platform) throw new Error(`a ${format} is made on ${platform}, and this is ${process.platform}`);
  console.log(`[package] made ${make(values)}`);
} catch (error) {
  console.error(`[package] ${error.message}`);
  process.exitCode = 1;
}
