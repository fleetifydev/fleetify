/**
 * How Settings → Remote names a server's settings and what it found there:
 * the card shows them, and the dialog offers the same choices.
 */
import { providerName } from "@/components/ui/provider-logo";
import type { AgentProbe, DefaultMode, Policy, ProbeResult, RemoteConnection } from "@/lib/remote-api";

export const MODES: { value: DefaultMode; label: string }[] = [
  { value: "run", label: "Run on server" },
  { value: "attach", label: "Attach" },
];

export const POLICIES: { value: Policy; label: string }[] = [
  { value: "read_only", label: "Read only" },
  { value: "ask", label: "Ask first" },
  { value: "full", label: "Full" },
];

export const modeLabel = (mode: DefaultMode) => MODES.find((m) => m.value === mode)?.label ?? mode;
export const policyLabel = (policy: Policy) => POLICIES.find((p) => p.value === policy)?.label ?? policy;

/** Where the server is: `user@host:port` as entered, or the ssh config
 *  alias it was picked as. */
export function destination(c: Pick<RemoteConnection, "ssh_alias" | "host" | "user" | "port">): string {
  const user = c.user ? `${c.user}@` : "";
  if (c.ssh_alias) return `${user}${c.ssh_alias} (from ~/.ssh/config)`;
  return `${user}${c.host ?? ""}${c.port ? `:${c.port}` : ""}`;
}

/** The system the probe found, as `Ubuntu 24.04 x86_64`; empty when it
 *  told nothing. */
export function systemLabel(probe: ProbeResult | null): string {
  return probe ? [probe.os, probe.arch].filter(Boolean).join(" ") : "";
}

/** An agent's display name, as the rest of the app shows it; its binary
 *  when the renderer doesn't know the agent yet. */
export function agentName(agent: AgentProbe): string {
  const name = providerName(agent.provider_id);
  return name === "Custom" ? agent.binary : name;
}
