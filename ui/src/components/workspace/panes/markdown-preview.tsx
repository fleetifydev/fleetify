/**
 * Markdown preview for the File pane: links stay in the app and remote
 * images load only after a click.
 */
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { MONO, SANS } from "@/components/workspace/typography";
import { MarkdownLink } from "@/components/markdown-link";
import { AskImage } from "@/components/marketplace/detail/markdown-image";

/* The preview's markdown components, made once: a component made anew on
   each render is a new component to React, which would mount the whole
   document afresh, and an image loaded with a click would be back behind
   its button. */
const markdownPreviewComponents: Components = {
  h1: ({ children }) => <h1 style={{ fontSize: 19, fontWeight: 600, color: "var(--c-high)", margin: "0 0 12px", lineHeight: 1.3 }}>{children}</h1>,
  h2: ({ children }) => <h2 style={{ fontSize: 15, fontWeight: 600, color: "var(--c-high)", margin: "24px 0 8px", paddingBottom: 5, borderBottom: "1px solid var(--c-brd)" }}>{children}</h2>,
  h3: ({ children }) => <h3 style={{ fontSize: 13.5, fontWeight: 600, color: "var(--c-high)", margin: "18px 0 6px" }}>{children}</h3>,
  h4: ({ children }) => <h4 style={{ fontSize: 13, fontWeight: 600, color: "var(--c-med)", margin: "14px 0 4px" }}>{children}</h4>,
  p:  ({ children }) => <p  style={{ margin: "0 0 10px", color: "var(--c-low)" }}>{children}</p>,
  strong: ({ children }) => <strong style={{ fontWeight: 600, color: "var(--c-high)" }}>{children}</strong>,
  em:     ({ children }) => <em     style={{ fontStyle: "italic", color: "var(--c-med)" }}>{children}</em>,
  hr: () => <hr style={{ border: "none", borderTop: "1px solid var(--c-brd)", margin: "18px 0" }} />,
  ul: ({ children }) => <ul style={{ paddingLeft: 20, margin: "0 0 10px", listStyle: "disc" }}>{children}</ul>,
  ol: ({ children }) => <ol style={{ listStyle: "decimal", paddingLeft: 20, margin: "0 0 10px" }}>{children}</ol>,
  li: ({ children }) => <li style={{ marginBottom: 3, color: "var(--c-low)" }}>{children}</li>,
  blockquote: ({ children }) => (
    <blockquote style={{
      borderLeft: "3px solid rgba(var(--fg-rgb), .16)",
      margin: "0 0 10px", paddingLeft: 14,
      color: "var(--c-dim)",
    }}>{children}</blockquote>
  ),
  code: ({ className, children, ...props }) => {
    const isBlock = className?.startsWith("language-");
    if (isBlock) {
      return (
        <pre style={{
          background: "rgba(var(--fg-rgb), .04)",
          border: "1px solid var(--c-brd)",
          borderRadius: 8, padding: "10px 14px",
          overflowX: "auto", margin: "0 0 12px",
        }}>
          <code style={{ fontFamily: MONO, fontSize: 12, color: "var(--c-med)", lineHeight: 1.55 }} {...props}>
            {children}
          </code>
        </pre>
      );
    }
    return (
      <code style={{
        fontFamily: MONO, fontSize: "0.85em",
        background: "rgba(var(--fg-rgb), .07)",
        borderRadius: 5, padding: "1px 5px",
        color: "var(--c-high)",
      }} {...props}>{children}</code>
    );
  },
  a: ({ href, children }) => (
    <MarkdownLink href={href} style={{ color: "var(--c-high)", textDecoration: "underline", textDecorationColor: "rgba(var(--fg-rgb), .3)", textUnderlineOffset: 2 }}>
      {children}
    </MarkdownLink>
  ),
  // A remote image loads only after a click.
  img: AskImage,
  table: ({ children }) => (
    <div style={{
      margin: "14px 0",
      borderRadius: 9,
      overflow: "hidden",
      border: "1px solid var(--c-brd)",
    }}>
      <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 13 }}>{children}</table>
    </div>
  ),
  th: ({ children }) => (
    <th style={{
      padding: "9px 14px",
      borderBottom: "1px solid var(--c-brd)",
      textAlign: "left",
      fontWeight: 600,
      color: "var(--c-dim)",
      fontSize: 12,
      background: "rgba(var(--fg-rgb), .04)",
      verticalAlign: "middle",
    }}>
      {children}
    </th>
  ),
  td: ({ children }) => (
    <td style={{
      padding: "9px 14px",
      borderBottom: "1px solid var(--c-brd)",
      color: "var(--c-med)",
      fontSize: 13,
      lineHeight: 1.45,
      verticalAlign: "middle",
    }}>
      {children}
    </td>
  ),
};

/* Renders markdown source as a calm document in the panel's colours
   (dark and light). Used by FileView when a .md/.mdx file is open in preview
   mode. Reuses the ReactMarkdown + remark-gfm already loaded for chat. */
export function MarkdownPreview({ source }: { source: string }) {
  const c: React.CSSProperties = {
    flex: 1, minHeight: 0,
    overflowY: "auto",
    padding: "20px 24px 36px",
    background: "var(--card)",
    fontFamily: SANS,
    color: "var(--c-low)",
    fontSize: 13.5,
    lineHeight: 1.65,
  };
  return (
    <div className="scroll-subtle" style={c}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={markdownPreviewComponents}
      >
        {source}
      </ReactMarkdown>
    </div>
  );
}
