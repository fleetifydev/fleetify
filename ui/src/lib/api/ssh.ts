/** SSH hosts for the Remote source tab: test a target, list a remote folder, known hosts. */
import { API_BASE, apiFetch } from "./client";

// ── SSH (Remote tab) ────────────────────────────────────────────
export interface SshTarget {
  host: string;
  user: string;
  port?: number;
  identity_file?: string | null;
}

export async function sshTest(t: SshTarget): Promise<{ ok: boolean; error?: string }> {
  const res = await apiFetch(`${API_BASE}/ssh/test`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(t),
  });
  if (!res.ok) {
    const data = await res.json().catch(() => ({} as { detail?: string }));
    throw new Error(data.detail ?? `ssh test failed (${res.status})`);
  }
  return res.json();
}

export interface SshDirEntry { name: string; type: "file" | "folder"; size: number | null }
export async function sshListDir(t: SshTarget & { path?: string }): Promise<{ path: string; entries: SshDirEntry[] }> {
  const res = await apiFetch(`${API_BASE}/ssh/list-dir`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(t),
  });
  if (!res.ok) {
    const data = await res.json().catch(() => ({} as { detail?: string }));
    throw new Error(data.detail ?? `ssh list-dir failed (${res.status})`);
  }
  return res.json();
}

/** Hosts auto-discovered from the user's ~/.ssh/config. The label is
 *  the Host alias (so the UI can show "my-prod" instead of an IP). */
export interface SshKnownHost {
  label: string;
  host: string;
  user: string;
  port: number;
  identity_file: string | null;
}
export async function sshKnownHosts(): Promise<{ hosts: SshKnownHost[] }> {
  const res = await apiFetch(`${API_BASE}/ssh/known-hosts`);
  if (!res.ok) {
    // Non-fatal — return empty so the panel still lets the user add manually.
    return { hosts: [] };
  }
  return res.json();
}
