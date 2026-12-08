/**
 * The tab in front of each tabbed workspace panel: the main one ("main"), or a
 * split pane's (keyed by its session). Its own module so a view can bring
 * another tab forward without importing the panel.
 */
import { create } from "zustand";
import type { WorkspaceView } from "@/stores/app-store";

export const useActiveTab = create<{ byKey: Record<string, WorkspaceView>; set: (k: string, v: WorkspaceView) => void }>((set) => ({
  byKey: {},
  set: (k, v) => set(st => (st.byKey[k] === v ? st : { byKey: { ...st.byKey, [k]: v } })),
}));

/** Bring `view` to the front of the panel `key` ("main", or a split pane's session id). */
export function showWorkspaceTab(key: string, view: WorkspaceView): void {
  useActiveTab.getState().set(key, view);
}
