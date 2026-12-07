/**
 * The expanded body of a tool call: a shell command and its output, a file
 * diff, and a read file's preview (only inside the session's folders).
 */
import { useChatSessionId, usePaneSessionId } from "../pane-session-context";
import { backendFetch } from "@/lib/api";
import { useState, useEffect, useMemo } from "react";
import { useAppStore } from "@/stores/app-store";
import { langFromPath } from "@/lib/shiki";
import { resolveInsideFolders } from "@/lib/path-scope";
import { stripShikiWrapper, useShikiHTML, useShikiLines } from "./shiki-hooks";
import { CopyIconOnly } from "./markdown-body";
import { prettyFilePath } from "./tool-format";

/* ── Bash tool detail with Shiki-coloured command + neutral stdout ──
   The command line gets shell-syntax highlighting (keywords, flags,
   strings) the way an IDE terminal would render it. Stdout / stderr
   stays in plain --c-low so test traces stay legible without painting
   the entire body red on failure. */
export function BashView({ command, output }: { command: string; output: string }) {
  const copyPayload = output ? `$ ${command}\n\n${output}` : `$ ${command}`;
  const cmdHtml = useShikiHTML(command, "shell");
  return (
    <div style={{ fontFamily: "var(--font-mono)" }}>
      <div style={{
        display: "flex", alignItems: "center", justifyContent: "space-between",
        // Hairline separator dropped — the "Bash" label + copy icon
        // now sit inline at the top of the card, with the command
        // body flowing right below on the same surface. Matches the
        // Claude Code Desktop "Bash" pattern the user pointed at.
        padding: "8px 12px 2px",
        fontSize: 10.5, color: "var(--c-dim)",
      }}>
        <span>Bash</span>
        <CopyIconOnly text={copyPayload} />
      </div>
      <pre style={{
        fontSize: 12.5, lineHeight: 1.6,
        color: "var(--c-high)",
        margin: 0, padding: "0 12px",
        whiteSpace: "pre-wrap", wordBreak: "break-word",
      }}>
        <span style={{ color: "var(--c-dim)" }}>$ </span>
        {cmdHtml ? (
          <span dangerouslySetInnerHTML={{ __html: stripShikiWrapper(cmdHtml) }} />
        ) : (
          command
        )}
      </pre>
      {output && (
        <pre style={{
          fontSize: 12, lineHeight: 1.6,
          color: "var(--c-low)",
          margin: "10px 0 0", padding: "0 12px 8px",
          whiteSpace: "pre-wrap", wordBreak: "break-word",
          maxHeight: 320, overflowY: "auto",
        }}>{output}</pre>
      )}
    </div>
  );
}

/* ── Edit / Write diff with Shiki-coloured code lines ──
   Top: slim file-path band matching the right-sidebar file viewer.
   Body: line-numbered diff where each row's text is Shiki-tokenised
   (keywords, strings, numbers, comments all get their IDE colours)
   on top of the red / green band that marks old vs new. While Shiki
   is loading we paint plain --c-high so there's no blank flash. */
export function DiffView({ fpath, oldText, newText }: {
  fpath: string;
  oldText: string;
  newText: string;
}) {
  // The card's chat's session (a split pane's own, or the one a caller
  // names): the file opens on that session's machine, and only for one
  // that has files.
  const paneSid = useChatSessionId();
  const filename = fpath.split("/").pop() || fpath;
  const oldLines = oldText ? oldText.split("\n") : [];
  const newLines = newText ? newText.split("\n") : [];
  const cap = 60;
  type DiffRow = { kind: "old" | "new"; text: string };
  const rows: DiffRow[] = [
    ...oldLines.map((t): DiffRow => ({ kind: "old", text: t })),
    ...newLines.map((t): DiffRow => ({ kind: "new", text: t })),
  ];
  const shown = rows.slice(0, cap);
  const overflow = Math.max(0, rows.length - cap);
  const copyPayload =
    (oldLines.length ? oldLines.map(l => `- ${l}`).join("\n") + "\n" : "") +
    newLines.map(l => `+ ${l}`).join("\n");

  // Highlight old and new sides separately so each side remains valid
  // code in the eyes of the tokeniser (a removed `}` without its
  // matching `{` would otherwise confuse the lexer when concatenated).
  const lang = langFromPath(fpath);
  const oldHighlighted = useShikiLines(oldText, lang);
  const newHighlighted = useShikiLines(newText, lang);

  return (
    <div style={{ fontFamily: "var(--font-mono)", fontSize: 12, lineHeight: 1.6 }}>
      <div style={{
        padding: "8px 12px 4px",
        fontSize: 11, color: "var(--c-dim)",
        display: "flex", alignItems: "center", justifyContent: "space-between",
        gap: 8,
      }}>
        <span
          onClick={(e) => { e.stopPropagation(); useAppStore.getState().openFile(fpath, paneSid); }}
          style={{
            overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
            flex: 1, minWidth: 0, cursor: "pointer",
          }}
          title={`Open ${fpath} in the editor`}
          onMouseEnter={(e) => { (e.currentTarget as HTMLElement).style.textDecoration = "underline"; }}
          onMouseLeave={(e) => { (e.currentTarget as HTMLElement).style.textDecoration = "none"; }}
        >
          <span style={{ color: "var(--c-high)", fontWeight: 500 }}>{filename}</span>
          <span style={{ marginLeft: 10, color: "var(--c-dim)" }}>{prettyFilePath(fpath).dir}</span>
        </span>
        <span style={{ flexShrink: 0, display: "flex", alignItems: "center", gap: 10 }}>
          {newLines.length > 0 && (
            <span style={{ color: "rgb(64,180,120)" }}>+{newLines.length}</span>
          )}
          {oldLines.length > 0 && (
            <span style={{ color: "rgb(248,113,113)" }}>−{oldLines.length}</span>
          )}
          <CopyIconOnly text={copyPayload} />
        </span>
      </div>
      <div style={{ overflow: "auto", maxHeight: 360 }}>
        {/* Empty-diff fallback — surfaces when a tool emits an Edit
            with both old_string and new_string empty (or stripped to
            whitespace) so the user doesn't stare at a blank panel and
            wonder if the click did anything. */}
        {shown.length === 0 && (
          <div style={{
            padding: "14px 16px",
            color: "var(--c-dim)", fontSize: 11.5,
          }}>
            No textual diff captured for this edit.
          </div>
        )}
        {shown.map((row, i) => {
          // Each row maps back to its index inside its own side, so we
          // can pull the matching Shiki-highlighted line if available.
          const sideIdx = row.kind === "old"
            ? i
            : i - oldLines.length;
          const sideArr = row.kind === "old" ? oldHighlighted : newHighlighted;
          const highlightedHtml = sideArr ? sideArr[sideIdx] : null;
          const marker = row.kind === "old" ? "-" : "+";
          const markerFg = row.kind === "old" ? "rgb(248,113,113)" : "rgb(74,222,128)";
          const rowBg = row.kind === "old" ? "rgba(248,113,113,0.14)" : "rgba(74,222,128,0.13)";
          return (
            <div key={i} style={{ display: "flex", background: rowBg }}>
              <span style={{
                width: 36, flexShrink: 0,
                textAlign: "right", paddingRight: 8,
                color: "var(--c-ghost)", opacity: 0.55,
                fontSize: 11, userSelect: "none",
                lineHeight: 1.6,
              }}>{i + 1}</span>
              <span style={{
                width: 14, flexShrink: 0,
                color: markerFg, opacity: 0.9,
                userSelect: "none",
              }}>{marker}</span>
              {highlightedHtml ? (
                <span
                  style={{
                    flex: 1, color: "var(--c-high)",
                    whiteSpace: "pre-wrap", wordBreak: "break-all",
                    paddingRight: 8,
                  }}
                  dangerouslySetInnerHTML={{ __html: highlightedHtml || "&nbsp;" }}
                />
              ) : (
                <span style={{
                  flex: 1, color: "var(--c-high)",
                  whiteSpace: "pre-wrap", wordBreak: "break-all",
                  paddingRight: 8,
                }}>{row.text || " "}</span>
              )}
            </div>
          );
        })}
        {overflow > 0 && (
          <div style={{
            padding: "4px 8px 4px 50px",
            fontSize: 10.5, color: "var(--c-dim)",
          }}>
            … {overflow} more line{overflow === 1 ? "" : "s"} hidden
          </div>
        )}
      </div>
    </div>
  );
}

/** The folders of the session a message belongs to: the split pane's own
 *  session, else the active one. Its worktree first, then its project
 *  folder. Empty without a session. */
function useSessionFolders(): string[] {
  const paneSid = usePaneSessionId();
  // A session on a server has no folder here, so its cards get no preview.
  const onServer = useAppStore(s => s.sessions.find(x => x.id === (paneSid ?? s.activeSessionId))?.exec_mode === "ssh");
  const worktree = useAppStore(s => s.sessions.find(x => x.id === (paneSid ?? s.activeSessionId))?.worktree_path ?? "");
  const project = useAppStore(s => s.sessions.find(x => x.id === (paneSid ?? s.activeSessionId))?.project_path ?? "");
  return useMemo(() => (onServer ? [] : [worktree, project].filter(Boolean)), [onServer, worktree, project]);
}

/** Lazily read + preview a file's content inside a Read tool card when the
 *  agent didn't surface the read output itself (e.g. Claude Code, which shows
 *  "Read main.py" but doesn't echo the file body in its stream). Fetches via
 *  the backend `/api/fs/file` endpoint and renders a Shiki-highlighted preview
 *  matching the card style. Silent (renders nothing) if the file can't be read.
 *
 *  Only for a file inside the session's folders: the agent can name any
 *  path, and this read is the app's, not the agent's. The caller mounts it
 *  only once the agent's read has succeeded. */
export function ReadFilePreview({ filePath }: { filePath: string }) {
  const folders = useSessionFolders();
  const target = resolveInsideFolders(filePath, folders);
  if (target == null) return null;
  return <ScopedReadFilePreview filePath={target} />;
}

function ScopedReadFilePreview({ filePath }: { filePath: string }) {
  const [content, setContent] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let cancelled = false;
    backendFetch(`/api/fs/file?path=${encodeURIComponent(filePath)}`)
      .then((r) => r.json())
      .then((j: { content?: string; error?: string }) => {
        if (cancelled) return;
        if (typeof j.content === "string") setContent(j.content);
        else setFailed(true);
      })
      .catch(() => { if (!cancelled) setFailed(true); });
    return () => { cancelled = true; };
  }, [filePath]);

  const MAX = 8000;
  const truncated = (content?.length ?? 0) > MAX;
  const shown = content ? (truncated ? content.slice(0, MAX) : content) : "";
  const html = useShikiHTML(shown, langFromPath(filePath) || "text");

  if (failed) return null;
  if (content == null) {
    return (
      <div style={{ padding: "0 12px 10px", fontSize: 11.5, color: "var(--c-dim)", fontFamily: "var(--font-mono)" }}>
        Loading…
      </div>
    );
  }
  return (
    <pre style={{
      margin: 0, padding: "2px 12px 10px",
      fontSize: 12, lineHeight: 1.55, color: "var(--c-high)",
      fontFamily: "var(--font-mono)",
      overflowX: "auto", whiteSpace: "pre",
      maxHeight: 340, overflowY: "auto",
    }}>
      {html
        ? <code dangerouslySetInnerHTML={{ __html: stripShikiWrapper(html) }} />
        : <code>{shown}</code>}
      {truncated && (
        <div style={{ color: "var(--c-dim)", marginTop: 8, fontSize: 11 }}>… truncated</div>
      )}
    </pre>
  );
}

/** Captured Read output → IDE-style: a line-number gutter + Shiki syntax
 *  highlighting (the agent's `cat -n` output is plain otherwise). Parses the
 *  "  30→code" / "  30\tcode" prefix Claude emits; falls back to no-gutter
 *  highlighting when the output isn't line-numbered. */
export function ReadOutputView({ output, filePath }: { output: string; filePath: string }) {
  const rawLines = output.replace(/\n+$/, "").split("\n");
  const parsed = rawLines.map((l) => {
    const m = l.match(/^\s*(\d+)(?:→|\t)(.*)$/);
    return m ? { num: m[1] as string | null, code: m[2] ?? "" } : { num: null, code: l };
  });
  const matched = parsed.filter((p) => p.num != null).length;
  const hasGutter = matched > Math.max(1, rawLines.length * 0.5);
  const rows = hasGutter ? parsed : rawLines.map((l) => ({ num: null as string | null, code: l }));
  const codeText = rows.map((r) => r.code).join("\n");
  const lang = langFromPath(filePath) || "text";
  const hl = useShikiLines(codeText, lang);

  return (
    <div style={{
      borderTop: "1px solid var(--sidebar-border)",
      maxHeight: 320, overflow: "auto",
      fontFamily: "var(--font-mono)", fontSize: 11.5, lineHeight: 1.6,
      padding: "6px 0",
    }}>
      {rows.map((r, i) => (
        <div key={i} style={{ display: "flex", whiteSpace: "pre" }}>
          {hasGutter && (
            <span style={{
              flexShrink: 0, width: 46, textAlign: "right", paddingRight: 14,
              color: "var(--c-ghost)", userSelect: "none",
            }}>{r.num}</span>
          )}
          <span style={{
            flex: 1, minWidth: 0, paddingLeft: hasGutter ? 0 : 12, paddingRight: 12,
            color: "var(--c-high)",
          }}>
            {hl && hl[i] != null
              ? <span dangerouslySetInnerHTML={{ __html: hl[i] }} />
              : (r.code || " ")}
          </span>
        </div>
      ))}
    </div>
  );
}

/** A tool result that is a picture (`{"source":{"type":"base64","media_type":"image/…","data":…},"type":"image"}`, what a
 *  Read of an image returns) as a data URL; anything else, null. */
export function imageOfOutput(out?: string): string | null {
  if (!out || out.length < 64 || out.charCodeAt(0) !== 123 || !out.includes('"image"', out.length - 240)) return null;
  try {
    const j = JSON.parse(out) as { type?: string; source?: { type?: string; media_type?: string; data?: unknown } };
    const src = j?.source;
    if (j?.type === "image" && src?.type === "base64" && typeof src.data === "string" && /^image\/[a-z+.-]+$/i.test(src.media_type ?? "")) return `data:${src.media_type};base64,${src.data}`;
  } catch { /* not a picture */ }
  return null;
}
