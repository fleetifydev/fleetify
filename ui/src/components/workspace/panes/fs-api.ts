/**
 * The workspace's calls to the backend's file and git routes: list a folder,
 * read and save a file, git status and diff. Shared by the file, diff and
 * editor panes.
 *
 * Each call takes an optional `session`, set only for a session that runs on
 * a server: the request then names it and carries the access token, and the
 * backend answers from that server. A 409 is the backend saying it can't
 * reach the server (not connected, signing in, …), with its reason in
 * `error`. Without `session`, a call sends exactly what it always has.
 */
import { apiFetch, backendFetch } from "@/lib/api";

/* ─── Types ─── */
export interface FsEntry  { name: string; path: string; type: "file" | "folder" }
interface GitInfo  { branch?: string; staged?: string[]; modified?: string[]; untracked?: string[]; commits?: { hash: string; msg: string }[]; error?: string }

/* ─── Which machine ─── */
/* A server session's request goes through `apiFetch`, since the backend
   checks the session is the signed-in user's; a local one keeps
   `backendFetch`. An empty id counts as none. */
function fsFetch(url: string, session?: string, init?: RequestInit): Promise<Response> {
  return session ? apiFetch(url, init) : backendFetch(url, init);
}
function withSession(url: string, session?: string): string {
  return session ? `${url}&session=${encodeURIComponent(session)}` : url;
}
/* The message of a 409, the backend's `{ error, reason }`. */
async function refusal(r: Response): Promise<string> {
  const body = (await r.json().catch(() => null)) as { error?: unknown } | null;
  return typeof body?.error === "string" ? body.error : "Failed";
}

/* ─── API ─── */
/* `null` only when the backend can't reach a server session's server, so
   the tree keeps what it shows; any other failure is `[]`, as before. */
export function apiDir(p: string): Promise<FsEntry[]>;
export function apiDir(p: string, session: string | undefined): Promise<FsEntry[] | null>;
export async function apiDir(p: string, session?: string): Promise<FsEntry[] | null> {
  try {
    const r = await fsFetch(withSession(`/api/fs/dir?path=${encodeURIComponent(p)}`, session), session);
    if (session && r.status === 409) return null;
    return r.ok ? r.json() : [];
  } catch { return []; }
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
export async function apiFile(p: string, session?: string): Promise<{ content?: string; error?: string }> {
  try {
    const r = await fsFetch(withSession(`/api/fs/file?path=${encodeURIComponent(p)}`, session), session);
    if (session && r.status === 409) return { error: await refusal(r) };
    return r.ok ? r.json() : { error: "Failed" };
  } catch { return { error: "Failed" }; }
}
export async function apiGit(p: string, session?: string): Promise<GitInfo> {
  try {
    const r = await fsFetch(withSession(`/api/fs/git?path=${encodeURIComponent(p)}`, session), session);
    if (session && r.status === 409) return { error: await refusal(r) };
    return r.ok ? r.json() : {};
  } catch { return {}; }
}
export type DiffScope = "auto" | "working" | "branch";
type DiffResult = {
  diff?: string;
  untracked?: boolean;
  scope?: "working" | "branch" | "empty";
  baseBranch?: string | null;
  /** new files the diff leaves out, when there are too many to show */
  untrackedLeft?: number;
  error?: string;
};
export async function apiGitDiff(p: string, file?: string, scope: DiffScope = "auto", session?: string): Promise<DiffResult> {
  try {
    const params = new URLSearchParams({ path: p });
    if (file) params.set("file", file);
    if (scope !== "auto") params.set("scope", scope);
    if (session) params.set("session", session);
    const r = await fsFetch(`/api/fs/git/diff?${params.toString()}`, session);
    if (session && r.status === 409) return { error: await refusal(r) };
    return r.ok ? r.json() : { error: "Failed" };
  } catch { return { error: "Failed" }; }
}
/* The file actions and the editors' save send the bodies routers/workspace.rs
   reads (CreateBody, DeleteBody, RenameBody, WriteBody) and get
   `{ ok, error? }` back. Success is that `ok`: a failed action still
   answers 200, and a server session's 409 has no `ok`. */
async function fileAction(url: string, method: "POST" | "DELETE" | "PUT", body: unknown, session?: string): Promise<boolean> {
  try {
    const r = await fsFetch(url, session, {
      method,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const reply = (await r.json()) as { ok?: unknown } | null;
    return reply?.ok === true;
  } catch { return false; }
}

/* The Files pane's actions: null when done, else what went wrong (the
   backend's `error`, or a server session's 409 reason). */
async function treeAction(url: string, method: "POST" | "DELETE", body: Record<string, unknown>, session?: string): Promise<string | null> {
  try {
    const r = await fsFetch(url, session, {
      method,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(session ? { ...body, session } : body),
    });
    if (session && r.status === 409) return await refusal(r);
    const reply = (await r.json()) as { ok?: unknown; error?: unknown } | null;
    if (reply?.ok === true) return null;
    return typeof reply?.error === "string" && reply.error ? reply.error : "That didn't work.";
  } catch { return "That didn't work."; }
}

/** Creates an empty file, or a folder (`isDir`), at `path`. */
export function apiCreate(path: string, isDir: boolean, session?: string): Promise<string | null> {
  return treeAction("/api/fs/create", "POST", { path, is_dir: isDir }, session);
}
/** Deletes the file, or the folder with everything in it, at `path`. */
export function apiDelete(path: string, session?: string): Promise<string | null> {
  return treeAction("/api/fs/delete", "DELETE", { path }, session);
}
/** Renames `from` to `to`. */
export function apiRename(from: string, to: string, session?: string): Promise<string | null> {
  return treeAction("/api/fs/rename", "POST", { from, to }, session);
}

/* ─── Save API ─── */
/* Saves to one file go one after another, so the last one sent is the last
   one written: the backend writes each request as it comes, unordered. */
const saving = new Map<string, Promise<boolean>>();
export async function apiSave(path: string, content: string, session?: string): Promise<boolean> {
  const key = `${session ?? ""}\0${path}`;
  const run = (saving.get(key) ?? Promise.resolve(true))
    .then(() => fileAction("/api/fs/file", "PUT", session ? { path, content, session } : { path, content }, session));
  saving.set(key, run);
  void run.finally(() => { if (saving.get(key) === run) saving.delete(key); });
  return run;
}

/* ─── Text search (the Files pane's "? query") ─── */
export interface GrepHit { path: string; line: number; text: string }
export async function apiGrep(root: string, q: string, limit = 200, session?: string): Promise<GrepHit[]> {
  try {
    const qs = new URLSearchParams({ root, q, limit: String(limit) });
    if (session) qs.set("session", session);
    const r = await fsFetch(`/api/fs/grep?${qs.toString()}`, session);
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
