/**
 * Shiki syntax highlighting as React hooks: a whole block as HTML, or one
 * HTML string per line, with null while the highlighter loads.
 */
import { useState, useEffect } from "react";
import { highlightToHtml, highlightLines } from "@/lib/shiki";

/* ── Shiki-backed highlighter hook ──
   Streams plain text through Shiki on mount → returns HTML string the
   caller paints with dangerouslySetInnerHTML. While the highlighter is
   loading (first call only, ~150ms) we return `null` so the caller can
   fall back to its plain-text rendering — no flicker. After load, the
   shared highlighter is cached for the rest of the session. */
export function useShikiHTML(code: string, lang: string): string | null {
  const isDark = document.documentElement.classList.contains("dark");
  const [html, setHtml] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    highlightToHtml(code, lang, isDark).then(out => {
      if (!cancelled) setHtml(out);
    });
    return () => { cancelled = true; };
  }, [code, lang, isDark]);
  return html;
}

/** Strip Shiki's outer <pre><code>…</code></pre> wrapper so we can drop
 *  the highlighted spans into our own layout without inheriting Shiki's
 *  default background / padding. */
export function stripShikiWrapper(html: string): string {
  return html
    .replace(/^<pre[^>]*>/, "")
    .replace(/<\/pre>\s*$/, "")
    .replace(/^<code[^>]*>/, "")
    .replace(/<\/code>\s*$/, "");
}

/** Multi-line highlighter — returns one HTML string per line, fired
 *  once per (code, lang) pair. Used by the diff renderer so we can
 *  drop pre-coloured spans into our own row layout (gutter + marker +
 *  text) instead of fighting Shiki's default wrapping. While loading,
 *  yields `null` so the caller falls back to the plain `row.text`. */
export function useShikiLines(code: string, lang: string): string[] | null {
  const [lines, setLines] = useState<string[] | null>(null);
  useEffect(() => {
    let cancelled = false;
    highlightLines(code, lang).then(out => {
      if (!cancelled) setLines(out);
    });
    return () => { cancelled = true; };
  }, [code, lang]);
  return lines;
}
