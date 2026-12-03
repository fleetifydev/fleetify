/** What a session's use reads as, in one short piece of text: on a subscription its plan's tightest
 *  window ("5-hour 42%"), on an API key what it cost ("$1.20"), and while the billing is unknown an
 *  API-price estimate ("≈$1.20"). The tooltip says which, and when the window resets. */
import { useShallow } from "zustand/react/shallow";
import { lineOfUse, pickView, useUsageStore } from "@/stores/usage-store";

export function UseText({ session, className }: { session: { id: string; tool?: string | null; account_id?: string | null; budget_used?: number }; className?: string }) {
  const st = useUsageStore(useShallow(pickView));
  const line = lineOfUse(session, st);
  if (!line) return null;
  const tone = line.kind === "plan" ? `use-plan s-${line.status}` : line.estimate ? "use-money is-estimate" : "use-money";
  return <span className={`use-text ${tone}${className ? ` ${className}` : ""}`} title={line.title}>{line.text}</span>;
}
