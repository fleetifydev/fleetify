/**
 * The agent's face in the transcript: its provider's mark in a small tile,
 * set in a column to the left of what the agent did, so a created agent, a
 * dispatch to it, its result and its reports read as messages from that
 * agent. The tool comes from the agent's session when the app has it, else
 * from what the card knows (a spawn's draft); without either, a plain bot.
 */
import type { CSSProperties, ReactNode } from "react";
import { Bot } from "lucide-react";
import { ProviderLogo, providerName } from "@/components/ui/provider-logo";
import { useAppStore } from "@/stores/app-store";

/** The tile's side, in px. The mark inside stays under 16px, where every
 *  provider logo is drawn for small sizes. */
const TILE = 22;
const MARK = 14;

/** The agent's tool: its session's, else `fallback`. A store without a
 *  session list (a card rendered on its own) falls back the same way. */
export function useAgentTool(agentId: string | null | undefined, fallback?: string | null): string | null {
  const tool = useAppStore((s) => (agentId ? s.sessions?.find((x) => x.id === agentId)?.tool : undefined));
  return tool || fallback || null;
}

const PULSE_CSS = `@keyframes agent-avatar-pulse{0%,100%{box-shadow:0 0 0 0 rgba(var(--fg-rgb),0.10)}50%{box-shadow:0 0 0 3px rgba(var(--fg-rgb),0.06)}}`;

export function AgentAvatar({ tool, busy, title }: {
  tool: string | null;
  /** The agent is at work on what this row shows: the tile breathes. */
  busy?: boolean;
  /** Hover text; defaults to the provider's name. */
  title?: string;
}) {
  const style: CSSProperties = {
    width: TILE, height: TILE, flexShrink: 0,
    display: "inline-flex", alignItems: "center", justifyContent: "center",
    borderRadius: 7,
    background: "var(--c-srf)",
    border: "1px solid var(--c-brd)",
    animation: busy ? "agent-avatar-pulse 1.6s ease-in-out infinite" : undefined,
  };
  const label = title ?? (tool && tool !== "auto" ? providerName(tool) : "Agent");
  return (
    <span style={style} title={label} aria-hidden>
      {busy && <style>{PULSE_CSS}</style>}
      {tool ? <ProviderLogo tool={tool} size={MARK} /> : <Bot size={MARK} style={{ color: "var(--c-dim)" }} />}
    </span>
  );
}

/** A transcript row with the agent's avatar in the left column and the
 *  row's content beside it. The content starts 2px down, so a first line of
 *  12-13px text sits on the tile's middle and longer content runs on below. */
export function AgentRow({ tool, busy, title, children }: {
  tool: string | null;
  busy?: boolean;
  title?: string;
  children: ReactNode;
}) {
  return (
    <div style={{ display: "flex", alignItems: "flex-start", gap: 10 }}>
      <AgentAvatar tool={tool} busy={busy} title={title} />
      <div style={{ flex: 1, minWidth: 0, paddingTop: 2 }}>{children}</div>
    </div>
  );
}
