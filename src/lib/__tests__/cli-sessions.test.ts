import { describe, it, expect } from "vitest";
import { isTerminalLinked } from "../cli-sessions";

describe("isTerminalLinked", () => {
  it("is true for a row surfaced from a terminal", () => {
    expect(isTerminalLinked({ origin: "cli", external_seen_at: null })).toBe(true);
  });

  it("is true for a row surfaced from the background supervisor", () => {
    expect(isTerminalLinked({ origin: "claude-bg", external_seen_at: null })).toBe(true);
  });

  it("is true for a Fleetify row that was once seen open elsewhere", () => {
    expect(isTerminalLinked({ origin: null, external_seen_at: "2026-11-27T00:00:00Z" })).toBe(true);
  });

  it("is false for a plain Fleetify row", () => {
    expect(isTerminalLinked({ origin: null, external_seen_at: null })).toBe(false);
  });

  it("is false for a row from a backend that sends neither field", () => {
    expect(isTerminalLinked({})).toBe(false);
  });
});
