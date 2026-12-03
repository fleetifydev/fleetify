/** What a session is going through right now, in a few words: "API overloaded · retrying 2/10 in 8s",
 *  "Compacting the conversation…", "Switched to Sonnet", "Thinking · ~2k tokens". Nothing when all is
 *  plain. Without it an agent stuck on retries just looks frozen. */
import { useUsageStore } from "@/stores/usage-store";

export function LiveText({ sessionId, className }: { sessionId: string; className?: string }) {
  const l = useUsageStore(s => s.live[sessionId]);
  if (!l) return null;
  return <span className={`live-text t-${l.tone}${className ? ` ${className}` : ""}`} title={l.text}>{l.text}</span>;
}
