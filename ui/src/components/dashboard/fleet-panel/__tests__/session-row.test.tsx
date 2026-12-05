import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { SessionRow } from "@/components/dashboard/fleet-panel";
import type { Session } from "@/types/session";

/** A Claude Code row at rest, with the fields a test sets. */
const row = (fields: Partial<Session>): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const renderRow = (fields: Partial<Session>) =>
  render(<SessionRow session={row(fields)} detail={undefined} onOpen={vi.fn()} onOpenChat={vi.fn()} />);

/** How a row that only Fleetify has looks in `status`: its label's color, the
 *  row's own style (the waiting tint is its background) and whether it has
 *  the orange strip at its left edge. The look a session open elsewhere has
 *  to reuse. */
function lookOf(status: Session["status"], label: string) {
  const { container, unmount } = renderRow({ status });
  const look = { color: screen.getByText(label).style.color, row: rowStyle(container), strip: hasStrip(container) };
  unmount();
  return look;
}
const rowStyle = (container: HTMLElement) => container.querySelector("button")!.getAttribute("style");
const hasStrip = (container: HTMLElement) => container.querySelector("button > span[aria-hidden]") !== null;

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

  // One badge at a time: where it is open now wins over where it came from.
  it("shows only TERMINAL on a background row that is now open in a terminal", () => {
    renderRow({ origin: "claude-bg", external_where: "terminal", external_state: "idle" });
    expect(screen.getByText("TERMINAL")).toBeInTheDocument();
    expect(screen.queryByText("BG")).toBeNull();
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

describe("SessionRow — the status cell of a session open elsewhere", () => {
  it("labels a session at work WORKING, in the running label's color", () => {
    const running = lookOf("running", "RUNNING");
    expect(running.color).not.toBe("");

    const { container } = renderRow({ external_where: "terminal", external_state: "working" });
    expect(screen.getByText("WORKING").style.color).toBe(running.color);
    expect(screen.queryByText("IDLE")).toBeNull();
    // Not Fleetify's own word for a turn it runs.
    expect(screen.queryByText("RUNNING")).toBeNull();
    expect(rowStyle(container)).toBe(running.row);
    expect(hasStrip(container)).toBe(false);
  });

  it("labels a session that waits for the user WAITING, with the waiting color and tint", () => {
    const waiting = lookOf("waiting", "WAITING");
    expect(waiting.strip).toBe(true);
    expect(waiting.row).not.toBe(lookOf("idle", "IDLE").row);

    const { container } = renderRow({ external_where: "terminal", external_state: "needs_you" });
    expect(screen.getByText("WAITING").style.color).toBe(waiting.color);
    expect(rowStyle(container)).toBe(waiting.row);
    expect(hasStrip(container)).toBe(true);
    expect(screen.queryByText("IDLE")).toBeNull();
  });

  it("labels a session at rest IDLE, with no tint", () => {
    const idle = lookOf("idle", "IDLE");
    const { container } = renderRow({ external_where: "terminal", external_state: "idle" });
    expect(screen.getByText("IDLE").style.color).toBe(idle.color);
    expect(rowStyle(container)).toBe(idle.row);
    expect(hasStrip(container)).toBe(false);
  });

  it("does the same for a session in the background", () => {
    renderRow({ origin: "claude-bg", external_where: "background", external_state: "working" });
    expect(screen.getByText("WORKING")).toBeInTheDocument();
  });

  it("takes the label and the tint from what the session does there, not from the row's own status", () => {
    const failed = renderRow({ status: "error", external_where: "terminal", external_state: "idle" });
    expect(screen.getByText("IDLE")).toBeInTheDocument();
    expect(screen.queryByText("ERROR")).toBeNull();
    failed.unmount();

    const { container } = renderRow({ status: "waiting", external_where: "terminal", external_state: "working" });
    expect(screen.getByText("WORKING")).toBeInTheDocument();
    expect(screen.queryByText("WAITING")).toBeNull();
    expect(hasStrip(container)).toBe(false);
  });

  it("is IDLE when the row says where it is open but not what it does", () => {
    renderRow({ external_where: "terminal", external_state: null });
    expect(screen.getByText("IDLE")).toBeInTheDocument();
  });

  // Fleetify can stop a turn it runs, not a session in someone's terminal.
  it("offers no Stop for a session at work in a terminal", () => {
    renderRow({ external_where: "terminal", external_state: "working" });
    fireEvent.contextMenu(screen.getByText("Fix the flaky test"));
    expect(screen.getByText("Open chat")).toBeInTheDocument();
    expect(screen.queryByText("Stop agent")).toBeNull();
  });
});

describe("SessionRow — the status cell of a session that isn't open elsewhere", () => {
  it.each([
    ["running", "RUNNING"],
    ["waiting", "WAITING"],
    ["error", "ERROR"],
    ["idle", "IDLE"],
  ] as const)("labels the row's own status: %s as %s", (status, label) => {
    renderRow({ status });
    expect(screen.getByText(label)).toBeInTheDocument();
    expect(screen.queryByText("WORKING")).toBeNull();
  });

  it("ignores a state left on a row that has closed", () => {
    const { container } = renderRow({ origin: "cli", external_where: null, external_state: "needs_you" });
    expect(screen.getByText("IDLE")).toBeInTheDocument();
    expect(hasStrip(container)).toBe(false);
  });

  it("offers Stop for a turn Fleetify runs", () => {
    renderRow({ status: "running" });
    fireEvent.contextMenu(screen.getByText("Fix the flaky test"));
    expect(screen.getByText("Stop agent")).toBeInTheDocument();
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
