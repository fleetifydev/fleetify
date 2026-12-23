/**
 * Markdown in chat replies: code blocks with copy, text diagrams kept as
 * drawn, file links that open in the workspace, and `MarkdownBody`.
 */
import React from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import rehypeKatex from "rehype-katex";
import type { Components, UrlTransform } from "react-markdown";
import { Copy, Check } from "lucide-react";
import { useState, useCallback, useId, useMemo } from "react";
import { useAppStore } from "@/stores/app-store";
import { isAbsoluteServerPath, isDrivePath, joinServerPath } from "@/lib/server-path";
import { useChatSessionId } from "../pane-session-context";
import { MarkdownLink } from "@/components/markdown-link";
import { AskImage, markdownUrlTransform } from "@/components/marketplace/detail/markdown-image";
import { stripShikiWrapper, useShikiHTML } from "./shiki-hooks";
import { stripInternalTokens } from "./directive-text";

/* ── Copy button ── */
/* ── Icon-only copy button — used in the right-sidebar-style headers
   above Bash and Edit details. Smaller than CopyButton and shows the
   icon alone so the header line stays compact. */
export function CopyIconOnly({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  const copy = useCallback((e: React.MouseEvent) => {
    e.stopPropagation();
    navigator.clipboard.writeText(text).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    });
  }, [text]);
  return (
    <button
      onClick={copy}
      title={copied ? "Copied" : "Copy"}
      style={{
        display: "flex", alignItems: "center", justifyContent: "center",
        width: 22, height: 22,
        background: "transparent", border: "none",
        cursor: "pointer", borderRadius: 4,
        color: copied ? "var(--c-high)" : "var(--c-ghost)",
        transition: "color 0.1s, background 0.1s",
      }}
      onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf)"; e.currentTarget.style.color = "var(--c-med)"; }}
      onMouseLeave={e => { e.currentTarget.style.background = "transparent"; e.currentTarget.style.color = copied ? "var(--c-high)" : "var(--c-ghost)"; }}
    >
      {copied ? <Check size={12} /> : <Copy size={12} />}
    </button>
  );
}

/* ── Code block ── */
// Connector glyphs that mark an ASCII flow diagram (arrows + box-drawing
// + flow triangles).
const DIAGRAM_GLYPHS = "→←↑↓↔⟶⟵⇒⇐⇄➜➝▸◂▶◀▼▲▾▴▿▵‣│─━┃┌┐└┘├┤┬┴┼╮╯╰╭╱╲";
const DIAGRAM_RE = new RegExp(`[${DIAGRAM_GLYPHS}]`);
const DIAGRAM_SPLIT = new RegExp(`([${DIAGRAM_GLYPHS}]+)`);

/** A fenced block reads as a flow diagram when it's plain text (no real
 *  language) and carries ≥2 unicode connector glyphs — which ordinary code
 *  essentially never does. */
function looksLikeDiagram(text: string, language: string): boolean {
  const lang = (language || "").toLowerCase();
  if (lang && !["text", "txt", "plain", "plaintext", "diagram", "flow", "ascii"].includes(lang)) {
    return false;
  }
  const matches = text.match(new RegExp(`[${DIAGRAM_GLYPHS}]`, "g"));
  return (matches?.length ?? 0) >= 2;
}

/** ASCII flow diagram → readable visual: monospace structure preserved, but
 *  connectors (arrows / box rules) lifted into the accent color so the flow
 *  pops, and ALL-CAPS state words gently emphasized. Airy line-height. */
function DiagramBlock({ text }: { text: string }) {
  const lines = text.replace(/\n+$/, "").split("\n");
  return (
    <div style={{
      margin: "12px 0", borderRadius: 10, overflow: "hidden",
      border: "1px solid var(--sidebar-border)",
      background: "color-mix(in srgb, var(--sidebar) 55%, transparent)",
    }}>
      <div style={{
        display: "flex", alignItems: "center", justifyContent: "space-between",
        padding: "7px 12px 3px", fontSize: 9.5, color: "var(--c-dim)",
        letterSpacing: "0.1em", textTransform: "uppercase",
      }}>
        <span>Flow</span>
        <CopyIconOnly text={text} />
      </div>
      {/* Monospace alignment is sacred — ASCII art lives or dies by it. Style
          with COLOR ONLY below: any font-weight (faux-bold widens glyphs) or
          letter-spacing shifts columns and bends the diagram. Tight-ish
          line-height so vertical │/▼ connectors read as continuous. */}
      <div style={{
        padding: "6px 14px 12px", fontFamily: "var(--font-mono)",
        fontSize: 12.5, lineHeight: 1.5, color: "var(--c-dim)",
        overflowX: "auto", whiteSpace: "pre",
      }}>
        {lines.map((line, i) => (
          <div key={i}>
            {line === "" ? " " : line.split(DIAGRAM_SPLIT).map((seg, j) => {
              if (!seg) return null;
              if (DIAGRAM_RE.test(seg)) {
                return <span key={j} style={{ color: "rgb(64,180,120)" }}>{seg}</span>;
              }
              // Emphasize ALL-CAPS state words (PROBLEM, KAYDET, OCR…).
              return seg.split(/(\b[A-ZÇĞİÖŞÜ]{3,}\b)/).map((w, k) =>
                /^[A-ZÇĞİÖŞÜ]{3,}$/.test(w)
                  ? <span key={`${j}-${k}`} style={{ color: "var(--c-high)" }}>{w}</span>
                  : <span key={`${j}-${k}`}>{w}</span>
              );
            })}
          </div>
        ))}
      </div>
    </div>
  );
}

function CodeBlock({ language, children }: { language: string; children: string }) {
  const isDiagram = looksLikeDiagram(children, language);
  const highlighted = useShikiHTML(children, isDiagram ? "text" : language || "text");
  const inner = highlighted ? stripShikiWrapper(highlighted) : null;
  if (isDiagram) return <DiagramBlock text={children} />;

  return (
    <div style={{ margin: "12px 0", borderRadius: 8, overflow: "hidden", border: "1px solid var(--sidebar-border)", background: "var(--sidebar)", fontFamily: "var(--font-mono)" }}>
      <div style={{
        display: "flex", alignItems: "center", justifyContent: "space-between",
        padding: "8px 12px 2px",
        fontSize: 10.5, color: "var(--c-dim)",
      }}>
        <span>{language || "code"}</span>
        <CopyIconOnly text={children} />
      </div>
      <pre style={{
        margin: 0, padding: "4px 12px 12px",
        fontSize: 12.5, lineHeight: 1.6,
        color: "var(--c-high)",
        overflowX: "auto", whiteSpace: "pre",
      }}>
        {inner
          ? <code dangerouslySetInnerHTML={{ __html: inner }} />
          : <code>{children}</code>
        }
      </pre>
    </div>
  );
}

/* ── Markdown components ── */
const mdComponents: Components = {
  code({ className, children }) {
    const lang = className?.replace("language-", "") ?? "";
    const raw = String(children ?? "");
    // Inline vs block: react-markdown gives no className to BOTH inline code
    // AND no-language fenced blocks (```\n…\n```), so keying off className
    // alone mis-rendered language-less fenced blocks (e.g. ASCII flow
    // diagrams) as inline pills. A fenced block always carries a newline;
    // inline code never does — so the newline is the reliable signal.
    const isBlock = !!className || raw.includes("\n");
    if (!isBlock) {
      return (
        <code style={{
          fontFamily: "var(--font-mono)", fontSize: "0.86em",
          background: "var(--c-srf)", padding: "2px 6px",
          borderRadius: 5, color: "var(--c-high)",
          border: "1px solid var(--c-brd)",
          letterSpacing: "-0.005em",
        }}>{children}</code>
      );
    }
    return <CodeBlock language={lang}>{raw.replace(/\n$/, "")}</CodeBlock>;
  },
  p({ children }) {
    return <p style={{ margin: "0 0 var(--md-gap, 14px)", lineHeight: "var(--md-lh, 1.65)", fontSize: "var(--md-size, 14px)", color: "var(--md-color, var(--c-high))" }}>{children}</p>;
  },
  ul({ children }) { return <ul style={{ paddingLeft: 20, margin: "0 0 var(--md-gap, 14px)", listStyleType: "disc" }}>{children}</ul>; },
  ol({ children, start }) { return <ol start={start} style={{ paddingLeft: 20, margin: "0 0 var(--md-gap, 14px)", listStyleType: "decimal" }}>{children}</ol>; },
  // The `id` is a footnote's, for the link to it.
  li({ children, id }) { return <li id={id && decoded(id)} style={{ marginBottom: 5, lineHeight: "var(--md-lh, 1.65)", fontSize: "var(--md-size, 14px)", color: "var(--md-color, var(--c-high))" }}>{children}</li>; },
  h1({ children }) {
    return <h1 style={{ fontFamily: "var(--md-head-font, inherit)", fontSize: "var(--md-h1, 18px)", fontWeight: 700, margin: "8px 0 12px", letterSpacing: "-0.025em", color: "var(--c-high)" }}>{children}</h1>;
  },
  h2({ children }) {
    return (
      <h2 style={{ fontFamily: "var(--md-head-font, inherit)", fontSize: "var(--md-h2, 15.5px)", fontWeight: 650, margin: "24px 0 10px", letterSpacing: "-0.018em", color: "var(--c-high)" }}>
        {children}
      </h2>
    );
  },
  h3({ children }) {
    return <h3 style={{ fontFamily: "var(--md-head-font, inherit)", fontSize: "var(--md-h3, 14px)", fontWeight: 600, margin: "18px 0 8px", letterSpacing: "-0.01em", color: "var(--c-high)" }}>{children}</h3>;
  },
  blockquote({ children }) {
    return (
      <blockquote style={{
        margin: "14px 0", paddingLeft: 16,
        borderLeft: "2px solid var(--c-brd2)",
        color: "var(--c-low)",
        fontStyle: "normal",
      }}>{children}</blockquote>
    );
  },
  strong({ children }) { return <strong style={{ fontWeight: 600, color: "var(--c-high)" }}>{children}</strong>; },
  // A remote image loads only after a click.
  img: AskImage,
  // `a` is intentionally NOT defined here — MarkdownBody injects a
  // store-aware version so file-shaped hrefs can route to openFile()
  // instead of opening externally.
  table({ children }) {
    // Same frame as the Bash / code card — radius 8, --sidebar-border,
    // --sidebar bg — so every "box" in a message reads as one design family.
    return (
      <div style={{
        margin: "12px 0",
        borderRadius: 8,
        overflow: "hidden",
        border: "1px solid var(--sidebar-border)",
        background: "var(--sidebar)",
      }}>
        <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 13 }}>{children}</table>
      </div>
    );
  },
  th({ children }) {
    return <th style={{
      padding: "9px 14px",
      borderBottom: "1px solid var(--sidebar-border)",
      textAlign: "left",
      fontWeight: 600,
      color: "var(--c-dim)",
      fontSize: 10.5,
      letterSpacing: "0.06em",
      textTransform: "uppercase",
      verticalAlign: "middle",
    }}>{children}</th>;
  },
  td({ children }) {
    return <td style={{
      padding: "10px 14px",
      borderBottom: "1px solid var(--sidebar-border)",
      color: "var(--c-high)",
      fontSize: 13,
      lineHeight: 1.45,
      verticalAlign: "middle",
    }}>{children}</td>;
  },
  hr() {
    return <hr style={{ border: "none", borderTop: "1px solid var(--sidebar-border)", margin: "16px 0" }} />;
  },
};

/* ── File-extension allow-list for the link-as-file heuristic ─────────
 * Hrefs whose final segment ends in one of these are treated as
 * project-relative file paths and route through openFile() instead of
 * opening externally. Errs on the side of "common code / text / config"
 * extensions — markdown links to documentation URLs (which usually
 * carry no extension or end in .html on a host with a scheme) are
 * unaffected. */
const FILE_EXT_RE = new RegExp(
  "\\.(go|java|kt|kts|ts|tsx|js|jsx|mjs|cjs|py|pyi|rb|php|swift|" +
  "rs|c|cc|cpp|h|hpp|cs|scala|clj|cljs|ex|exs|elm|fs|fsx|dart|lua|r|m|mm|" +
  "html|htm|css|scss|sass|less|vue|svelte|astro|" +
  "json|jsonc|yaml|yml|toml|ini|env|conf|xml|md|mdx|markdown|txt|rst|" +
  "sh|bash|zsh|fish|ps1|bat|cmd|" +
  "sql|graphql|gql|proto|prisma|" +
  "dockerfile|makefile|gemfile|rakefile" +
  ")$",
  "i"
);

/** `text` with its percent signs read, or as it is when they don't make up
 *  text. Markdown writes a space or a letter such as `ş` in a link as one. */
function decoded(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

/** Quick "looks like a real URL" gate — anything with a known network
 *  scheme or starting with // is treated as external. Everything else
 *  is a candidate for the file-path heuristic. */
function isExternalHref(href: string): boolean {
  if (!href) return false;
  // `C:\work\app.ts` is a Windows path, not a link with a `c:` scheme.
  if (isDrivePath(href)) return false;
  if (href.startsWith("//")) return true;
  if (/^[a-z][a-z0-9+.-]*:/i.test(href)) return true; // http: https: mailto: file: ftp: etc
  if (href.startsWith("#")) return true;
  return false;
}

/** Parse a markdown href into a file-open target. Returns null if the
 *  href doesn't look like an in-project file path. Supports common
 *  line-suffix conventions emitted by language servers, jadx, ripgrep
 *  and the models themselves:
 *
 *    foo/bar.java
 *    foo/bar.java:41
 *    foo/bar.java:41:5
 *    foo/bar.java#L41
 *
 *  The trailing :LINE / :LINE:COL / #LNN gets stripped before the
 *  extension check (otherwise FILE_EXT_RE wouldn't match) and parsed
 *  out as `line` / `col` for the caller. */
function parseFileHref(href: string): { path: string; line?: number; col?: number } | null {
  if (!href || isExternalHref(href)) return null;

  // 1) Drop ?query first.
  let s = href.split("?")[0] ?? "";

  // 2) #L<NN> (github-style) → line. Anything else after # we drop.
  let line: number | undefined;
  const hashIdx = s.indexOf("#");
  if (hashIdx >= 0) {
    const frag = s.slice(hashIdx + 1);
    const m = /^L(\d+)$/.exec(frag);
    if (m && m[1]) line = parseInt(m[1], 10);
    s = s.slice(0, hashIdx);
  }

  // 3) Trailing :LINE or :LINE:COL — only valid AFTER a known
  //    extension, so a path like `/Users:foo` (no extension) doesn't
  //    get mis-parsed.
  let col: number | undefined;
  const colonMatch = /^(.*?\.[A-Za-z0-9]+)(?::(\d+))(?::(\d+))?$/.exec(s);
  if (colonMatch && colonMatch[1]) {
    s = colonMatch[1];
    if (line === undefined && colonMatch[2]) line = parseInt(colonMatch[2], 10);
    if (colonMatch[3]) col = parseInt(colonMatch[3], 10);
  }

  if (!s) return null;
  const last = s.split("/").pop() ?? "";
  if (!FILE_EXT_RE.test(last)) return null;
  return { path: decoded(s), line, col };
}

/** The chat's link check: a link to a drive path (`C:\work\app.ts`) stays,
 *  where react-markdown's default would drop it for its `c:` "scheme". It
 *  only ever opens as a file: the `a` below sends it to `openFile`, and a
 *  drive path that isn't a file link is blocked by `MarkdownLink`. */
const chatUrlTransform: UrlTransform = (url, key, node) =>
  key === "href" && isDrivePath(url) ? url : markdownUrlTransform(url, key, node);

function MarkdownBodyInner({ text }: { text: string }) {
  const openFile = useAppStore(s => s.openFile);
  // In front of the IDs of this text's footnotes: every message has its own
  // footnote 1, and a link goes to the one in the same message.
  const footnotes = `${useId()}-`;
  // The chat's own session, which may not be the active one (a split pane
  // a click here doesn't focus): its links open on its machine, and only
  // for a session that has files. A session on a server resolves them in
  // its folder there, not its marker.
  const chatSessionId = useChatSessionId();
  const chatSession = useAppStore(s => {
    return chatSessionId ? s.sessions.find(x => x.id === chatSessionId) ?? null : null;
  });
  // A server's paths follow its own rules: a Windows server's folder is a
  // drive path, joined with `\`.
  const onServer = chatSession?.exec_mode === "ssh";
  const projectRoot = onServer
    ? chatSession.remote_workdir ?? ""
    : chatSession?.project_path ?? "";

  const components: Components = useMemo(() => ({
    ...mdComponents,
    a({ children, href, id }) {
      const parsed = href ? parseFileHref(href) : null;
      if (parsed) {
        const resolved = onServer
          ? isAbsoluteServerPath(parsed.path) || !projectRoot ? parsed.path : joinServerPath(projectRoot, parsed.path)
          : parsed.path.startsWith("/") || isDrivePath(parsed.path)
            ? parsed.path
            : projectRoot ? `${projectRoot.replace(/\/$/, "")}/${parsed.path}` : parsed.path;
        const tip = parsed.line
          ? `Open ${parsed.path}:${parsed.line}${parsed.col ? `:${parsed.col}` : ""}`
          : `Open ${parsed.path}`;
        return (
          <a
            href={href}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              openFile(resolved, chatSessionId);
            }}
            title={tip}
            style={{
              color: "#58a6ff",
              textDecoration: "none",
              cursor: "pointer",
            }}
            onMouseEnter={e => e.currentTarget.style.textDecoration = "underline"}
            onMouseLeave={e => e.currentTarget.style.textDecoration = "none"}
          >
            {children}
          </a>
        );
      }
      // Anything else goes where a link may take the user (MarkdownLink): the
      // system browser for another site, never the app's own window. A
      // target="_blank" link opened nothing: Tauri's webview swallows it.
      return (
        <MarkdownLink
          id={id && decoded(id)}
          href={href}
          style={{ color: "#58a6ff", textDecoration: "none" }}
          onMouseEnter={e => e.currentTarget.style.textDecoration = "underline"}
          onMouseLeave={e => e.currentTarget.style.textDecoration = "none"}
        >
          {children}
        </MarkdownLink>
      );
    },
  }), [openFile, projectRoot, onServer, chatSessionId]);

  return (
    <div className="md-body" style={{ color: "var(--foreground)", fontFamily: "var(--md-font, inherit)" }}>
      {/* chatUrlTransform keeps a `data:` image and a drive-path link, which
          react-markdown's default drops. */}
      <ReactMarkdown remarkPlugins={[remarkGfm, remarkMath]} rehypePlugins={[rehypeKatex]} components={components} remarkRehypeOptions={{ clobberPrefix: footnotes }} urlTransform={chatUrlTransform}>{stripInternalTokens(text)}</ReactMarkdown>
    </div>
  );
}

/**
 * Memoised wrapper. StreamingMessage maps over `contentSoFar`,
 * rendering a MarkdownBody per text/thinking block. Every streaming
 * token mutates the LAST block's text, which causes contentSoFar
 * to be a new array → StreamingMessage re-renders → every previous
 * MarkdownBody (with unchanged text) gets re-walked too, re-running
 * remark/rehype parsing on text that didn't change. With a long
 * assistant turn that interleaves text + tools, this re-parses N-1
 * stable markdown blocks per token. React.memo on text means only
 * the actively-growing block parses on each delta; the older blocks
 * bail out immediately. Store hooks inside the inner component
 * still subscribe externally, so a real change to activeSession /
 * openFile re-renders correctly regardless of memo.
 */
export const MarkdownBody = React.memo(MarkdownBodyInner, (prev, next) => prev.text === next.text);
