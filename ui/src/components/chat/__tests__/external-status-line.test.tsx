import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { ExternalStatusLine } from "../external-status-line";
import type { Session } from "@/types/session";

/** A Claude Code row, with the terminal fields a test sets. */
const session = (fields: Partial<Session>): Session => ({
  id: "row-1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

describe("ExternalStatusLine", () => {
  it("says a session is open in a terminal, and what it is doing there", () => {
    render(<ExternalStatusLine session={session({ external_where: "terminal", external_state: "working" })} />);
    expect(screen.getByText("Open in a terminal · Working")).toBeInTheDocument();
  });

  it("follows the session's state", () => {
    const view = render(<ExternalStatusLine session={session({ external_where: "terminal", external_state: "working" })} />);
    view.rerender(<ExternalStatusLine session={session({ external_where: "terminal", external_state: "needs_you" })} />);
    expect(screen.getByText("Open in a terminal · Waiting for you")).toBeInTheDocument();
    expect(screen.queryByText("Open in a terminal · Working")).toBeNull();
  });

  it("says a session runs in the background", () => {
    render(<ExternalStatusLine session={session({ external_where: "background", external_state: "idle" })} />);
    expect(screen.getByText("Running in the background · Idle")).toBeInTheDocument();
  });

  it("renders nothing once the session is closed there", () => {
    const { container } = render(
      <ExternalStatusLine session={session({ origin: "cli", external_where: null, external_state: null })} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("renders nothing for a session that was never open elsewhere", () => {
    const { container } = render(<ExternalStatusLine session={session({})} />);
    expect(container).toBeEmptyDOMElement();
  });
});
