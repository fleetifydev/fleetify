/**
 * Saved servers as the API returns them, for Settings → Remote's tests.
 */
import type { AgentProbe, ConnState, ProbeResult, RemoteConnectionView } from "@/lib/remote-api";

export const CONNECTED: ConnState = { kind: "connected", latency_ms: 34, since: "2026-11-29T10:00:00+00:00" };

export function view(over: Partial<RemoteConnectionView> = {}): RemoteConnectionView {
  return {
    id: "c1",
    user_id: "u1",
    name: "staging",
    kind: "ssh",
    ssh_alias: null,
    host: "10.0.0.5",
    user: "ubuntu",
    port: null,
    identity_file: null,
    default_path: null,
    default_mode: "run",
    policy: "ask",
    forward_api_keys: false,
    created_at: "2026-11-29T10:00:00+00:00",
    updated_at: "2026-11-29T10:00:00+00:00",
    state: { kind: "disconnected" },
    probe: null,
    ...over,
  };
}

export function agent(provider_id: string, over: Partial<AgentProbe> = {}): AgentProbe {
  return {
    provider_id,
    binary: provider_id,
    path: `/usr/local/bin/${provider_id}`,
    version: "1.0.0",
    signed_in: null,
    ...over,
  };
}

export function probe(over: Partial<ProbeResult> = {}): ProbeResult {
  return {
    platform: "posix",
    os: "Ubuntu 24.04",
    arch: "x86_64",
    shell: "/bin/bash",
    home: "/home/ubuntu",
    path: "/usr/local/bin:/usr/bin",
    agents: [],
    probed_at: "2026-11-29T10:00:00+00:00",
    ...over,
  };
}
