/**
 * Paths on a saved server, as the renderer builds and shows them. A Linux or
 * macOS server's are `/…`; a Windows server's are drive-letter paths
 * (`C:\work\app`), joined and shown with backslashes. Which rules apply is
 * read from the path itself: a drive path is Windows, anything else POSIX.
 * The backend checks every path again (`services/remote/win/paths.rs`).
 */

/** A crumb of a folder's trail: `path` null is the drive list ("This PC"). */
export interface ServerCrumb {
  name: string;
  path: string | null;
}

/** The first crumb on a Windows server: its drives. */
export const THIS_PC: ServerCrumb = { name: "This PC", path: null };

/** Whether `p` is a drive-letter path: `X:\…` or `X:/…`. */
export function isDrivePath(p: string): boolean {
  return /^[A-Za-z]:[\\/]/.test(p);
}

/** Whether `p` is absolute on a server: `/…` or a drive path. */
export function isAbsoluteServerPath(p: string): boolean {
  return p.startsWith("/") || isDrivePath(p);
}

/** `name` inside folder `dir`: one `\` between them in a drive path (where
 *  `name` may use either slash), else one `/`. */
export function joinServerPath(dir: string, name: string): string {
  if (isDrivePath(dir)) {
    const rest = name.replace(/\//g, "\\").replace(/^\\+/, "");
    return rest ? `${dir.replace(/[\\/]+$/, "")}\\${rest}` : dir;
  }
  return dir.endsWith("/") ? `${dir}${name}` : `${dir}/${name}`;
}

/** The folder holding `dir`; null at the root. A drive's top (`C:\`) is a
 *  root too: above it is the drive list. */
export function parentServerPath(dir: string): string | null {
  if (isDrivePath(dir)) {
    const trimmed = dir.replace(/[\\/]+$/, "");
    if (trimmed.length <= 2) return null;
    const cut = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
    return cut <= 2 ? `${trimmed.slice(0, 2)}\\` : trimmed.slice(0, cut);
  }
  const trimmed = dir.replace(/\/+$/, "");
  if (!trimmed) return null;
  const cut = trimmed.lastIndexOf("/");
  return cut <= 0 ? "/" : trimmed.slice(0, cut);
}

/** `p` with ASCII letters lowercased, and only those: how Windows compares
 *  a path's case for Fleetify's purposes. */
function foldAscii(p: string): string {
  return p.replace(/[A-Z]/g, (c) => c.toLowerCase());
}

/** The trail down to `dir`: the root, then each folder. With `dir` in
 *  `home`, the home is a crumb instead, as `~`. A drive path starts at
 *  "This PC", then its drive (`C:\`) or `~`, and the home matches without
 *  ASCII case. An empty `dir` is the drive list itself. */
export function serverCrumbs(dir: string, home: string | null): ServerCrumb[] {
  if (dir === "") return [THIS_PC];
  if (isDrivePath(dir)) {
    const path = dir.replace(/\//g, "\\").replace(/\\+$/, "");
    const base = home && isDrivePath(home) ? home.replace(/\//g, "\\").replace(/\\+$/, "") : "";
    const folded = foldAscii(path);
    const inHome = base !== "" && (folded === foldAscii(base) || folded.startsWith(`${foldAscii(base)}\\`));
    const root: ServerCrumb = inHome ? { name: "~", path: base } : { name: `${path.slice(0, 2)}\\`, path: `${path.slice(0, 2)}\\` };
    const prefix = inHome ? base : path.slice(0, 2);
    const names = path.slice(prefix.length).split("\\").filter(Boolean);
    return [
      THIS_PC,
      root,
      ...names.map((name, i) => ({ name, path: `${prefix}\\${names.slice(0, i + 1).join("\\")}` })),
    ];
  }
  const base = home?.replace(/\/+$/, "") ?? "";
  const inHome = base !== "" && (dir === base || dir.startsWith(`${base}/`));
  const root = inHome ? { name: "~", path: base } : { name: "/", path: "/" };
  const names = (inHome ? dir.slice(base.length) : dir).split("/").filter(Boolean);
  const prefix = inHome ? base : "";
  return [
    root,
    ...names.map((name, i) => ({ name, path: `${prefix}/${names.slice(0, i + 1).join("/")}` })),
  ];
}

/** `p` as the user reads it: backslashes in a drive path. */
export function displayServerPath(p: string): string {
  return isDrivePath(p) ? p.replace(/\//g, "\\") : p;
}
