import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { SessionRow } from "@/components/dashboard/fleet-panel";
import type { Session } from "@/types/session";

/** A Claude Code row at rest, with the fields a test sets. */
const row = (fields: Partial<Session>): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const renderRow = (fields: Partial<Session>) =>
  render(<SessionRow session={row(fields)} detail={undefined} onOpen={vi.fn()} />);

/** The ring a row draws, read from its markup: the spinner, the two waiting
 *  bars, the red error ring, or the still ring of a row at rest. */
function ringOf(container: HTMLElement): "running" | "waiting" | "error" | "idle" {
  const ring = container.querySelector("button > div > span")!.outerHTML;
  if (ring.includes("ring-spin")) return "running";
  if (ring.includes("fp-pause")) return "waiting";
  if (ring.includes("#f87171")) return "error";
  return "idle";
}

describe("SessionRow — where the session is open", () => {
  it("badges a session that is open in a terminal", () => {
    renderRow({ origin: "cli", external_where: "terminal", external_state: "idle" });
    expect(screen.getByText("TERMINAL")).toBeInTheDocument();
    expect(screen.queryByText("BG")).toBeNull();
  });

  it("badges a Fleetify session that was opened in a terminal", () => {
    renderRow({ origin: null, external_where: "terminal", external_state: "working" });
    expect(screen.getByText("TERMINAL")).toBeInTheDocument();
  });

  it("drops the TERMINAL badge once the terminal has closed it", () => {
    renderRow({ origin: "cli", external_where: null, external_state: null });
    expect(screen.queryByText("TERMINAL")).toBeNull();
  });

  it("badges a session that runs in the background", () => {
    renderRow({ origin: null, external_where: "background", external_state: "working" });
    expect(screen.getByText("BG")).toBeInTheDocument();
    expect(screen.queryByText("TERMINAL")).toBeNull();
  });

  it("keeps the BG badge on a row that came from the background", () => {
    renderRow({ origin: "claude-bg", external_where: null, external_state: null });
    expect(screen.getByText("BG")).toBeInTheDocument();
  });

  it("has neither badge on a session only Fleetify has", () => {
    renderRow({});
    expect(screen.queryByText("TERMINAL")).toBeNull();
    expect(screen.queryByText("BG")).toBeNull();
  });
});

describe("SessionRow — the ring of a session open elsewhere", () => {
  it.each([
    ["needs_you", "waiting"],
    ["working", "running"],
    ["idle", "idle"],
  ] as const)("shows %s as %s", (external_state, ring) => {
    const { container } = renderRow({ external_where: "terminal", external_state });
    expect(ringOf(container)).toBe(ring);
  });

  it("does the same for a session in the background", () => {
    const { container } = renderRow({ origin: "claude-bg", external_where: "background", external_state: "working" });
    expect(ringOf(container)).toBe("running");
  });

  // `status` says only whether Fleetify runs a turn on the row, so a terminal
  // session at work has an idle `status`.
  it("follows what the session does there, not the row's own status", () => {
    const working = renderRow({ status: "idle", external_where: "terminal", external_state: "working" });
    expect(ringOf(working.container)).toBe("running");
    working.unmount();

    const resting = renderRow({ status: "error", external_where: "terminal", external_state: "idle" });
    expect(ringOf(resting.container)).toBe("idle");
  });

  it("is still when the row says where it is open but not what it does", () => {
    const { container } = renderRow({ external_where: "terminal", external_state: null });
    expect(ringOf(container)).toBe("idle");
  });
});

describe("SessionRow — the ring of a session that isn't open elsewhere", () => {
  it.each(["running", "waiting", "error", "idle"] as const)("follows the row's own status: %s", (status) => {
    const { container } = renderRow({ status });
    expect(ringOf(container)).toBe(status);
  });

  it("ignores a state left on a row that has closed", () => {
    const { container } = renderRow({ origin: "cli", external_where: null, external_state: "working" });
    expect(ringOf(container)).toBe("idle");
  });
});
