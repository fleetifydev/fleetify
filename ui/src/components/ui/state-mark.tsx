import { Spinner } from "./spinner";

/** What a state mark can say. */
export type MarkKind = "idle" | "work" | "need" | "fail" | "done";

/** One family of state marks: a ring of the same size in every state, and what is inside it says the state.
 *  Empty, at rest. A turning arc, at work. A dot, waiting on the user. A cross, failed. A tick, done.
 *  A column of them reads as one line of rings; only the ones that call for the user carry a colour
 *  (amber waits, red fails), the rest take the text colour. */
export function StateMark({ kind, size = 12, className }: { kind: MarkKind; size?: number; className?: string }) {
  if (kind === "work") return <Spinner size={size} stroke={1.7} className={className} />;
  return (
    <svg className={`ui-mark ui-mark--${kind}${className ? ` ${className}` : ""}`} width={size} height={size} viewBox="0 0 16 16" aria-hidden style={{ flexShrink: 0 }}>
      <circle className="ui-mark-ring" cx="8" cy="8" r="6.65" fill="none" stroke="currentColor" strokeWidth="1.7" />
      {kind === "need" && <circle className="ui-mark-dot" cx="8" cy="8" r="2.7" fill="currentColor" />}
      {kind === "fail" && <path d="M5.75 5.75l4.5 4.5M10.25 5.75l-4.5 4.5" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" />}
      {kind === "done" && <path d="M5.1 8.35l2 2 3.8-4.2" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" />}
    </svg>
  );
}
