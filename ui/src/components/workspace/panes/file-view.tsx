/**
 * The File pane: the open file in CodeMirror, with save, copy and a
 * markdown preview toggle.
 */
import { useState, useEffect, useRef, useCallback, useContext } from "react";
import type { EditorView, ViewUpdate } from "@codemirror/view";
import { Code2, X, Search, Pencil, FileText, Copy, FolderOpen, AlertCircle, Eye } from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { MONO, SANS } from "@/components/workspace/typography";
import { useServerConnState, useSessionServer, type RunServer } from "@/components/workspace/use-run-server";
import { paneGateCopy, retryNote } from "@/components/remote/status";
import { connectServer, type ConnState } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import { useThemeStore } from "@/stores/theme-store";
import { apiFile, apiSave } from "./fs-api";
import { buildEditorExtensions } from "./editor-setup";
import { TermActionBtn } from "./terminal-view";
import { MarkdownPreview } from "./markdown-preview";

/* ══════════════════════════════════════════════════════════
   FileView — singleton CodeMirror editor pane.

   Reads `openFilePath` from the store; rebuilds the editor on
   every path change. Powers:
     - Real syntax highlighting (oneDark via the existing
       buildEditorExtensions helper, language picked by extension)
     - In-file search (⌘F or the search button → CodeMirror's
       built-in search panel)
     - Save (⌘S → PUT /api/fs/file)
     - Reveal in Finder (Electron shell.showItemInFolder)
     - Copy path
     - Drag-handle on the "File" label so the pane participates in
       the workspace grid's reorder/resize like any other pane.

   The visual ramp matches Diff / Files: same header height, same
   action-button styling, same picker-on-toggle behaviour. CodeMirror
   itself is themed via the user's active Fleet theme + oneDark
   highlights, so the pane never looks alien dropped next to the
   terminal or diff card.
   ══════════════════════════════════════════════════════════ */
export function FileView() {
  const requestClose = useContext(PaneCloseContext);
  const openPath = useAppStore(s => s.openFilePath);
  // The file is read and saved on the machine of the session that opened
  // it: through that session on its server, else here. Once that session
  // is gone or runs somewhere else, the pane shows no file rather than
  // the same path on another machine.
  const fileServer = useSessionServer(useAppStore(s => s.openFileSessionId));
  const openServerId = useAppStore(s => s.openFileServerId);
  const stranded = openServerId !== (fileServer?.connectionId ?? null);
  const path = stranded ? null : openPath;
  const fileSession = fileServer?.sessionId;
  // A server file whose connection dropped: the editor and its edits stay,
  // and nothing is saved (no request goes out) until it's back.
  const connState = useServerConnState(fileServer?.connectionId).state;
  const connected = !fileServer || connState.kind === "connected";
  const [reloadKey, setReloadKey] = useState(0);
  const colorTheme = useThemeStore(s => s.colorTheme);
  const isDark     = useThemeStore(s => s.theme) === "dark";

  const editorRef = useRef<HTMLDivElement>(null);
  const viewRef   = useRef<EditorView | null>(null);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const readonlyCompRef = useRef<any>(null);
  const [saved,     setSaved]     = useState(true);
  const [loading,   setLoading]   = useState(false);
  const [err,       setErr]       = useState("");
  const [mdSource,  setMdSource]  = useState<string | null>(null);
  const [viewMode,  setViewMode]  = useState<"preview" | "code">("preview");
  const [isEditing, setIsEditing] = useState(false);

  const ext = path ? ((path.split("/").pop() ?? "").split(".").pop()?.toLowerCase() ?? "") : "";
  const isMarkdown = ext === "md" || ext === "mdx";

  const copyPath = useCallback(() => {
    if (!path) return;
    navigator.clipboard?.writeText(path).catch(() => {});
  }, [path]);

  const save = useCallback(async () => {
    const view = viewRef.current;
    if (!view || !path || !connected) return;
    const ok = await apiSave(path, view.state.doc.toString(), fileSession);
    if (ok) setSaved(true);
  }, [path, fileSession, connected]);

  const toggleEdit = useCallback(async () => {
    const view = viewRef.current;
    const comp = readonlyCompRef.current;
    if (!view || !comp) return;
    const next = !isEditing;
    setIsEditing(next);
    const { EditorState: ES } = await import("@codemirror/state");
    view.dispatch({ effects: comp.reconfigure(ES.readOnly.of(!next)) });
    if (next) setTimeout(() => view.focus(), 0);
  }, [isEditing]);

  const openSearch = useCallback(async () => {
    const view = viewRef.current;
    if (!view) return;
    const { openSearchPanel } = await import("@codemirror/search");
    openSearchPanel(view);
  }, []);

  const revealInFolder = useCallback(() => {
    if (!path || fileSession) return;
    const api = window.electronAPI;
    if (api?.showItemInFolder) api.showItemInFolder(path).catch(() => {});
  }, [path, fileSession]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "s") { e.preventDefault(); save(); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [save]);

  // Reset view mode to preview when switching to a markdown file
  useEffect(() => {
    if (path) setViewMode(isMarkdown ? "preview" : "code");
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  useEffect(() => {
    if (!path) {
      try { viewRef.current?.destroy(); } catch { /* already gone */ }
      viewRef.current = null;
      if (editorRef.current) editorRef.current.innerHTML = "";
      setMdSource(null);
      return;
    }
    let destroyed = false;
    setLoading(true); setErr(""); setSaved(true); setMdSource(null);
    try { viewRef.current?.destroy(); } catch { /* already gone */ }
    viewRef.current = null;
    if (editorRef.current) editorRef.current.innerHTML = "";

    const fileExt = (path.split("/").pop() ?? "").split(".").pop()?.toLowerCase() ?? "";
    const isMd = fileExt === "md" || fileExt === "mdx";

    (async () => {
      try {
        if (isMd) {
          const r = await apiFile(path, fileSession);
          if (destroyed) return;
          if (r.error) { setErr(r.error); setLoading(false); return; }
          setMdSource(r.content ?? "");
          setLoading(false);
        } else {
          const onUpdate = (u: ViewUpdate) => { if (u.docChanged) setSaved(false); };
          const [r, { extensions, EditorView, EditorState, readonlyComp }] = await Promise.all([
            apiFile(path, fileSession),
            buildEditorExtensions(colorTheme, isDark, fileExt, onUpdate),
          ]);
          if (destroyed || !editorRef.current) return;
          if (r.error) { setErr(r.error); setLoading(false); return; }
          readonlyCompRef.current = readonlyComp;
          setIsEditing(false);
          const state = EditorState.create({ doc: r.content ?? "", extensions });
          const view  = new EditorView({ state, parent: editorRef.current });
          viewRef.current = view;
          setLoading(false);
        }
      } catch (e) {
        if (!destroyed) { setErr(String(e)); setLoading(false); }
      }
    })();

    return () => { destroyed = true; };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, colorTheme, viewMode, fileSession, reloadKey]);

  // Back from a drop with no file to show (the read failed while it was
  // down): read it again. A file that did load is left as it is, edits
  // and all.
  const wasConnected = useRef(connected);
  useEffect(() => {
    const back = connected && !wasConnected.current;
    wasConnected.current = connected;
    if (back && err) setReloadKey(k => k + 1);
  }, [connected, err]);

  // Rebuild CodeMirror when switching from preview → code on a markdown file
  useEffect(() => {
    if (!path || !isMarkdown || viewMode !== "code" || loading) return;
    if (viewRef.current) return; // already built
    let destroyed = false;
    setLoading(true);
    if (editorRef.current) editorRef.current.innerHTML = "";
    (async () => {
      try {
        const onUpdate = (u: ViewUpdate) => { if (u.docChanged) setSaved(false); };
        const [r, { extensions, EditorView, EditorState, readonlyComp }] = await Promise.all([
          apiFile(path, fileSession),
          buildEditorExtensions(colorTheme, isDark, ext, onUpdate),
        ]);
        if (destroyed || !editorRef.current) return;
        if (r.error) { setErr(r.error); setLoading(false); return; }
        readonlyCompRef.current = readonlyComp;
        setIsEditing(false);
        const state = EditorState.create({ doc: r.content ?? "", extensions });
        const view  = new EditorView({ state, parent: editorRef.current });
        viewRef.current = view;
        setLoading(false);
      } catch (e) {
        if (!destroyed) { setErr(String(e)); setLoading(false); }
      }
    })();
    return () => { destroyed = true; };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewMode]);

  const displayPath = path
    ? (path.length > 60 ? "…" + path.slice(path.length - 60) : path)
    : null;

  const showPreview = isMarkdown && viewMode === "preview";
  const showEditor  = !isMarkdown || viewMode === "code";

  return (
    <div style={{
      display: "flex", flexDirection: "column",
      height: "100%", minHeight: 0,
      background: "var(--sidebar)",
    }}>
      {/* Header */}
      <div style={{
        height: 38, flexShrink: 0,
        display: "flex", alignItems: "center",
        padding: "0 6px 0 12px", gap: 6,
        borderBottom: "1px solid rgba(255,255,255,0.05)",
      }}>
        <span data-pane-handle="true" style={{ flex: 1, fontSize: 12.5, fontWeight: 600, color: "#e6e6e6", letterSpacing: 0.1, cursor: "grab" }}>File</span>
        {!saved && path && (
          <div title="Unsaved changes" style={{
            width: 6, height: 6, borderRadius: "50%",
            background: "#fbbf24", flexShrink: 0,
          }} />
        )}
        <TermActionBtn title="Close file pane" onClick={() => requestClose?.("file")}>
          <X size={13} />
        </TermActionBtn>
      </div>

      {/* Sub-header — flat strip, no box */}
      {path && (
        <div style={{
          flexShrink: 0,
          display: "flex", alignItems: "center", gap: 2,
          padding: "3px 6px 3px 12px",
          background: "#252525",
          borderBottom: "1px solid rgba(255,255,255,0.06)",
        }}>
          <span
            onClick={copyPath}
            title={path}
            style={{
              flex: 1, minWidth: 0, fontSize: 10.5, fontFamily: MONO,
              color: "#888",
              overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
              cursor: "pointer", direction: "rtl", textAlign: "left",
            }}
          >{displayPath}</span>
          {isMarkdown && (
            <FileActionChip
              title={viewMode === "preview" ? `Edit source (${formatShortcut(["Mod", "E"])})` : `Preview (${formatShortcut(["Mod", "E"])})`}
              onClick={() => setViewMode(v => v === "preview" ? "code" : "preview")}
            >
              {viewMode === "preview" ? <Code2 size={11} /> : <Eye size={11} />}
            </FileActionChip>
          )}
          {!showPreview && (
            <FileActionChip title={`Search in file (${formatShortcut(["Mod", "F"])})`} onClick={openSearch}>
              <Search size={11} />
            </FileActionChip>
          )}
          {!showPreview && (
            <FileActionChip
              title={isEditing ? "Lock file (stop editing)" : "Edit file"}
              onClick={toggleEdit}
              accent={isEditing}
            >
              <Pencil size={11} />
            </FileActionChip>
          )}
          {!fileSession && (
            <FileActionChip title="Reveal in Finder" onClick={revealInFolder}>
              <FolderOpen size={11} />
            </FileActionChip>
          )}
          <FileActionChip title="Copy path" onClick={copyPath}>
            <Copy size={11} />
          </FileActionChip>
        </div>
      )}

      {path && fileServer && !connected && <ConnectionBanner server={fileServer} state={connState} />}

      {/* Body */}
      {!path ? (
        <div style={{
          flex: 1, display: "flex", flexDirection: "column",
          alignItems: "center", justifyContent: "center",
          gap: 8, padding: "60px 20px", color: "#9a9a9a", textAlign: "center",
        }}>
          <FileText size={20} color="#5a5a5a" />
          <span style={{ fontSize: 12.5, fontWeight: 600, color: "#c8c8c8", fontFamily: SANS }}>
            No file open
          </span>
          <span style={{ fontSize: 11.5, color: "#7a7a7a", fontFamily: SANS, maxWidth: 280, lineHeight: 1.5 }}>
            Click a file in the Files pane to view it here.
          </span>
        </div>
      ) : err ? (
        <div style={{
          flex: 1, display: "flex", flexDirection: "column",
          alignItems: "center", justifyContent: "center",
          gap: 8, padding: "60px 20px", color: "#fca5a5", textAlign: "center",
        }}>
          <AlertCircle size={20} color="#ff8888" />
          <span style={{ fontSize: 12.5, fontWeight: 600, color: "#fca5a5", fontFamily: SANS }}>
            Couldn't open file
          </span>
          <span style={{ fontSize: 11.5, color: "#9a9a9a", fontFamily: SANS, maxWidth: 320, lineHeight: 1.5 }}>
            {err}
          </span>
        </div>
      ) : (
        <div style={{ flex: 1, minHeight: 0, position: "relative", display: "flex", flexDirection: "column" }}>
          {loading && (
            <div style={{
              position: "absolute", inset: 0,
              display: "flex", alignItems: "center", justifyContent: "center",
              color: "#7a7a7a", fontSize: 12, fontFamily: SANS, pointerEvents: "none",
              zIndex: 2,
            }}>Loading…</div>
          )}
          {showPreview && !loading && mdSource !== null && (
            <MarkdownPreview source={mdSource} />
          )}
          <div ref={editorRef} style={{
            flex: 1, minHeight: 0,
            display: showEditor && !loading ? "block" : "none",
            height: "100%",
          }} />
        </div>
      )}
    </div>
  );
}

/* Compact 22x22 chip used in the FileView sub-header. Smaller +
   tighter than TermActionBtn (which is sized for the 44px primary
   header) so the path row reads as a quieter strip. */
function FileActionChip({
  title, onClick, disabled, accent, children,
}: {
  title: string;
  onClick?: () => void;
  disabled?: boolean;
  accent?: boolean;
  children: React.ReactNode;
}) {
  const accentColor = "#FFC799";
  return (
    <button
      onClick={disabled ? undefined : onClick}
      title={title}
      onMouseDown={e => e.preventDefault()}
      style={{
        width: 22, height: 22, borderRadius: 5,
        display: "inline-flex", alignItems: "center", justifyContent: "center",
        background: accent ? "rgba(255,199,153,0.12)" : "none",
        border: "none", outline: "none",
        color: accent ? accentColor : "#9a9a9a",
        cursor: disabled ? "default" : "pointer",
        opacity: disabled ? 0.4 : 1,
        flexShrink: 0,
        transition: "background 0.1s, color 0.1s",
      }}
      onMouseEnter={e => { if (!disabled) { e.currentTarget.style.background = accent ? "rgba(255,199,153,0.20)" : "rgba(255,255,255,0.08)"; e.currentTarget.style.color = accent ? accentColor : "#e0e0e0"; } }}
      onMouseLeave={e => { e.currentTarget.style.background = accent ? "rgba(255,199,153,0.12)" : "none"; e.currentTarget.style.color = accent ? accentColor : "#9a9a9a"; }}
    >
      {children}
    </button>
  );
}

/* Above a server file while its connection is down: what's wrong, that the
   edits are kept, and the button that brings the connection back. */
function ConnectionBanner({ server, state }: { server: RunServer; state: ConnState }) {
  const focusPrompt = useRemoteStore(s => s.focusPrompt);
  const copy = paneGateCopy(state, server.name);
  if (!copy) return null;
  const note = retryNote(state);
  const act = () => {
    if (state.kind === "needs_you") focusPrompt(state.prompt_id);
    else connectServer(server.connectionId).catch(() => {});
  };
  return (
    <div role="status" style={{
      flexShrink: 0,
      display: "flex", alignItems: "center", gap: 10,
      padding: "6px 12px",
      borderBottom: "1px solid var(--c-brd)",
      background: "var(--c-srf2)",
      fontSize: 11.5, fontFamily: SANS, color: "var(--c-dim)",
    }}>
      <div style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", gap: 2 }}>
        <span style={{ color: "var(--c-med)" }}>{copy.line}</span>
        {note && <span>{note}</span>}
        <span>Your edits are kept. Saving works again once it's connected.</span>
      </div>
      {copy.action && (
        <button type="button" onClick={act} style={{
          flexShrink: 0,
          background: "transparent",
          color: "var(--c-med)",
          border: "1px solid var(--c-brd2, var(--c-brd))",
          borderRadius: 6,
          padding: "3px 9px",
          cursor: "pointer",
          fontSize: 11.5,
          fontWeight: 500,
          fontFamily: "inherit",
        }}>{copy.action}</button>
      )}
    </div>
  );
}
