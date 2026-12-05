import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { AgentDetail, SessionRow } from "@/components/dashboard/fleet-panel";
import type { Session } from "@/types/session";

/** A Claude Code row at rest, with the fields a test sets. */
const row = (fields: Partial<Session>): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

/** The detail pane a click on the row opens. */
const renderPane = (fields: Partial<Session>) => render(
  <AgentDetail session={row(fields)} detail={undefined} activity={[]} onBack={vi.fn()} onOpenChat={vi.fn()} />,
);
const renderRow = (fields: Partial<Session>) =>
  render(<SessionRow session={row(fields)} detail={undefined} onOpen={vi.fn()} />);

const LABELS = ["WORKING", "RUNNING", "WAITING", "ERROR", "IDLE"];

/** Which ring this markup draws: the spinner, the two waiting bars, the red
 *  error ring, or the still ring of a session at rest. */
function ringIn(markup: string): "running" | "waiting" | "error" | "idle" {
  if (markup.includes("ring-spin")) return "running";
  if (markup.includes("fp-pause")) return "waiting";
  if (markup.includes("#f87171")) return "error";
  return "idle";
}

/** What a rendered row or pane says about the session's status: the label,
 *  its color and the ring beside it. `ring` finds the ring from the label. */
function statusShown(ring: (label: HTMLElement) => Element) {
  const label = LABELS.map((text) => screen.queryByText(text)).find((el) => el !== null)!;
  return { label: label.textContent, color: label.style.color, ring: ringIn(ring(label).outerHTML) };
}
/** In the pane's header the ring is the first thing in the label's line. */
const inPane = () => statusShown((label) => label.parentElement!.firstElementChild!);
/** In the row it is the first thing in the row's first line. */
const inRow = () => statusShown((label) => label.closest("button")!.querySelector(":scope > div > span")!);

/** What the pane shows for a session only Fleetify has, in `status`. */
function paneLookOf(status: Session["status"]) {
  const pane = renderPane({ status });
  const shown = inPane();
  pane.unmount();
  return shown;
}

describe("AgentDetail — the header of a session open elsewhere", () => {
  it("says WORKING for a terminal session at work, in the running label's color", () => {
    const running = paneLookOf("running");
    expect(running).toEqual({ label: "RUNNING", color: running.color, ring: "running" });
    expect(running.color).not.toBe("");

    renderPane({ external_where: "terminal", external_state: "working" });
    expect(screen.getByText("WORKING")).toBeInTheDocument();
    expect(inPane()).toEqual({ label: "WORKING", color: running.color, ring: "running" });
    expect(screen.queryByText("IDLE")).toBeNull();
  });

  it("says WAITING for one that waits for the user, in the waiting label's color", () => {
    const waiting = paneLookOf("waiting");
    renderPane({ external_where: "terminal", external_state: "needs_you" });
    expect(inPane()).toEqual({ label: "WAITING", color: waiting.color, ring: "waiting" });
  });

  it("says IDLE for one at rest", () => {
    const idle = paneLookOf("idle");
    renderPane({ external_where: "terminal", external_state: "idle" });
    expect(inPane()).toEqual({ label: "IDLE", color: idle.color, ring: "idle" });
  });

  it("follows what the session does there, not the row's own status", () => {
    renderPane({ status: "error", external_where: "terminal", external_state: "working" });
    expect(inPane().label).toBe("WORKING");
    expect(screen.queryByText("ERROR")).toBeNull();
  });

  // Fleetify can stop a turn it runs, not a session in someone's terminal.
  it("offers no Stop for a session at work in a terminal", () => {
    renderPane({ external_where: "terminal", external_state: "working" });
    expect(screen.getByText("Open chat")).toBeInTheDocument();
    expect(screen.queryByText("Stop")).toBeNull();
  });

  it("offers Stop for a turn Fleetify runs", () => {
    renderPane({ status: "running" });
    expect(screen.getByText("Stop")).toBeInTheDocument();
  });
});

describe("the Fleet row and its detail pane", () => {
  const sessions: [string, Partial<Session>][] = [
    ["a terminal session at work", { origin: "cli", external_where: "terminal", external_state: "working" }],
    ["a terminal session at rest", { origin: "cli", external_where: "terminal", external_state: "idle" }],
    ["a terminal session that waits for the user", { origin: "cli", external_where: "terminal", external_state: "needs_you" }],
    ["a background session at work", { origin: "claude-bg", external_where: "background", external_state: "working" }],
    ["a background session that waits for the user", { origin: "claude-bg", external_where: "background", external_state: "needs_you" }],
    ["a session open elsewhere with no state", { external_where: "terminal", external_state: null }],
    ["a failed row that a terminal has open", { status: "error", external_where: "terminal", external_state: "idle" }],
    ["a terminal session that has closed", { origin: "cli", external_where: null, external_state: null }],
    ["a turn Fleetify runs", { status: "running" }],
    ["a row that waits in Fleetify", { status: "waiting" }],
    ["a failed row", { status: "error" }],
    ["a row at rest", { status: "idle" }],
  ];

  it.each(sessions)("show the same label, color and ring for %s", (_name, fields) => {
    const rowView = renderRow(fields);
    const onRow = inRow();
    rowView.unmount();

    renderPane(fields);
    expect(inPane()).toEqual(onRow);
  });
});
