/**
 * What a server's last probe found: each CLI agent installed there and
 * whether it is signed in. A Windows server can't run agents yet.
 */
import { Fragment } from "react";
import type { AgentProbe, ProbeResult } from "@/lib/remote-api";
import { agentName } from "./labels";

const lineStyle: React.CSSProperties = { fontSize: 12, lineHeight: 1.5, color: "var(--c-low)" };

function agentLabel(agent: AgentProbe): { text: string; color: string } {
  const name = agentName(agent);
  if (agent.signed_in === true) return { text: `${name} ✓ signed in`, color: "var(--c-med)" };
  if (agent.signed_in === false) return { text: `${name} — sign in`, color: "rgb(202,138,4)" };
  return { text: name, color: "var(--c-med)" };
}

export function ProbeLine({ probe, probing }: { probe: ProbeResult | null; probing: boolean }) {
  if (probing) return <div style={lineStyle}>Checking what's on this server…</div>;
  if (!probe) return null;
  if (probe.platform === "windows") {
    return <div style={lineStyle}>Windows server — agents can't run here until Windows support lands.</div>;
  }
  const installed = probe.agents.filter((a) => a.path !== null);
  if (installed.length === 0) return <div style={lineStyle}>No agents found on this server.</div>;
  return (
    <div style={{ ...lineStyle, display: "flex", flexWrap: "wrap", columnGap: 6 }}>
      <span>On this server:</span>
      {installed.map((agent, i) => {
        const { text, color } = agentLabel(agent);
        return (
          <Fragment key={agent.provider_id}>
            {i > 0 && <span aria-hidden style={{ color: "var(--c-ghost)" }}>·</span>}
            <span style={{ color }}>{text}</span>
          </Fragment>
        );
      })}
    </div>
  );
}
