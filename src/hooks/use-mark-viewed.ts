import { useEffect } from "react";
import { isTerminalLinked, markViewed } from "@/lib/cli-sessions";
import type { Session } from "@/types/session";

/** Tells the backend the first time the chat view shows a terminal-linked
 *  row. A row the user opened no longer counts as untouched, so the 24 h
 *  clean-up of closed terminal sessions leaves it alone.
 *
 *  `session` is the row the view shows, or `undefined` while it shows none.
 *
 *  The effect is keyed on the row's id, not on the session object: the list
 *  poll hands back a new object for a row that is open elsewhere on every
 *  tick. So one open sends one request. A request that failed isn't repeated
 *  until the row is opened again. */
export function useMarkViewed(session: Session | undefined): void {
  const unviewedId = session && isTerminalLinked(session) && session.viewed_at == null
    ? session.id
    : null;
  useEffect(() => {
    if (unviewedId !== null) markViewed(unviewedId).catch(() => {});
  }, [unviewedId]);
}
