/**
 * The workspace's right panel: `WorkspacePanel` mounts the grid of open
 * panes. The panes live in ./panes/; this module stays the entry point and
 * re-exports what other modules (and tests) import from here.
 */
import { useAppStore } from "@/stores/app-store";
import { usePaneSessionId, useIsInPane } from "@/components/chat/pane-session-context";
import { WorkspaceTabs } from "./panes/tabs";
export { apiSave } from "./panes/fs-api";
export { buildEditorExtensions } from "./panes/editor-setup";
export { SubagentContent } from "./panes/agent-pane";
export { TerminalView } from "./panes/terminal-view";
export { MarkdownPreview } from "./panes/markdown-preview";

/* ══════════════════════════════════════════════════════════
   WorkspacePanel — the right-panel shell. It mounts the grid of
   the views the user picked (Preview / Diff / Terminal / Files /
   Tasks / …); RightPanelWrapper mounts it.
══════════════════════════════════════════════════════════ */
export function WorkspacePanel({ onClose: _onClose }: { onClose: () => void }) {
  // CRITICAL: `usePaneSessionId()` returns the global activeSessionId
  // as a fallback when there's no PaneSessionProvider above. So a
  // non-null pane id is NOT proof we're rendered inside a pane —
  // single-view always has an activeSessionId too. Branch on
  // `useIsInPane()` (which actually checks for the provider) and
  // only read the pane id afterwards. Last pass conflated the two
  // and broke the legacy right panel: single-view sessions hit the
  // pane branch with paneViewsById[id] === undefined → empty grid.
  const inPane = useIsInPane();
  const paneSid = usePaneSessionId();
  const globalOpenViews = useAppStore(s => s.openWorkspaceViews);
  const globalWorkspaceView = useAppStore(s => s.workspaceView);
  const paneViewsById = useAppStore(s => s.paneWorkspaceViews);

  const openViews = inPane && paneSid
    ? (paneViewsById[paneSid] ?? [])
    : globalOpenViews;

  // Backwards-compat: when nothing's been added to the grid yet but
  // legacy code still set `workspaceView`, treat that as a single-pane
  // grid so the panel doesn't go blank for older callers.
  const effectiveViews = openViews.length > 0
    ? openViews
    : (!inPane && globalWorkspaceView !== "editor" ? [globalWorkspaceView] : []);

  return (
    <div style={{
      height: "100%",
      display: "flex", flexDirection: "column",
      background: "transparent",
      overflow: "hidden",
    }}>
      {/* a tab per open view; with none, the list of views to open (panel-views.tsx PanelLauncher) */}
      <WorkspaceTabs views={effectiveViews} />
    </div>
  );
}
