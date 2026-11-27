import type { Session } from "@/types/session";

/** Is this row tied to a CLI session outside Fleetify?
 *
 *  True when the backend surfaced it from a terminal (`cli`) or from the
 *  background supervisor (`claude-bg`), and for a row Fleetify already had
 *  that was seen open elsewhere at least once.
 *
 *  Mirrors `is_terminal_linked` and `TERMINAL_LINKED_SQL` in
 *  `crates/fleetify-backend/src/services/cli_sessions/mod.rs`; keep the three
 *  equal. */
export function isTerminalLinked(s: Pick<Session, "origin" | "external_seen_at">): boolean {
  return s.origin === "cli" || s.origin === "claude-bg" || s.external_seen_at != null;
}
