/**
 * "Details": the end of ssh's output for a failed connect, folded away
 * under its message. It can run long, so it scrolls inside its own box.
 */
import { useId, useState } from "react";
import { ChevronRight } from "lucide-react";

export function ErrorDetails({ detail }: { detail: string }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  if (!detail.trim()) return null;
  return (
    <div style={{ marginTop: 6 }}>
      <button
        type="button"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onClick={() => setOpen((o) => !o)}
        style={{
          display: "inline-flex", alignItems: "center", gap: 3,
          padding: 0, background: "none", border: "none", cursor: "pointer",
          fontFamily: "inherit", fontSize: 12, fontWeight: 500, color: "var(--c-dim)",
        }}
      >
        Details
        <ChevronRight
          size={12}
          aria-hidden
          style={{ transform: open ? "rotate(90deg)" : "none", transition: "transform 0.12s" }}
        />
      </button>
      {open && (
        <pre
          id={id}
          style={{
            margin: "6px 0 0",
            maxHeight: 180,
            overflow: "auto",
            padding: "8px 10px",
            borderRadius: 7,
            background: "var(--c-srf)",
            border: "1px solid var(--c-brd)",
            fontFamily: "var(--font-mono)",
            fontSize: 11.5,
            lineHeight: 1.5,
            color: "var(--c-med)",
            whiteSpace: "pre-wrap",
            wordBreak: "break-word",
          }}
        >
          {detail}
        </pre>
      )}
    </div>
  );
}
