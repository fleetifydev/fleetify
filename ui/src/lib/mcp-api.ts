import { apiFetch } from "./api";

export type MCPType = "stdio" | "http" | "sse" | "ws";

/** Options every server may carry (read by Fleetify, never passed to the
 *  agents). `${VAR}` in `env`/`headers` values reads the environment. */
export interface ServerOptions {
  /** Turned off: no session gets the server. */
  disabled?: boolean;
  /** Tools that run without asking. */
  autoApprove?: string[];
}

/** Sign-in settings of a remote server. Discovery fills in the endpoints;
 *  the user's own client names its authorization server's metadata. */
export interface OAuthSettings {
  client_id?: string;
  client_secret?: string;
  auth_server_metadata_url?: string;
  scopes?: string;
  [key: string]: unknown;
}

export interface StdioConfig extends ServerOptions {
  type: "stdio";
  command: string;
  args?: string[];
  env?: Record<string, string>;
}

interface RemoteConfig extends ServerOptions {
  url: string;
  headers?: Record<string, string>;
  oauth?: OAuthSettings;
  /** Signed in through a built-in provider (a plugin's Gmail server through
   *  Google): its Connect runs that provider's sign-in. */
  auth?: { provider: string };
  description?: string;
  /** A command whose JSON output is added to the headers. */
  headersHelper?: string;
}

export interface HttpConfig extends RemoteConfig {
  type: "http";
}

export interface SseConfig extends RemoteConfig {
  type: "sse";
}

/** A WebSocket server (`ws://` or `wss://`), reached through Fleetify's
 *  gateway so every agent can use it. */
export interface WsConfig extends RemoteConfig {
  type: "ws";
}

export type MCPConfig = StdioConfig | HttpConfig | SseConfig | WsConfig;

export type MCPStatus = "connected" | "auth_needed" | "failed" | "checking" | "unknown";

export interface MCPProbe {
  name: string;
  status: MCPStatus;
  tool_count: number;
  tools: { name: string; description?: string }[];
  error: string | null;
  auth_hint: string | null;
  probed_at: string | null;
}

export interface MCPServerRow {
  name: string;
  config: MCPConfig;
  /** Why some sessions leave this server out because of its name (one an
   *  older build accepted), so the user knows to rename it. */
  warning?: string | null;
  status: MCPProbe;
}

async function handle<T>(res: Response): Promise<T> {
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  const data = text ? JSON.parse(text) : null;
  if (!res.ok) {
    const message = (data && (data.detail || data.message)) || `HTTP ${res.status}`;
    throw new Error(message);
  }
  return data as T;
}

export async function listServers(): Promise<MCPServerRow[]> {
  const res = await apiFetch("/api/mcp/servers");
  return handle(res);
}

export async function addServer(name: string, config: MCPConfig): Promise<MCPServerRow> {
  const res = await apiFetch("/api/mcp/servers", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, config }),
  });
  return handle(res);
}

export async function updateServer(name: string, config: MCPConfig): Promise<MCPServerRow> {
  const res = await apiFetch(`/api/mcp/servers/${encodeURIComponent(name)}`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ config }),
  });
  return handle(res);
}

export async function deleteServer(name: string): Promise<void> {
  const res = await apiFetch(`/api/mcp/servers/${encodeURIComponent(name)}`, {
    method: "DELETE",
  });
  return handle(res);
}

export async function probeServer(name: string): Promise<MCPProbe> {
  const res = await apiFetch(`/api/mcp/servers/${encodeURIComponent(name)}/probe`, {
    method: "POST",
  });
  return handle(res);
}

export async function probeAll(): Promise<Record<string, MCPProbe>> {
  const res = await apiFetch("/api/mcp/probe-all", { method: "POST" });
  return handle(res);
}

export async function getConfigPath(): Promise<string> {
  const res = await apiFetch("/api/mcp/config-path");
  const data = await handle<{ path: string }>(res);
  return data.path;
}

export async function openConfig(): Promise<void> {
  const res = await apiFetch("/api/mcp/open-config", { method: "POST" });
  await handle(res);
}

export async function startAuth(name: string): Promise<string> {
  const res = await apiFetch(`/api/mcp/servers/${encodeURIComponent(name)}/auth/start`, {
    method: "POST",
  });
  // The backend returns HTTP 200 with { ok:false, error } when it can't start
  // (no oauth block, discovery/registration failed). handle() only throws on
  // non-2xx, so surface that error here instead of returning undefined (which
  // would leave the UI stuck opening nothing and polling forever).
  const data = await handle<{ ok?: boolean; authorize_url?: string; error?: string }>(res);
  if (!data.authorize_url) {
    throw new Error(data.error || "Could not start authentication for this server");
  }
  return data.authorize_url;
}

export async function signOut(name: string): Promise<void> {
  const res = await apiFetch(`/api/mcp/servers/${encodeURIComponent(name)}/auth/signout`, {
    method: "POST",
  });
  await handle(res);
}

/** One setting an MCP bundle asks for (its manifest's `user_config`). */
export interface BundleSetting {
  type?: "string" | "number" | "boolean" | "directory" | "file";
  title?: string;
  description?: string;
  required?: boolean;
  sensitive?: boolean;
  default?: unknown;
  multiple?: boolean;
}

/** What an inspected MCP bundle shows before it installs. */
export interface BundleSummary {
  id: string;
  name: string;
  display_name?: string | null;
  version?: string | null;
  description?: string | null;
  server_type?: string | null;
  server_name: string;
  user_config: Record<string, BundleSetting>;
  tools: { name: string; description?: string }[];
}

/** Read an MCP bundle file (`.mcpb` / `.dxt`) and keep it for install. */
export async function inspectBundle(file: ArrayBuffer): Promise<BundleSummary> {
  const res = await apiFetch("/api/mcp/mcpb/inspect", {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream" },
    body: file,
  });
  const r = await handle<{ ok: boolean; bundle?: BundleSummary; error?: string }>(res);
  if (!r.ok || !r.bundle) throw new Error(r.error ?? "Couldn't read the bundle.");
  return r.bundle;
}

/** Install an inspected bundle with the user's settings: the server's name. */
export async function installBundle(id: string, userConfig: Record<string, unknown>): Promise<string> {
  const res = await apiFetch("/api/mcp/mcpb/install", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ id, user_config: userConfig }),
  });
  const r = await handle<{ ok: boolean; server?: string; error?: string }>(res);
  if (!r.ok || !r.server) throw new Error(r.error ?? "Couldn't install the bundle.");
  return r.server;
}
