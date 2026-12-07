/**
 * The card a sidebar session row shows under a resting pointer.
 *
 * The chat input's surface (its colour, a hairline edge, radius 12). Top: the
 * agent's logo, the session's title and what it is at, in the row's words.
 * Under a hairline, a short table of where it works: the folder, the branch,
 * the model and, when it changed files, the diff stat; its cost when known.
 *
 * Presentational: branch + diff come from `useSessionGitContext`, what it is
 * at from the chat store.
 */
import { ProviderLogo } from "@/components/ui/provider-logo";
import { Spinner } from "@/components/ui/spinner";
import { CLI_MODEL_LABELS } from "@/lib/picker-groups";
import { useShallow } from "zustand/react/shallow";
import { useChatStore } from "@/stores/chat-store";
import type { Session } from "@/types/session";
import type { SessionGitContext } from "@/hooks/use-session-git-context";
import { agentDetail } from "./agent-detail";

interface Props {
  session: Session;
  gitContext: SessionGitContext | null;
  /** what its use reads as (usage-store's lineOfUse): a plan window on a
   *  subscription, a price only on an API key */
  cost?: string | null;
}

/** Last two path segments, joined with the separator the path itself uses
 *  (so Windows paths stay `Desktop\fleetify`, POSIX stay `Desktop/fleetify`). */
function pathTail(path: string | null | undefined): string {
  if (!path) return "";
  const sep = path.includes("\\") ? "\\" : "/";
  const parts = path.split(/[/\\]/).filter(Boolean);
  return parts.slice(-2).join(sep);
}

/** Tokens each of the session's replies took (input and output), oldest
 *  first: the card's usage chart. Empty while its chat isn't loaded here. */
function useTurnTokens(sessionId: string): number[] {
  return useChatStore(useShallow(s => {
    const out: number[] = [];
    for (const m of s.sessions[sessionId]?.messages ?? []) {
      if (m.role !== "assistant" || !m.usage) continue;
      const t = (m.usage.input_tokens ?? 0) + (m.usage.output_tokens ?? 0) + (m.usage.cache_write_tokens ?? 0);
      if (t > 0) out.push(t);
    }
    return out;
  }));
}

const compact = (n: number) => n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(n >= 1e4 ? 0 : 1)}k` : String(n);

/** What the session has used, turn by turn: a bar per reply (the last 28),
 *  the total under it. */
function UsageChart({ turns, plan }: { turns: number[]; plan?: string | null }) {
  const shown = turns.slice(-28);
  const max = Math.max(...shown, 1);
  const total = turns.reduce((a, b) => a + b, 0);
  const W = 252, H = 34, gap = 3, n = Math.max(shown.length, 1), bw = Math.min(18, (W - gap * (n - 1)) / n);
  return (
    <div className="spc-usage">
      <svg width={W} height={H} viewBox={`0 0 ${W} ${H}`} aria-hidden>
        {shown.map((t, i) => {
          const h = Math.max(2, (t / max) * (H - 2));
          const last = i === shown.length - 1;
          return <rect key={i} x={i * (bw + gap)} y={H - h} width={bw} height={h} rx={Math.min(2.5, bw / 2)} className={last ? "is-last" : undefined} />;
        })}
      </svg>
      <div className="spc-usage__line">
        <b>{compact(total)} tokens</b>
        <span>{turns.length} {turns.length === 1 ? "reply" : "replies"}{plan ? ` · ${plan}` : ""}</span>
      </div>
    </div>
  );
}

export function SessionPreviewCard({ session, gitContext, cost }: Props) {
  const folder = pathTail(session.project_path);
  const branch = gitContext?.branch ?? session.worktree_branch ?? null;
  const modelLabel = (session.model_name && CLI_MODEL_LABELS[session.model_name]) || session.model_name || "";
  const plus = gitContext?.plus ?? 0;
  const minus = gitContext?.minus ?? 0;
  const hasDiff = plus > 0 || minus > 0;
  const detail = useChatStore(s => agentDetail(s.sessions[session.id]));
  const turns = useTurnTokens(session.id);
  const state = session.status === "waiting" || session.external_state === "needs_you" ? "waiting"
    : session.status === "running" || session.status === "starting" || session.external_state === "working" ? "running"
    : session.status === "error" ? "error" : "idle";
  const word = state === "waiting" ? "Your turn" : state === "running" ? "Working" : state === "error" ? "Failed" : "Idle";

  return (
    <div className="spc">
      <div className="spc-head">
        <ProviderLogo tool={session.tool} size={16} />
        <div className="spc-id">
          <div className="spc-title">{session.title}</div>
          <div className={`spc-state s-${state}`}>
            {state === "running" && <Spinner size={10} stroke={1.8} />}
            <b>{word}</b>
            {detail && <span>{detail}</span>}
          </div>
        </div>
      </div>
      <div className="spc-rows">
        {folder && <div className="spc-row"><span>Folder</span><code>{folder}</code></div>}
        {branch && <div className="spc-row"><span>Branch</span><code>{branch}</code></div>}
        {modelLabel && <div className="spc-row"><span>Model</span><em>{modelLabel}</em></div>}
        {hasDiff && (
          <div className="spc-row"><span>Changes</span>
            <em className="spc-diff"><i className="p">+{plus}</i><i className="m">-{minus}</i></em>
          </div>
        )}
        {cost && !turns.length && <div className="spc-row"><span>Usage</span><em>{cost}</em></div>}
      </div>
      {/* a plan window only when it says how much ("5-hour 42%"), not "Weekly ok" */}
      {turns.length > 0 && <UsageChart turns={turns} plan={cost && /[0-9]/.test(cost) ? cost : null} />}
    </div>
  );
}
