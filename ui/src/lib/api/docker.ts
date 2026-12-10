/** Docker for the Container source tab: daemon status, containers, images, folders, compose scaffold, agent probe. */
import { API_BASE, apiFetch, errorDetail } from "./client";

// ── Docker (Container tab) ──────────────────────────────────────
/** One entry of a folder listing. */
export interface DirEntry { name: string; type: "file" | "folder"; size: number | null }

export interface DockerStatus { installed: boolean; running: boolean; error: string | null }
export async function dockerStatus(): Promise<DockerStatus> {
  const res = await apiFetch(`${API_BASE}/docker/status`);
  if (!res.ok) return { installed: false, running: false, error: `status ${res.status}` };
  return res.json();
}

export interface DockerContainer {
  id: string;
  name: string;
  image: string;
  status: string;
  state: string;
}
export async function dockerContainers(): Promise<{ containers: DockerContainer[] }> {
  const res = await apiFetch(`${API_BASE}/docker/containers`);
  if (!res.ok) {
    throw new Error(await errorDetail(res, `docker ps failed (${res.status})`));
  }
  return res.json();
}

export async function dockerListDir(containerId: string, path: string): Promise<{ path: string; entries: DirEntry[] }> {
  const res = await apiFetch(`${API_BASE}/docker/list-dir`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ container_id: containerId, path }),
  });
  if (!res.ok) {
    throw new Error(await errorDetail(res, `docker list-dir failed (${res.status})`));
  }
  return res.json();
}

export interface DockerImage { name: string; size: string; id: string }
/** Local images for the run-from-image picker. Non-fatal on any failure —
 *  the field still accepts a typed registry image, the list is a shortcut. */
export async function dockerImages(): Promise<{ images: DockerImage[] }> {
  try {
    const res = await apiFetch(`${API_BASE}/docker/images`);
    if (!res.ok) return { images: [] };
    return await res.json();
  } catch {
    return { images: [] };
  }
}

/** Generate a starter docker-compose.yml: the picked image as a service
 *  beside a `dev` service the agent runs in. Refuses to overwrite an
 *  existing compose file. */
export async function dockerComposeScaffold(
  dir: string,
  image: string,
): Promise<{ file: string; agent_service: string; service: string }> {
  const res = await apiFetch(`${API_BASE}/docker/compose-scaffold`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ dir, image }),
  });
  if (!res.ok) {
    throw new Error(await errorDetail(res, `compose scaffold failed (${res.status})`));
  }
  return res.json();
}

export interface DockerAgentProbe { present: boolean; path: string }

/** Is the agent CLI installed inside this container? Drives the picker's
 *  preflight hint. Advisory only — the backend re-probes at spawn, because
 *  this answer goes stale as soon as the container is stopped or replaced. */
export async function dockerProbeAgent(containerId: string, agent = "claude"): Promise<DockerAgentProbe> {
  const res = await apiFetch(`${API_BASE}/docker/probe-agent`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ container_id: containerId, agent }),
  });
  if (!res.ok) {
    throw new Error(await errorDetail(res, `docker probe-agent failed (${res.status})`));
  }
  return res.json();
}
