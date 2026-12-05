/**
 * Whether a file path an agent named lies inside a session's folders, by its
 * text alone (no file system access). The renderer asks before it reads a
 * file itself, for a preview: an agent can name any path.
 */

/** A path that starts at a root: `/…`, `C:\…` / `C:/…`, or `\\server\…`. */
function isAbsolute(p: string): boolean {
  return p.startsWith("/") || p.startsWith("\\") || /^[A-Za-z]:[\\/]/.test(p);
}

/** Whether `p` starts with a Windows drive letter. */
function hasDrive(p: string): boolean {
  return /^[A-Za-z]:/.test(p);
}

/** `p` with `\` read as `/`, empty and `.` segments dropped and `..`
 *  segments applied. Null when a `..` would climb above the start (or above
 *  the drive). */
function normalize(p: string): string | null {
  const s = p.replace(/\\/g, "/");
  const lead = s.startsWith("/") ? "/" : "";
  const out: string[] = [];
  for (const seg of s.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") {
      const top = out[out.length - 1];
      if (top === undefined || (out.length === 1 && hasDrive(top))) return null;
      out.pop();
      continue;
    }
    out.push(seg);
  }
  return lead + out.join("/");
}

/** Whether the normalized `target` is `root` or below it. A drive-letter
 *  path compares without case, as Windows does. */
function within(target: string, root: string): boolean {
  const [t, r] = hasDrive(root) ? [target.toLowerCase(), root.toLowerCase()] : [target, root];
  if (r === "/") return t.startsWith("/");
  return t === r || t.startsWith(r + "/");
}

/**
 * `filePath`, normalized, when it lies inside one of `folders`, else null.
 * A relative path is taken from the first folder. Empty folders are skipped,
 * so a session without a folder allows nothing.
 */
export function resolveInsideFolders(
  filePath: string,
  folders: Array<string | null | undefined>,
): string | null {
  const roots = folders
    .map((f) => (f ?? "").trim())
    .filter((f) => f !== "" && isAbsolute(f))
    .map(normalize)
    .filter((f): f is string => f !== null);
  if (roots.length === 0 || filePath.trim() === "") return null;
  const target = isAbsolute(filePath) ? normalize(filePath) : normalize(`${roots[0]}/${filePath}`);
  if (target === null) return null;
  return roots.some((root) => within(target, root)) ? target : null;
}
