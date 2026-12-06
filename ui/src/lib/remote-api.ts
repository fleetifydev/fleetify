/**
 * Saved servers (remote connections): the backend's types and REST calls
 * (crates/fleetify-backend/src/routers/remote.rs) and the live `/ws/remote`
 * socket (routers/remote_live.rs). The types mirror the backend's serde
 * shapes field for field; `stores/remote-store.ts` keeps them current.
 *
 * A refused call throws `Error` with the backend's own message: a form's
 * validation text, or the server's error for a probe or a folder listing.
 */
import { apiFetch } from "@/lib/api";
import { withApiTokenQuery } from "@/lib/api-token";

const BASE = "/api/remote";

/** What a session on the server does by default: run the agent there, or
 *  attach the server's tools to an agent running here. */
export type DefaultMode = "run" | "attach";
/** How freely agents may act on the server. */
export type Policy = "read_only" | "ask" | "full";

/** A saved server. Exactly one of `ssh_alias` (a `Host` from the user's
 *  ssh config) and `host` is set. */
export interface RemoteConnection {
  id: string;
  user_id: string | null;
  name: string;
  kind: "ssh";
  ssh_alias: string | null;
  host: string | null;
  user: string | null;
  port: number | null;
  identity_file: string | null;
  /** The folder on the server offered first. */
  default_path: string | null;
  default_mode: DefaultMode;
  policy: Policy;
  forward_api_keys: boolean;
  created_at: string;
  updated_at: string;
}

/** A server to save or test. A blank optional field is left out. */
export interface ConnectionInput {
  name: string;
  ssh_alias?: string | null;
  host?: string | null;
  user?: string | null;
  port?: number | null;
  identity_file?: string | null;
  default_path?: string | null;
  default_mode?: DefaultMode;
  policy?: Policy;
  forward_api_keys?: boolean;
}

/** A change: an absent field stays as it is, `null` clears a field. */
export type ConnectionPatch = Partial<ConnectionInput>;

/** Why connecting to a server failed (`ErrorKind` in services/remote/errors.rs). */
export type RemoteErrorKind =
  | "ssh_missing"
  | "unreachable"
  | "auth_failed"
  | "host_key_changed"
  | "host_key_rejected"
  | "timeout"
  | "cancelled"
  | "other";

/** A failed remote operation: the message for the user, and the end of
 *  ssh's stderr for "Details". */
export interface RemoteError {
  kind: RemoteErrorKind;
  message: string;
  detail: string;
}

/** Where a server's connection stands. `latency_ms` is null until measured;
 *  `retrying`: Fleetify tries a dropped connection again shortly by itself. */
export type ConnState =
  | { kind: "disconnected" }
  | { kind: "connecting" }
  | { kind: "needs_you"; prompt_id: string }
  | { kind: "connected"; latency_ms: number | null; since: string }
  | { kind: "error"; error: RemoteErrorKind; message: string; detail: string; retrying: boolean };

/** One CLI agent on the server. `path` is null when it isn't installed;
 *  `signed_in` is null when the agent can't say. */
export interface AgentProbe {
  provider_id: string;
  binary: string;
  path: string | null;
  version: string | null;
  signed_in: boolean | null;
}

/** How an agent on a Windows server starts: its `.exe`, or `node.exe` with
 *  the npm shim's script as `entry`. */
export interface WinLaunch {
  provider_id: string;
  program: string;
  entry: string | null;
}

/** What only a Windows server reports. `login`: the shell sshd runs commands
 *  through; `full_language`: PowerShell runs in Full Language mode. */
export interface WindowsProbe {
  login: "cmd" | "powershell";
  ps_version: string;
  full_language: boolean;
  git: string | null;
  git_bash: string | null;
  launch: WinLaunch[];
}

/** What a probe found. A `unknown` server fills in only the platform. */
export interface ProbeResult {
  platform: "posix" | "windows" | "unknown";
  os: string;
  arch: string;
  shell: string;
  home: string;
  /** The `PATH` a login session gets. */
  path: string;
  agents: AgentProbe[];
  /** RFC 3339. */
  probed_at: string;
  /** The login shell printed text before Fleetify's script started, which
   *  would garble an agent's output. Absent when it didn't. */
  login_noise?: boolean;
  /** What only a Windows server reports; absent elsewhere. */
  windows?: WindowsProbe;
}

/** What ssh is asking for, read from its prompt text. */
export type PromptKind =
  | { kind: "host_key"; fingerprint: string | null }
  | { kind: "passphrase" }
  | { kind: "password" }
  | { kind: "other" };

/** A question from ssh waiting for the user. */
export interface PromptRequest {
  id: string;
  /** The server whose ssh run asks; `test:<uuid>` for an unsaved server
   *  being tested. */
  connection_id: string;
  kind: PromptKind;
  /** ssh's prompt, verbatim. */
  text: string;
  /** The user started the connect, so the dialog opens at once. A background
   *  reconnect's prompt waits until the user opens it. */
  interactive: boolean;
  /** From a connection without a master (Windows), which can't keep a
   *  password sign-in open: every command signs in again. */
  direct: boolean;
}

/** A `Host` block from the user's `~/.ssh/config`. */
export interface ConfigHost {
  alias: string;
  host: string | null;
  user: string | null;
  port: number | null;
  identity_file: string | null;
}

/** A saved server with where it stands and its last probe. */
export type RemoteConnectionView = RemoteConnection & { state: ConnState; probe: ProbeResult | null };

/** A test of a server that may not be saved yet. A failure to connect is an
 *  answer, not an error. */
export type TestResult = { ok: true; probe: ProbeResult } | { ok: false; error: RemoteError };

export interface RemoteDirEntry {
  name: string;
  type: "file" | "folder";
  size: number | null;
}

/** A folder on the server: `path` is the absolute folder it listed, empty
 *  for a Windows server's drive list. `platform`: whose paths these are;
 *  absent means POSIX. */
export interface RemoteDirListing {
  path: string;
  entries: RemoteDirEntry[];
  platform?: "posix" | "windows";
}

/** A session that keeps a server from being removed. */
export interface SessionRef {
  id: string;
  title: string;
}

/** A server attached to a session: the session's agent gets its tools.
 *  `slug` names them (`server_<slug>__<tool>`); `workdir` is where they
 *  start, `null` for the server's default folder, else its home. */
export type AttachmentView = {
  connection_id: string;
  name: string;
  slug: string;
  workdir: string | null;
  policy: Policy;
};

/** One server to attach, in `putAttachments`' list. */
export type AttachmentInput = { connection_id: string; workdir: string | null };

/** What `/ws/remote` sends. A snapshot comes on open, and again whenever the
 *  socket fell behind: it replaces everything. */
export type RemoteFrame =
  | {
      type: "snapshot";
      states: { id: string; state: ConnState }[];
      probes: { id: string; probe: ProbeResult }[];
      prompts: PromptRequest[];
    }
  | { type: "state"; id: string; state: ConnState }
  | { type: "probe"; id: string; probe: ProbeResult }
  | { type: "prompt"; prompt: PromptRequest }
  | { type: "prompt_closed"; id: string }
  | { type: "error"; error: string };

/** The 409 codes' messages. */
const CONFLICTS: Record<string, string> = {
  duplicate_name: "You already have a server with that name.",
};

/** The refused request's message: a plain-text body (a validation message)
 *  as is, a 409's code as a sentence, a remote failure's `error.message`. */
async function failure(res: Response): Promise<Error> {
  const text = (await res.text().catch(() => "")).trim();
  let message = text;
  try {
    const body: unknown = JSON.parse(text);
    if (body && typeof body === "object" && "error" in body) {
      const error = (body as { error: unknown }).error;
      if (typeof error === "string") message = CONFLICTS[error] ?? error;
      else if (error && typeof (error as RemoteError).message === "string") message = (error as RemoteError).message;
    }
  } catch { /* plain text */ }
  return new Error(message || `The request failed (${res.status}).`);
}

/** `path` as JSON; the reply's JSON, or the backend's refusal thrown. */
async function call<T>(path: string, init: RequestInit = {}): Promise<T> {
  const res = await apiFetch(`${BASE}${path}`, init);
  if (!res.ok) throw await failure(res);
  return res.json() as Promise<T>;
}

function send<T>(method: string, path: string, body?: unknown): Promise<T> {
  return call<T>(path, {
    method,
    headers: { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
}

const enc = encodeURIComponent;

export function listConnections(): Promise<RemoteConnectionView[]> {
  return call("/connections");
}

export function createConnection(input: ConnectionInput): Promise<RemoteConnectionView> {
  return send("POST", "/connections", input);
}

export function updateConnection(id: string, patch: ConnectionPatch): Promise<RemoteConnectionView> {
  return send("PATCH", `/connections/${enc(id)}`, patch);
}

/** Removes a server; refused, naming them, while sessions use it. */
export async function deleteConnection(
  id: string,
): Promise<{ ok: true } | { ok: false; sessions: SessionRef[] }> {
  const res = await apiFetch(`${BASE}/connections/${enc(id)}`, { method: "DELETE" });
  if (res.ok) return { ok: true };
  if (res.status === 409) {
    const body = (await res.clone().json().catch(() => null)) as { error?: string; sessions?: SessionRef[] } | null;
    if (body?.error === "in_use") return { ok: false, sessions: body.sessions ?? [] };
  }
  throw await failure(res);
}

/** The Tests under way, so `stopTests` can end them. */
const runningTests = new Set<AbortController>();

export async function testConnection(input: ConnectionInput): Promise<TestResult> {
  const controller = new AbortController();
  runningTests.add(controller);
  try {
    return await call<TestResult>("/connections/test", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(input),
      signal: controller.signal,
    });
  } finally {
    runningTests.delete(controller);
  }
}

/** Stops every Test under way: its request is aborted, which makes the
 *  backend drop it and stop its ssh, and its promise rejects. */
export function stopTests(): void {
  for (const controller of runningTests) controller.abort();
  runningTests.clear();
}

/** Connects and stays connected; a failure ends in the `error` state. */
export async function connectServer(id: string): Promise<ConnState> {
  return (await send<{ state: ConnState }>("POST", `/connections/${enc(id)}/connect`)).state;
}

export async function disconnectServer(id: string): Promise<ConnState> {
  return (await send<{ state: ConnState }>("POST", `/connections/${enc(id)}/disconnect`)).state;
}

/** Probes the server again, connecting first if need be. */
export function probeServer(id: string): Promise<ProbeResult> {
  return send("POST", `/connections/${enc(id)}/probe`);
}

/** A folder on the server, folders first. `null`: the server's default
 *  folder, else its home folder. `drives`: a Windows server's drives
 *  instead, as folders named like `C:\`. */
export function listServerDir(id: string, path: string | null, opts?: { drives?: boolean }): Promise<RemoteDirListing> {
  return send("POST", `/connections/${enc(id)}/list-dir`, opts?.drives ? { path, drives: true } : { path });
}

const attachmentsPath = (sessionId: string) => `/api/sessions/${enc(sessionId)}/remote-attachments`;

/** The servers attached to a session. */
export async function getAttachments(sessionId: string): Promise<AttachmentView[]> {
  const res = await apiFetch(attachmentsPath(sessionId));
  if (!res.ok) throw await failure(res);
  return res.json() as Promise<AttachmentView[]>;
}

/** Makes `items` the session's attached servers, all of them: one left out
 *  is detached. Takes effect from the session's next message. */
export async function putAttachments(sessionId: string, items: AttachmentInput[]): Promise<AttachmentView[]> {
  const res = await apiFetch(attachmentsPath(sessionId), {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(items),
  });
  if (!res.ok) throw await failure(res);
  return res.json() as Promise<AttachmentView[]>;
}

/** The user's ssh config hosts not saved yet. */
export function sshConfigHosts(): Promise<ConfigHost[]> {
  return call("/ssh-config-hosts");
}

/** The old Remote tab's hosts, as it stored them; the backend skips any it
 *  can't read. */
export function importLegacyHosts(hosts: unknown[]): Promise<{ imported: number; skipped: number }> {
  return send("POST", "/import", { hosts });
}

/** Opens `/ws/remote` as the signed-in user: the access token rides in the
 *  `token` query parameter (a socket can't send a header), beside the
 *  per-run API token. As `createSessionsWebSocket`: a missing token is asked
 *  for once more, forced, then refused. */
export async function openRemoteSocket(): Promise<WebSocket> {
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  let t = await window.fleetify?.getAccessToken();
  if (!t?.token) t = await window.fleetify?.getAccessToken({ force: true });
  if (!t?.token) throw new Error("No access token — sign in required");
  const url = `${protocol}//${window.location.host}/ws/remote?token=${encodeURIComponent(t.token)}`;
  return new WebSocket(await withApiTokenQuery(url));
}
