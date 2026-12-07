/**
 * The workspace panel as Claude's side pane: a tab per open view across the
 * top, a "+" to open another, and the panel's own buttons (full size, close)
 * on the right; under it the view in front, its header turned into its
 * toolbar (pane-kit.tsx PaneChromeContext). Every open view stays mounted, the
 * ones behind hidden, so a terminal keeps its shell and a page its place when
 * the user switches away and back.
 */
import { useEffect, useRef, useState } from "react";
import { X, Maximize2, Minimize2, PanelRight, File as FileIcon } from "lucide-react";
import { useAppStore, type WorkspaceView } from "@/stores/app-store";
import { usePaneSessionId, useIsInPane } from "@/components/chat/pane-session-context";
import { useFleetDive } from "@/components/fleet/dive-store";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { AddViewButton, PANEL_VIEWS, AGENT_VIEW, PanelLauncher } from "@/components/workspace/panel-views";
import { PaneChromeContext, PaneSlotContext } from "./pane-kit";
import { useBrowserPage } from "@/lib/browser-page";
import { WorkspacePane } from "./grid";
import { useActiveTab } from "./active-tab";

const LABELS: Record<string, string> = { file: "File", editor: "Editor", preview: "Browser" };
const viewOf = (v: WorkspaceView) => [...PANEL_VIEWS, AGENT_VIEW].find(x => x.id === (v === "preview" ? "browser" : v));


export function WorkspaceTabs({ views: given }: { views: WorkspaceView[] }) {
  // an old "preview" tab is the browser now: never two browsers on the one native webview
  // …and a lone "file" view is the Files view's editor now
  const views = given.filter(v => !(v === "preview" && given.includes("browser")) && !(v === "file" && given.includes("files")));
  const inPane = useIsInPane();
  const sid = usePaneSessionId();
  const key = inPane && sid ? sid : "main";
  const stored = useActiveTab(s => s.byKey[key]);
  const setActive = useActiveTab(s => s.set);
  const fullscreen = useAppStore(s => s.rightPanelFullscreen);
  // the browser's tab reads as its page, as Claude's does
  const pageTitle = useBrowserPage(s => s.title);
  const pageIcon = useBrowserPage(s => s.icon);
  const [badIcon, setBadIcon] = useState("");
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  // the Files tab reads as its open file, as Claude's does (a split pane's own)
  const openFilePath = useAppStore(s => (inPane && sid ? s.paneOpenFiles[sid] ?? null : s.openFilePath));
  const fileName = openFilePath ? openFilePath.split(/[\\/]/).pop() || null : null;
  const isFiles = (v: WorkspaceView) => v === "files" || v === "file";
  const labelOf = (v: WorkspaceView) => ((v === "browser" || v === "preview") && pageTitle ? pageTitle
    : isFiles(v) && fileName ? fileName
    : viewOf(v)?.label ?? LABELS[v] ?? v);
  const active: WorkspaceView | undefined = stored && views.includes(stored) ? stored : views[views.length - 1];

  // a view just opened (from the menu, a key, a link) comes to the front
  const prev = useRef<WorkspaceView[]>(views);
  useEffect(() => {
    const added = views.find(v => !prev.current.includes(v));
    if (added) setActive(key, added);
    prev.current = views;
  }, [views, key, setActive]);
  // a file opened from anywhere brings the Files tab to the front
  const lastFile = useRef(openFilePath);
  useEffect(() => {
    if (openFilePath && openFilePath !== lastFile.current) {
      const files = views.find(isFiles);
      if (files) setActive(key, files);
    }
    lastFile.current = openFilePath;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openFilePath]);

  const closeTab = (v: WorkspaceView) => {
    const st = useAppStore.getState();
    if (v === active) {
      const i = views.indexOf(v);
      const next = views[i + 1] ?? views[i - 1];
      if (next) setActive(key, next);
    }
    if (inPane && sid) st.paneRemoveWorkspaceView(sid, v);
    else st.removeWorkspaceView(v);
  };
  const closePanel = () => {
    const st = useAppStore.getState();
    if (st.rightPanelFullscreen) st.setRightPanelFullscreen(false);
    // a split pane's panel is its own; the agent dived into on Fleet's map is shown in the app's right panel
    if (inPane && sid && sid !== useFleetDive.getState().id) st.togglePaneRightPanel(sid);
    else st.toggleRightPanel();
  };

  return (
    <PaneCloseContext.Provider value={closeTab}>
      <div className="ws-tabs-root">
        <div className="ws-tabbar">
          <div className="ws-tabs" role="tablist" aria-label="Open views">
            {views.map(v => {
              const meta = viewOf(v);
              const Icon = meta?.Icon;
              const on = v === active;
              return (
                <div key={v} role="tab" aria-selected={on} tabIndex={0} className={`ws-tab${on ? " is-on" : ""}`}
                  onClick={() => setActive(key, v)}
                  // the tab's own keys only: Enter or Space on its ✕ is that button's, and closes the tab
                  onKeyDown={e => { if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); setActive(key, v); } }}
                  onAuxClick={e => { if (e.button === 1) closeTab(v); }}>
                  {(v === "browser" || v === "preview") && pageIcon && pageIcon !== badIcon
                    ? <img src={pageIcon} alt="" className="ws-tab__favicon" onError={() => setBadIcon(pageIcon)} />
                    : isFiles(v) && fileName ? <FileIcon size={14} strokeWidth={1.75} />
                    : Icon && <Icon size={14} strokeWidth={1.75} />}
                  <span className="ws-tab__label">{labelOf(v)}</span>
                  <button type="button" className="ws-tab__x" title="Close tab" aria-label="Close tab"
                    onClick={e => { e.stopPropagation(); closeTab(v); }} onMouseDown={e => e.preventDefault()}>
                    <X size={12} />
                  </button>
                </div>
              );
            })}
          </div>
          {views.length > 0 && <AddViewButton />}
          <span className="ws-tabbar__gap" />
          <span ref={setSlot} className="ws-tabbar__slot" />
          {!inPane && (
            <button type="button" className={`chat-head-btn${fullscreen ? " is-on" : ""}`} title={fullscreen ? "Back to the side" : "Full size"}
              onClick={() => useAppStore.getState().setRightPanelFullscreen(!fullscreen)}>
              {fullscreen ? <Minimize2 size={15} strokeWidth={1.75} /> : <Maximize2 size={15} strokeWidth={1.75} />}
            </button>
          )}
          {/* the same toggle the chat header shows while the panel is closed, moved here while it is open */}
          <button type="button" className="chat-head-btn is-on" title="Hide panel" aria-pressed onClick={closePanel}>
            <PanelRight size={16} strokeWidth={1.75} />
          </button>
        </div>
        <div className="ws-tabbody">
          {!views.length && <div className="ws-tabpane"><PanelLauncher /></div>}
          {views.map(v => (
            <div key={v} className="ws-tabpane" data-pane={v} hidden={v !== active}>
              <PaneChromeContext.Provider value={{ tabs: true, label: viewOf(v)?.label ?? LABELS[v] ?? v }}>
                <PaneSlotContext.Provider value={v === active ? slot : null}>
                  <WorkspacePane view={v} />
                </PaneSlotContext.Provider>
              </PaneChromeContext.Provider>
            </div>
          ))}
        </div>
      </div>
    </PaneCloseContext.Provider>
  );
}
