/**
 * The Diff pane: the active folder's git diff (working tree or branch),
 * parsed from unified diff text into one block per file.
 */
import { useState, useEffect, useCallback, useMemo, useContext } from "react";
import { ChevronRight, GitBranch, X, FolderOpen, AlertCircle, CheckCircle2, ArrowRight } from "lucide-react";
import { useActiveCwd } from "@/components/workspace/use-active-cwd";
import { useRunServer } from "@/components/workspace/use-run-server";
import { usePaneSessionId } from "@/components/chat/pane-session-context";
import { useAppStore } from "@/stores/app-store";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { MONO, SANS } from "@/components/workspace/typography";
import { apiGit, apiGitDiff, type DiffScope } from "./fs-api";
import { TermActionBtn } from "./terminal-view";

/* ─── Diff Viewer ─── */
interface DiffLine {
  kind: "hunk" | "add" | "del" | "ctx" | "meta";
  oldN?: number;
  newN?: number;
  text: string;
}

function parseUnifiedDiff(raw: string): { file: string; lines: DiffLine[] }[] {
  if (!raw) return [];
  const files: { file: string; lines: DiffLine[] }[] = [];
  const ensureCurrent = (name: string): { file: string; lines: DiffLine[] } => {
    const existing = files[files.length - 1];
    if (existing) return existing;
    const next = { file: name, lines: [] as DiffLine[] };
    files.push(next);
    return next;
  };
  let oldN = 0, newN = 0;
  const all = raw.split("\n");
  for (const line of all) {
    if (line.startsWith("diff --git")) {
      const m = line.match(/ b\/(.+)$/);
      const entry = { file: m?.[1] ?? "file", lines: [] as DiffLine[] };
      files.push(entry);
      continue;
    }
    const current = ensureCurrent("file");
    if (line.startsWith("@@")) {
      const m = line.match(/@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/);
      if (m?.[1] && m?.[2]) { oldN = parseInt(m[1], 10); newN = parseInt(m[2], 10); }
      current.lines.push({ kind: "hunk", text: line });
      continue;
    }
    if (line.startsWith("+++") || line.startsWith("---") || line.startsWith("index ") ||
        line.startsWith("new file") || line.startsWith("deleted file") || line.startsWith("similarity ") ||
        line.startsWith("rename ") || line.startsWith("old mode") || line.startsWith("new mode")) {
      current.lines.push({ kind: "meta", text: line });
      continue;
    }
    if (line.startsWith("+")) {
      current.lines.push({ kind: "add", newN, text: line.slice(1) });
      newN++;
    } else if (line.startsWith("-")) {
      current.lines.push({ kind: "del", oldN, text: line.slice(1) });
      oldN++;
    } else if (line.startsWith(" ")) {
      current.lines.push({ kind: "ctx", oldN, newN, text: line.slice(1) });
      oldN++; newN++;
    }
  }
  return files;
}

/* ══════════════════════════════════════════════════════════
   DiffView — git working-tree diff surface.

   Layout mirrors TerminalView so the chrome reads as one family:
   44px header with a quiet label on the left, action buttons on
   the right, then a scrollable body. Per-file diffs render
   inline (no nested tabs) — for a working tree this is usually
   1-5 files, and a single scroll feels closer to Cursor's
   "Source Control diff" pane than tab-per-file would.

   Color map (matches xterm theme so the panels feel consistent):
     - additions:  fg #4ade80 on bg rgba(74,222,128,0.08)
     - deletions:  fg #ff8888 on bg rgba(255,107,107,0.08)
     - hunk hdrs:  fg #60a5fa, italic
     - meta lines: dim #8D8D8D
     - line nums:  #5a5a5a, monospace, fixed gutter

   Data path:
     1. Resolve cwd from active session (worktree path → project_path)
     2. apiGitDiff(cwd) returns unified diff
     3. parseUnifiedDiff() yields files[] with line records
     4. Render each file as <FileBlock /> with sticky header
   ══════════════════════════════════════════════════════════ */
export function DiffView() {
  const requestClose = useContext(PaneCloseContext);

  const localCwd = useActiveCwd();
  // A session on a server: its folder there, and the id its git calls
  // name so the backend runs git on that server.
  const server = useRunServer();
  const session = server?.sessionId;
  // A server session that names no saved server has no folder to read.
  const paneSid = usePaneSessionId();
  const onServer = useAppStore(s => s.sessions.find(x => x.id === (paneSid ?? s.activeSessionId))?.exec_mode === "ssh");
  const activeCwd = server ? server.workdir : onServer ? undefined : localCwd;

  const [raw, setRaw] = useState<string>("");
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string>("");
  // Scope is fixed at "auto" — the segmented pill was removed from the
  // toolbar at the user's request. Reintroduce a picker (or a settings
  // toggle) later if branch-only / working-only views are needed.
  const scope: DiffScope = "auto";
  const [baseBranch, setBaseBranch] = useState<string | null>(null);
  const [currentBranch, setCurrentBranch] = useState<string | null>(null);

  // Fetch the current branch so the toolbar can show "base → branch".
  useEffect(() => {
    if (!activeCwd) { setCurrentBranch(null); return; }
    let cancelled = false;
    apiGit(activeCwd, session).then(g => {
      if (!cancelled) setCurrentBranch(g.branch ?? null);
    });
    return () => { cancelled = true; };
  }, [activeCwd, session]);

  const refresh = useCallback(() => {
    if (!activeCwd) return;
    setLoading(true); setErr("");
    apiGitDiff(activeCwd, undefined, scope, session).then(r => {
      if (r.error) setErr(r.error);
      else {
        setRaw(r.diff ?? "");
        setBaseBranch(r.baseBranch ?? null);
      }
      setLoading(false);
    });
  }, [activeCwd, scope, session]);

  // Initial fetch + refetch on cwd change.
  useEffect(() => { refresh(); }, [refresh]);

  const files = useMemo(() => parseUnifiedDiff(raw), [raw]);

  return (
    <div style={{
      display: "flex", flexDirection: "column",
      height: "100%", minHeight: 0,
      background: "var(--sidebar)",
    }}>
      {/* ── Toolbar ──
          [📁 base → current] (or just current if on main) ......
          [×]. Padded so the folder icon sits at x≈12 — same x as
          the chevrons in the file headers below, so the eye lands
          on a single left edge from toolbar through file list. */}
      <div style={{
        height: 36, flexShrink: 0,
        display: "flex", alignItems: "center",
        padding: "0 8px 0 0",
        gap: 0,
      }}>
        <div data-pane-handle="true" style={{
          width: 4, alignSelf: "stretch",
          cursor: "grab", flexShrink: 0,
        }} title="Drag to rearrange" />

        {currentBranch && (() => {
          // Resolve the base branch to show in front of the arrow. The
          // diff API only returns it when scope=branch, so for working-
          // tree diffs we'd otherwise fall back to just the current
          // branch. Default to "main" when nothing is known so the
          // label is always "base → current" (the slash in branch
          // names like `fleet/proton-ef05cbe4` was getting mistaken
          // for the separator). When the user IS on the base branch
          // itself, drop the arrow entirely.
          const effectiveBase = baseBranch ?? "main";
          const showArrow = effectiveBase !== currentBranch;
          return (
            <span style={{
              display: "inline-flex", alignItems: "center", gap: 7,
              padding: "3px 8px",
              fontFamily: MONO,
              fontSize: 12, fontWeight: 500,
              color: "#e0e0e0",
              letterSpacing: -0.1,
              minWidth: 0, overflow: "hidden",
            }}>
              <FolderOpen size={12} style={{ color: "#9a9a9a", flexShrink: 0 }} />
              {showArrow ? (
                <>
                  <span style={{
                    color: "#9a9a9a",
                    overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
                  }}>{effectiveBase}</span>
                  <ArrowRight size={12} strokeWidth={2} style={{ color: "#9a9a9a", flexShrink: 0 }} />
                  <span style={{
                    overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
                  }}>{currentBranch}</span>
                </>
              ) : (
                <span style={{
                  overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
                }}>{currentBranch}</span>
              )}
            </span>
          );
        })()}

        <div style={{ flex: 1 }} />

        <TermActionBtn title="Close diff pane" onClick={() => requestClose?.("diff")}>
          <X size={13} />
        </TermActionBtn>
      </div>

      {/* ── Body ──
          One scroll surface, files stacked. Each file gets a sticky
          header so the user always knows what they're looking at
          while scrolling through long diffs. */}
      <div className="scroll-subtle" style={{
        flex: 1, minHeight: 0, overflowY: "auto",
        background: "var(--sidebar)",
        fontFamily: MONO, fontSize: 11.5, lineHeight: 1.55,
      }}>
        {!activeCwd && (
          <DiffEmptyState
            icon={<GitBranch size={20} color="#5a5a5a" />}
            title="No active project"
            hint="Open a session to see its working-tree diff."
          />
        )}
        {activeCwd && loading && (
          <DiffEmptyState hint="Loading diff…" />
        )}
        {activeCwd && !loading && err && /not a git repository/i.test(err) && (
          <DiffEmptyState
            icon={<GitBranch size={20} color="#9a9a9a" />}
            title="Not a git repository"
            hint="This folder isn't tracked by git, so there's nothing to diff. Initialise it with `git init` (or open a project that already has git) to see changes here."
            cwd={activeCwd}
          />
        )}
        {activeCwd && !loading && err && !/not a git repository/i.test(err) && (
          <DiffEmptyState
            icon={<AlertCircle size={20} color="#ff8888" />}
            title="Diff failed"
            hint={err}
            cwd={activeCwd}
          />
        )}
        {activeCwd && !loading && !err && files.length === 0 && (
          <DiffEmptyState
            icon={<CheckCircle2 size={20} color="#4ade80" opacity={0.8} />}
            title="Working tree clean"
            hint={baseBranch
              ? `No commits ahead of ${baseBranch} and no uncommitted changes.`
              : "Nothing changed — working tree clean and branch even with base."}
          />
        )}
        {activeCwd && !loading && !err && files.length > 0 && (
          files.map((f, i) => <DiffFileBlock key={`${f.file}-${i}`} file={f} />)
        )}
      </div>
    </div>
  );
}

/* (DiffScopePill removed — toolbar no longer surfaces scope picking.
    `scope` is pinned to "auto" inside DiffView, which is the most
    useful default for a quick at-a-glance diff. Reintroduce here when
    we need a Working/Branch toggle back in the UI.) */

/* Empty / loading / error placeholder shared by all three states.
   Vertically centered, restrained color, no busy spinner — matches
   the quiet "Working tree clean" pattern from GitPanel.

   When `cwd` is supplied we render a tiny mono pill underneath so the
   user can see exactly which folder we asked git about. Saves them
   guessing whether the wrong project was being inspected. */
function DiffEmptyState({
  icon, title, hint, cwd,
}: { icon?: React.ReactNode; title?: string; hint: string; cwd?: string }) {
  return (
    <div style={{
      display: "flex", flexDirection: "column",
      alignItems: "center", justifyContent: "center",
      gap: 8, padding: "60px 20px",
      color: "#9a9a9a",
    }}>
      {icon}
      {title && (
        <span style={{ fontSize: 12.5, fontWeight: 600, color: "#c8c8c8", fontFamily: SANS }}>{title}</span>
      )}
      <span style={{
        fontSize: 11.5, color: "#7a7a7a", fontFamily: SANS,
        textAlign: "center", maxWidth: 420, lineHeight: 1.5,
        whiteSpace: "pre-wrap", wordBreak: "break-word",
      }}>{hint}</span>
      {cwd && (
        <span style={{
          marginTop: 6, padding: "3px 8px",
          fontSize: 10.5, fontFamily: MONO,
          color: "#8D8D8D",
          background: "var(--c-srf2)",
          border: "1px solid var(--c-brd)",
          borderRadius: 4,
          maxWidth: "90%",
          overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
          direction: "rtl", textAlign: "left",
        }}>{cwd}</span>
      )}
    </div>
  );
}

/* One file in the diff. Sticky header reads as the section title;
   below it the lines render with a fixed-width line-number gutter
   so additions and deletions align. */
function DiffFileBlock({ file }: { file: { file: string; lines: DiffLine[] } }) {
  const [collapsed, setCollapsed] = useState(false);
  const adds = file.lines.filter(l => l.kind === "add").length;
  const dels = file.lines.filter(l => l.kind === "del").length;
  return (
    // No borderTop — used to render a separator under the toolbar /
    // between files; user explicitly wants the toolbar to flow into
    // the file list without a dividing line.
    <div>
      {/* Sticky file header */}
      <div
        onClick={() => setCollapsed(c => !c)}
        style={{
          position: "sticky", top: 0, zIndex: 1,
          display: "flex", alignItems: "center", gap: 8,
          padding: "8px 12px",
          background: "var(--sidebar)",
          borderBottom: collapsed ? "none" : "1px solid var(--c-brd)",
          cursor: "pointer",
          userSelect: "none",
        }}
      >
        <ChevronRight
          size={11}
          color="#8D8D8D"
          style={{
            transform: collapsed ? "rotate(0deg)" : "rotate(90deg)",
            transition: "transform 0.12s",
            flexShrink: 0,
          }}
        />
        <span style={{
          fontSize: 11.5, fontFamily: MONO, color: "#e6e6e6",
          flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
        }}>{file.file}</span>
        {adds > 0 && <span style={{ fontSize: 11, color: "#4ade80", fontFamily: MONO }}>+{adds}</span>}
        {dels > 0 && <span style={{ fontSize: 11, color: "#ff8888", fontFamily: MONO }}>−{dels}</span>}
      </div>

      {/* Lines */}
      {!collapsed && file.lines.map((line, idx) => (
        <DiffLineRow key={idx} line={line} />
      ))}
    </div>
  );
}

/* Single diff line. Fixed left gutter holds old/new line numbers,
   then the content with kind-specific bg/fg. Whitespace preserved
   via white-space: pre. */
function DiffLineRow({ line }: { line: DiffLine }) {
  const isAdd = line.kind === "add";
  const isDel = line.kind === "del";
  const isHunk = line.kind === "hunk";
  const isMeta = line.kind === "meta";

  let bg = "transparent";
  let fg = "#c8c8c8";
  let prefix = " ";
  if (isAdd)       { bg = "rgba(74,222,128,0.08)"; fg = "#86efac"; prefix = "+"; }
  else if (isDel)  { bg = "rgba(255,107,107,0.08)"; fg = "#ff8888"; prefix = "−"; }
  else if (isHunk) { bg = "rgba(96,165,250,0.06)"; fg = "#60a5fa"; prefix = " "; }
  else if (isMeta) { fg = "#7a7a7a"; }

  // Hunk and meta lines don't carry line numbers (they're scaffolding).
  const showNums = !isHunk && !isMeta;
  const oldNum = isAdd ? "" : (line.oldN ?? "");
  const newNum = isDel ? "" : (line.newN ?? "");

  return (
    <div style={{
      display: "flex",
      background: bg,
      color: fg,
      fontStyle: isHunk ? "italic" : "normal",
    }}>
      {/* Gutter: old | new line numbers, fixed widths so columns align */}
      {showNums ? (
        <>
          <span style={{
            width: 44, padding: "0 6px 0 10px", textAlign: "right",
            color: "#5a5a5a", fontFamily: MONO, flexShrink: 0,
            userSelect: "none",
          }}>{oldNum}</span>
          <span style={{
            width: 44, padding: "0 6px 0 0", textAlign: "right",
            color: "#5a5a5a", fontFamily: MONO, flexShrink: 0,
            userSelect: "none",
          }}>{newNum}</span>
        </>
      ) : (
        <span style={{ width: 88, flexShrink: 0 }} />
      )}
      <span style={{
        width: 14, textAlign: "center", flexShrink: 0,
        color: isAdd ? "#4ade80" : isDel ? "#ff6b6b" : "transparent",
        userSelect: "none",
      }}>{prefix}</span>
      <span style={{
        flex: 1, whiteSpace: "pre",
        paddingRight: 12, overflow: "hidden",
      }}>{line.text}</span>
    </div>
  );
}
