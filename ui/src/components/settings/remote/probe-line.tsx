/**
 * What a server's last probe found: each CLI agent installed there and
 * whether it is signed in. On a Windows server, a line below it names the
 * first thing there that stops agents or the Git panel.
 */
import { Fragment } from "react";
import type { AgentProbe, ProbeResult, WindowsProbe } from "@/lib/remote-api";
import { agentName } from "./labels";

const lineStyle: React.CSSProperties = { fontSize: 12, lineHeight: 1.5, color: "var(--c-low)" };

function agentLabel(agent: AgentProbe): { text: string; color: string } {
  const name = agentName(agent);
  if (agent.signed_in === true) return { text: `${name} ✓ signed in`, color: "var(--c-med)" };
  if (agent.signed_in === false) return { text: `${name} — sign in`, color: "rgb(202,138,4)" };
  return { text: name, color: "var(--c-med)" };
}

/** The first thing on a Windows server that stops agents or the Git
 *  panel; null when nothing does. */
function windowsBlocker(windows: WindowsProbe): string | null {
  if (!windows.full_language) {
    return "PowerShell here runs in Constrained Language mode, so Fleetify can't run anything on this server.";
  }
  if (!windows.git) return "Git for Windows isn't installed here. Claude Code and the Git panel need it.";
  return null;
}

export function ProbeLine({ probe, probing }: { probe: ProbeResult | null; probing: boolean }) {
  if (probing) return <div style={lineStyle}>Checking what's on this server…</div>;
  if (!probe) return null;
  const blocker = probe.windows ? windowsBlocker(probe.windows) : null;
  const installed = probe.agents.filter((a) => a.path !== null);
  const agents = installed.length === 0 ? (
    <div style={lineStyle}>No agents found on this server.</div>
  ) : (
    <div style={{ ...lineStyle, display: "flex", flexWrap: "wrap", columnGap: 6 }}>
      <span>On this server:</span>
      {installed.map((agent, i) => {
        const { text, color } = agentLabel(agent);
        return (
          <Fragment key={agent.provider_id}>
            {i > 0 && <span aria-hidden style={{ color: "var(--c-dim)" }}>·</span>}
            <span style={{ color }}>{text}</span>
          </Fragment>
        );
      })}
    </div>
  );
  if (!blocker) return agents;
  return (
    <>
      {agents}
      <div style={lineStyle}>{blocker}</div>
    </>
  );
}
