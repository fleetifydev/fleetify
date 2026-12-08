/**
 * The File pane: the open file in CodeMirror, with save, copy and a
 * markdown preview toggle.
 */
import { useState, useEffect, useRef, useCallback } from "react";
import type { EditorView, ViewUpdate } from "@codemirror/view";
import { Code2, Search, Pencil, FileText, Copy, FolderOpen, AlertCircle, Eye, Save } from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { useActiveCwd } from "@/components/workspace/use-active-cwd";
import { useServerConnState, useSessionServer } from "@/components/workspace/use-run-server";
import { useThemeStore } from "@/stores/theme-store";
import { apiFile, apiSave } from "./fs-api";
import { buildEditorExtensions } from "./editor-setup";
import { PaneHeader, PaneBtn, PaneEmpty } from "./pane-kit";
import { MarkdownPreview } from "./markdown-preview";
import { ServerFileBanner } from "./files-editor";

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

   The header (pane-kit's PaneHeader) carries the file's name, its
   folder as a dim note, an unsaved dot and the file's actions, as
   Changes / Files do. Styles: globals.css, "pane:changes-files". CodeMirror
   itself is themed via the user's active Fleet theme + oneDark
   highlights, so the pane never looks alien dropped next to the
   terminal or diff card.
   ══════════════════════════════════════════════════════════ */
export function FileView() {
  const openPath = useAppStore(s => s.openFilePath);
  const activeCwd = useActiveCwd();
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

  // The header: the file's name, then its folder (relative to the
  // session's folder when it is inside it) as the dim note.
  const fileName = path ? (path.split(/[\\/]/).pop() || path) : "File";
  let folder = "";
  if (path) {
    // A server file's folder is shown from its session's folder there.
    const root = (fileServer ? fileServer.workdir : activeCwd)?.replace(/[\\/]+$/, "");
    const rel = root && path.startsWith(root + "/") ? path.slice(root.length + 1) : path;
    const cut = Math.max(rel.lastIndexOf("/"), rel.lastIndexOf("\\"));
    folder = cut > 0 ? rel.slice(0, cut) : "";
  }

  const showPreview = isMarkdown && viewMode === "preview";
  const showEditor  = !isMarkdown || viewMode === "code";

  return (
    <div className="pk-cf-pane">
      <PaneHeader
        view="file"
        title={
          <span className="pk-cf-ftitle" title={path ?? undefined}>
            <span className="pk-cf-ftitle__name">{fileName}</span>
            {!saved && path && <span className="pk-cf-dot" title="Unsaved changes" aria-label="Unsaved changes" />}
          </span>
        }
        note={folder && <span className="pk-cf-path" title={path ?? undefined}><bdi>{folder}</bdi></span>}
      >
        {path && !saved && (
          <PaneBtn title={`Save (${formatShortcut(["Mod", "S"])})`} onClick={save}>
            <Save size={13} />
          </PaneBtn>
        )}
        {path && isMarkdown && (
          <PaneBtn
            title={viewMode === "preview" ? `Edit source (${formatShortcut(["Mod", "E"])})` : `Preview (${formatShortcut(["Mod", "E"])})`}
            onClick={() => setViewMode(v => v === "preview" ? "code" : "preview")}
          >
            {viewMode === "preview" ? <Code2 size={14} /> : <Eye size={14} />}
          </PaneBtn>
        )}
        {path && !showPreview && (
          <PaneBtn title={`Search in file (${formatShortcut(["Mod", "F"])})`} onClick={openSearch}>
            <Search size={13} />
          </PaneBtn>
        )}
        {path && !showPreview && (
          <PaneBtn title={isEditing ? "Lock file (stop editing)" : "Edit file"} onClick={toggleEdit} active={isEditing}>
            <Pencil size={13} />
          </PaneBtn>
        )}
        {path && !fileSession && (
          <PaneBtn title="Reveal in Finder" onClick={revealInFolder}>
            <FolderOpen size={13} />
          </PaneBtn>
        )}
        {path && (
          <PaneBtn title="Copy path" onClick={copyPath}>
            <Copy size={13} />
          </PaneBtn>
        )}
      </PaneHeader>

      {path && fileServer && !connected && <ServerFileBanner server={fileServer} state={connState} />}

      {/* Body */}
      {!path ? (
        <PaneEmpty
          icon={<FileText size={18} />}
          title="No file open"
          text="Click a file in the Files pane to view it here."
        />
      ) : err ? (
        <PaneEmpty
          icon={<AlertCircle size={18} />}
          title="Couldn't open file"
          text={err}
        />
      ) : (
        <div className="pk-cf-editor">
          {loading && <div className="pk-cf-loading pk-cf-loading--over">Loading…</div>}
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
