/**
 * What a turn reports about itself: env, turn stats, live activity, the
 * route an Auto turn took, context fill, the account's usage windows and
 * cost. Called from `WSManager.handleEvent`.
 */
import type { WSManager } from "../../ws-manager";
import type { WSServerMessage } from "@/types/chat";
import { providerOf, useUsageStore } from "@/stores/usage-store";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** `env` */
export function onEnv(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "env" }>, _store: ChatStore): void {
  if (data.env && typeof data.env === "object") useUsageStore.getState().setEnv(sessionId, data.env as Record<string, unknown>);
}

/** `turn_stats` */
export function onTurnStats(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "turn_stats" }>, _store: ChatStore): void {
  useUsageStore.getState().addTurn(sessionId, data as Record<string, unknown>);
}

/** `live` */
export function onLive(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "live" }>, _store: ChatStore): void {
  useUsageStore.getState().setLive(sessionId, data.kind, (data.detail ?? {}) as Record<string, unknown>);
}

/** `routed` */
export function onRouted(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "routed" }>, _store: ChatStore): void {
  useUsageStore.getState().setRouted(sessionId, data);
}

/** `context` */
export function onContext(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "context" }>, _store: ChatStore): void {
  if (typeof data.used === "number" && typeof data.window === "number") useUsageStore.getState().setContext(sessionId, data.used, data.window);
}

/** `usage` */
export function onUsage(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "usage" }>, _store: ChatStore): void {
  // how the agent is billed and its plan's windows (bridges/usage.rs): kept per account,
  // shown instead of an API-priced cost when it runs on a subscription
  const sess = useAppStore.getState().sessions.find(x => x.id === sessionId);
  const provider = typeof data.provider === "string" ? data.provider : providerOf(sess?.tool);
  const account = sess?.account_id || useUsageStore.getState().defaults[provider] || "system";
  useUsageStore.getState().ingest(sessionId, { provider, account }, data as { billing?: unknown; plan?: unknown; windows?: unknown });
}

/** `cost` */
export function onCost(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "cost" }>, store: ChatStore): void {
  mgr.flushDelta(sessionId); // Commit any buffered text before finalizing
  mgr.flushThinking(sessionId);
  mgr.flushCitations(sessionId);
  // Same stale-snapshot fix as case "status" above — read fresh.
  const current = useChatStore.getState().sessions[sessionId];
  const usage = data.usage as Record<string, number> | undefined;
  const costUsd = typeof data.cost_usd === "number" ? data.cost_usd : undefined;
  const model = typeof data.model === "string" ? data.model : undefined;
  if (current && current.contentSoFar.length > 0) {
    // Normal path: cost arrives WITH or before status:done. Finalize
    // the streaming content into a fresh assistant message that
    // carries the cost/usage right away.
    store.finalizeAssistantMessage(
      sessionId,
      crypto.randomUUID(),
      current.contentSoFar,
      model,
      costUsd,
      usage,
    );
    // As on `status: done`: a follow-up turn with agent histories
    // goes on with the exchange.
    if (data.continues) store.continueStreaming(sessionId);
    else store.clearStreaming(sessionId);
  } else {
    // Race path: status:done already finalized the content (which
    // emptied contentSoFar) and THEN cost arrived. The previous
    // version dropped this data on the floor — the assistant
    // message stayed cost-less. Patch cost/usage onto the
    // already-finalized last assistant message.
    store.attachCostToLastAssistant(sessionId, costUsd, usage, model);
  }
}
