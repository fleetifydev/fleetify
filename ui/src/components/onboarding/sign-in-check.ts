/**
 * Is a CLI agent really signed in? For onboarding's verify step.
 *
 * The scan reads credential files, and those can outlive the sign-in they
 * record: an expired Grok session stays on disk. For the agents
 * below, model discovery opens a real ACP session, which the agent refuses
 * while it's signed out; the backend records the refusal, and every scan
 * reports it from then on. So a row the scan calls ready is checked live
 * first, where the agent allows it.
 */
import { apiScanProviders, fetchAgentModels, type ProviderScan } from "@/lib/api";

/** Agents whose model discovery opens a session, and so proves a sign-in.
 *  (Claude Code and Codex answer through their own status commands, Hermes'
 *  discovery reads an inventory, and OpenCode needs no sign-in.) */
const LIVE_SIGN_IN_CHECK_AGENTS: readonly string[] = ["grok-build", "github-copilot"];

/** How long the live check may take before the scan's answer stands. */
const LIVE_SIGN_IN_CHECK_TIMEOUT_MS = 20_000;

/** The scan after checking `agentId` live: `scan` itself for agents without a
 *  live check, or when the check can't finish in time. */
export async function scanAfterLiveSignInCheck(
  agentId: string,
  scan: ProviderScan,
  timeoutMs = LIVE_SIGN_IN_CHECK_TIMEOUT_MS,
): Promise<ProviderScan> {
  if (!LIVE_SIGN_IN_CHECK_AGENTS.includes(agentId)) return scan;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const answered = await Promise.race([
    // A fresh probe: the list cached at startup would answer for up to
    // two minutes without trying the key or sign-in just entered.
    fetchAgentModels(agentId, undefined, { refresh: true }).then(() => true),
    new Promise<false>((resolve) => {
      timer = setTimeout(() => resolve(false), timeoutMs);
    }),
  ]);
  clearTimeout(timer);
  if (!answered) return scan;
  return (await apiScanProviders().catch(() => null)) ?? scan;
}
