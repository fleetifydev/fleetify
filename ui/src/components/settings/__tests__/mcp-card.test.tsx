/**
 * A server whose name an agent's config can't carry shows why, so the user
 * knows to rename it.
 */
import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import type { MCPServerRow } from "@/lib/mcp-api";
import { MCPCard } from "../mcp-card";

function row(name: string, warning: string | null): MCPServerRow {
  return {
    name,
    config: { type: "stdio", command: "my-mcp", args: [] },
    status: {
      name, status: "connected", tool_count: 2, tools: [], error: null, auth_hint: null, probed_at: null,
    },
    warning,
  } as MCPServerRow;
}

const noop = () => {};

describe("MCPCard", () => {
  it("shows a name warning", () => {
    render(
      <MCPCard
        row={row("my.server", "Codex sessions don't get it. Rename it to use it there.")}
        onEdit={noop} onDelete={noop} onProbe={noop} onAuth={noop} onSignOut={noop}
      />,
    );
    expect(screen.getByText(/Rename it to use it there/)).toBeInTheDocument();
  });

  it("shows nothing extra without one", () => {
    render(<MCPCard row={row("fine", null)} onEdit={noop} onDelete={noop} onProbe={noop} onAuth={noop} onSignOut={noop} />);
    expect(screen.queryByText(/Rename it/)).not.toBeInTheDocument();
  });
});
