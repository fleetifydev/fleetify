/**
 * A server's connection state as the status pill shows it, in Settings →
 * Remote, the source picker and later the header chip.
 */
import { describe, expect, it } from "vitest";
import { pillFor, retryNote } from "../status";

describe("pillFor", () => {
  it("maps every connection state to a pill", () => {
    expect(pillFor({ kind: "connected", latency_ms: 34, since: "x" })).toEqual({ status: "connected", label: "Connected · 34 ms" });
    expect(pillFor({ kind: "connected", latency_ms: null, since: "x" })).toEqual({ status: "connected", label: "Connected" });
    expect(pillFor({ kind: "connecting" })).toEqual({ status: "testing", label: "Connecting…" });
    expect(pillFor({ kind: "needs_you", prompt_id: "p" })).toEqual({ status: "testing", label: "Needs you" });
    expect(pillFor({ kind: "error", error: "auth_failed", message: "staging refused the sign-in.", detail: "", retrying: false })).toEqual({ status: "error", label: "staging refused the sign-in." });
    expect(pillFor({ kind: "disconnected" })).toEqual({ status: "needs_setup", label: "Not connected" });
  });

  it("keeps an error's pill while Fleetify tries again: the note under it says so", () => {
    const failed = { kind: "error", error: "unreachable", message: "Can't reach staging.", detail: "" } as const;
    expect(pillFor({ ...failed, retrying: true })).toEqual(pillFor({ ...failed, retrying: false }));
    expect(retryNote({ ...failed, retrying: true })).toBe("Fleetify will try again shortly.");
    expect(retryNote({ ...failed, retrying: false })).toBeNull();
    expect(retryNote({ kind: "connecting" })).toBeNull();
  });
});
