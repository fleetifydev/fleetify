import { useState } from "react";

/** A permission card's view of what the user approves: the command, path or
 *  raw input the backend read from the request, in full. Long text starts
 *  collapsed behind an expand control; the tool's whole input sits behind a
 *  second one when it says more than the text above it. */

/** Past either limit the text starts collapsed. */
const COLLAPSE_LINES = 8;
const COLLAPSE_CHARS = 600;

const box: React.CSSProperties = {
  padding: "8px 11px",
  background: "rgba(var(--fg-rgb),0.04)",
  border: "1px solid var(--c-brd)",
  borderRadius: 7,
  fontFamily: "var(--font-mono)",
  fontSize: 11.5,
  lineHeight: 1.55,
  color: "var(--c-med)",
  overflowY: "auto",
  whiteSpace: "pre-wrap",
  wordBreak: "break-word",
};

const toggle: React.CSSProperties = {
  height: 20,
  padding: "0 6px",
  background: "transparent",
  border: "none",
  borderRadius: 5,
  color: "var(--c-dim)",
  fontSize: 11,
  fontWeight: 500,
  cursor: "pointer",
  fontFamily: "inherit",
};

function inputText(input: unknown): string | null {
  if (input === undefined || input === null) return null;
  try {
    return JSON.stringify(input, null, 2);
  } catch {
    return null;
  }
}

export function PermissionDetail({ command, input }: { command: string; input?: unknown }) {
  const [expanded, setExpanded] = useState(false);
  const [showInput, setShowInput] = useState(false);
  const lines = command.split("\n").length;
  const long = lines > COLLAPSE_LINES || command.length > COLLAPSE_CHARS;
  const full = inputText(input);
  const hasInputView = full !== null && full !== "{}" && full !== command;
  if (!command && !hasInputView) return null;

  return (
    <div style={{ marginBottom: 9 }}>
      {command && (
        <div
          data-testid="permission-detail"
          style={{ ...box, maxHeight: long && !expanded ? 168 : "50vh" }}
        >
          {command}
        </div>
      )}
      {(long || hasInputView) && (
        <div style={{ display: "flex", gap: 4, marginTop: 4 }}>
          {long && (
            <button
              type="button"
              aria-expanded={expanded}
              onClick={() => setExpanded(v => !v)}
              onMouseDown={e => e.preventDefault()}
              style={toggle}
            >
              {expanded ? "Show less" : `Show all · ${lines} ${lines === 1 ? "line" : "lines"}`}
            </button>
          )}
          {hasInputView && (
            <button
              type="button"
              aria-expanded={showInput}
              onClick={() => setShowInput(v => !v)}
              onMouseDown={e => e.preventDefault()}
              style={toggle}
            >
              Full input
            </button>
          )}
        </div>
      )}
      {hasInputView && showInput && (
        <div data-testid="permission-input" style={{ ...box, maxHeight: "40vh", marginTop: 4 }}>
          {full}
        </div>
      )}
    </div>
  );
}
