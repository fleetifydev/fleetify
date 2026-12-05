/**
 * A server's connection state as a status pill: Settings → Remote's cards,
 * the source picker, and later the header chip all show it the same way.
 */
import type { ConnectionStatus } from "@/components/settings/shared/connection-status-pill";
import type { ConnState } from "@/lib/remote-api";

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
