/**
 * A request for a Diff view to show the branch's changes, from the branch
 * strip's +/− counts, for one workspace panel ("main", or a split pane's
 * session id). Kept here as well as sent as an event, so a Diff view that
 * mounts after the click (it wasn't open yet) still takes it, and only the
 * panel it was meant for does.
 */
import type { DiffScope } from "./fs-api";

const pending = new Map<string, DiffScope>();

/** Ask the Diff view of panel `key`, open or about to open, to load again on `scope`. */
export function askDiff(key: string, scope: DiffScope): void {
  pending.set(key, scope);
  window.dispatchEvent(new CustomEvent("fleet:diff-refresh", { detail: { key, scope } }));
}

/** The scope asked of panel `key` and not yet taken, taken now. */
export function takeDiffAsk(key: string): DiffScope | null {
  const s = pending.get(key) ?? null;
  pending.delete(key);
  return s;
}
