/**
 * A server's connection state as a status pill: Settings → Remote's cards,
 * the source picker, the Servers chip and the header's run indicator all
 * show it the same way.
 */
import type { ConnectionStatus } from "@/components/settings/shared/connection-status-pill";
import type { ConnState } from "@/lib/remote-api";

/** The status pill's dot colours, for a dot without its label. */
export const DOT_COLORS: Record<ConnectionStatus, string> = {
  activated: "rgb(64,180,120)",
  connected: "rgb(64,180,120)",
  needs_setup: "var(--c-ghost)",
  error: "rgb(248,113,113)",
  testing: "rgb(234,179,8)",
};

export function pillFor(state: ConnState): { status: ConnectionStatus; label: string } {
  switch (state.kind) {
    case "connected":
      return {
        status: "connected",
        label: state.latency_ms === null ? "Connected" : `Connected · ${state.latency_ms} ms`,
      };
    case "connecting":
      return { status: "testing", label: "Connecting…" };
    case "needs_you":
      return { status: "testing", label: "Needs you" };
    case "error":
      return { status: "error", label: state.message };
    case "disconnected":
      return { status: "needs_setup", label: "Not connected" };
  }
}

/** What to say under an error Fleetify is about to try again by itself, so
 *  it doesn't read as given up; null otherwise. The pill stays the error's. */
export function retryNote(state: ConnState): string | null {
  return state.kind === "error" && state.retrying ? "Fleetify will try again shortly." : null;
}

/** What a pane that reads a server's files says while its connection isn't
 *  up, and the action that fixes it: the Files, Diff and File panes' gate,
 *  and the File pane's banner. Null while connected. */
export function paneGateCopy(
  state: ConnState,
  server: string,
): { line: string; action: "Connect" | "Reconnect" | "Sign in" | null } | null {
  switch (state.kind) {
    case "connected":
      return null;
    case "disconnected":
      return { line: `Not connected to ${server}.`, action: "Connect" };
    case "connecting":
      return { line: `Connecting to ${server}…`, action: null };
    case "needs_you":
      return { line: `${server} needs you to sign in to the server.`, action: "Sign in" };
    case "error":
      return { line: state.message, action: "Reconnect" };
  }
}
