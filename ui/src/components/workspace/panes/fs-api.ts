/**
 * The workspace's calls to the backend's file and git routes: list a folder,
 * read and save a file, git status and diff. Shared by the file, diff and
 * editor panes.
 */
import { backendFetch } from "@/lib/api";

/* ─── Types ─── */
export interface FsEntry  { name: string; path: string; type: "file" | "folder" }
interface GitInfo  { branch?: string; staged?: string[]; modified?: string[]; untracked?: string[]; commits?: { hash: string; msg: string }[]; error?: string }

/* ─── API ─── */
export async function apiDir(p: string): Promise<FsEntry[]> {
  try { const r = await backendFetch(`/api/fs/dir?path=${encodeURIComponent(p)}`); return r.ok ? r.json() : []; } catch { return []; }
}

/* Folders first, alphabetical within each kind. Mirrors VS Code's
   default explorer order — most users come in with that mental
   model. Extracted so the initial-fetch path and the background
   poll path can share the same canonical order. */
export function sortEntries(list: FsEntry[]): FsEntry[] {
  return [...list].sort((a, b) => {
    if (a.type !== b.type) return a.type === "folder" ? -1 : 1;
    return a.name.localeCompare(b.name);
  });
}

/* Deep-equal-ish check for two entry arrays. Compares the shape
   that affects rendering: count, names, types, paths. Used by the
   background poll so unchanged trees don't trigger re-renders
   (which would flicker the chevrons / collapse open subfolders). */
export function entriesEqual(a: FsEntry[] | null, b: FsEntry[]): boolean {
  if (a === null) return false;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i]; const y = b[i];
    if (!x || !y) return false;
    if (x.name !== y.name || x.type !== y.type || x.path !== y.path) return false;
  }
  return true;
}
export async function apiFile(p: string): Promise<{ content?: string; error?: string }> {
  try { const r = await backendFetch(`/api/fs/file?path=${encodeURIComponent(p)}`); return r.ok ? r.json() : { error: "Failed" }; } catch { return { error: "Failed" }; }
}
export async function apiGit(p: string): Promise<GitInfo> {
  try { const r = await backendFetch(`/api/fs/git?path=${encodeURIComponent(p)}`); return r.ok ? r.json() : {}; } catch { return {}; }
}
export type DiffScope = "auto" | "working" | "branch";
type DiffResult = {
  diff?: string;
  untracked?: boolean;
  scope?: "working" | "branch" | "empty";
  baseBranch?: string | null;
  error?: string;
};
export async function apiGitDiff(p: string, file?: string, scope: DiffScope = "auto"): Promise<DiffResult> {
  try {
    const params = new URLSearchParams({ path: p });
    if (file) params.set("file", file);
    if (scope !== "auto") params.set("scope", scope);
    const r = await backendFetch(`/api/fs/git/diff?${params.toString()}`);
    return r.ok ? r.json() : { error: "Failed" };
  } catch { return { error: "Failed" }; }
}
/* The file actions and the editors' save send the bodies routers/workspace.rs
   reads (CreateBody, DeleteBody, RenameBody, WriteBody) and get
   `{ ok, error? }` back. Success is that `ok`: a failed action still
   answers 200. */
async function fileAction(url: string, method: "POST" | "DELETE" | "PUT", body: unknown): Promise<boolean> {
  try {
    const r = await backendFetch(url, {
      method,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const reply = (await r.json()) as { ok?: unknown } | null;
    return reply?.ok === true;
  } catch { return false; }
}

/** Delete a file (or a folder with all it holds). */
export async function apiDeletePath(path: string): Promise<boolean> {
  return fileAction("/api/fs/delete", "DELETE", { path });
}

/* ─── Save API ─── */
/* Saves to one path go one after another, so the last one sent is the last
   one written: the backend writes each request as it comes, unordered. */
const saving = new Map<string, Promise<boolean>>();
export async function apiSave(path: string, content: string): Promise<boolean> {
  const run = (saving.get(path) ?? Promise.resolve(true)).then(() => fileAction("/api/fs/file", "PUT", { path, content }));
  saving.set(path, run);
  void run.finally(() => { if (saving.get(path) === run) saving.delete(path); });
  return run;
}

/* ─── Text search (the Files pane's "? query") ─── */
export interface GrepHit { path: string; line: number; text: string }
export async function apiGrep(root: string, q: string, limit = 200): Promise<GrepHit[]> {
  try {
    const qs = new URLSearchParams({ root, q, limit: String(limit) });
    const r = await backendFetch(`/api/fs/grep?${qs.toString()}`);
    return r.ok ? r.json() : [];
  } catch { return []; }
}

/* ─── Background tasks (the Tasks pane) ─── */
export interface TaskOutput { text: string; size: number; truncated: boolean; modified: number | null }
/** The tail of a command's output that the agent left running (its `*.output` file), null once it is gone. */
export async function apiTaskOutput(path: string): Promise<TaskOutput | null> {
  try {
    const r = await backendFetch(`/api/fs/task-output?path=${encodeURIComponent(path)}`);
    return r.ok ? r.json() : null;
  } catch { return null; }
}
/** Which of these ports something listens on at 127.0.0.1; null when that could not be asked. */
export async function apiOpenPorts(ports: number[]): Promise<number[] | null> {
  if (!ports.length) return [];
  try {
    const r = await backendFetch(`/api/net/ports?ports=${ports.join(",")}`);
    return r.ok ? r.json() : null;
  } catch { return null; }
}
