/**
 * A request for the Diff view to show the branch's changes, from the branch
 * strip's +/− counts. Kept here as well as sent as an event, so a Diff view
 * that mounts after the click (it wasn't open yet) still takes it.
 */
import type { DiffScope } from "./fs-api";

let pending: DiffScope | null = null;

/** Ask the Diff view, open or about to open, to load again on `scope`. */
export function askDiff(scope: DiffScope): void {
  pending = scope;
  window.dispatchEvent(new CustomEvent("fleet:diff-refresh", { detail: { scope } }));
}

/** The scope asked for and not yet taken, taken now. */
export function takeDiffAsk(): DiffScope | null {
  const s = pending;
  pending = null;
  return s;
}
