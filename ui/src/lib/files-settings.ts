/**
 * The Files pane's settings (its "…" menu): the tree, where it sits, word
 * wrap, auto save and tab size. Kept in localStorage, so they hold across
 * launches and every Files tab shares them.
 */
import { create } from "zustand";

export type TreePos = "auto" | "left" | "right";
export interface FilesSettings {
  tree: boolean;
  pos: TreePos;
  wrap: boolean;
  autosave: boolean;
  tab: number;
  treeWidth: number;
}
const KEY = "fleet:files-settings";
const DEFAULTS: FilesSettings = { tree: true, pos: "auto", wrap: true, autosave: true, tab: 4, treeWidth: 240 };

function load(): FilesSettings {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<FilesSettings>;
    return {
      tree: typeof raw.tree === "boolean" ? raw.tree : DEFAULTS.tree,
      pos: raw.pos === "left" || raw.pos === "right" || raw.pos === "auto" ? raw.pos : DEFAULTS.pos,
      wrap: typeof raw.wrap === "boolean" ? raw.wrap : DEFAULTS.wrap,
      autosave: typeof raw.autosave === "boolean" ? raw.autosave : DEFAULTS.autosave,
      tab: raw.tab === 2 || raw.tab === 4 || raw.tab === 8 ? raw.tab : DEFAULTS.tab,
      treeWidth: typeof raw.treeWidth === "number" && raw.treeWidth >= 160 && raw.treeWidth <= 520 ? raw.treeWidth : DEFAULTS.treeWidth,
    };
  } catch { return DEFAULTS; }
}

export const useFilesSettings = create<FilesSettings & { set: (p: Partial<FilesSettings>) => void }>((set, get) => ({
  ...load(),
  set: (p) => {
    set(p);
    const { set: _omit, ...rest } = get();
    void _omit;
    try { localStorage.setItem(KEY, JSON.stringify(rest)); } catch { /* private mode */ }
  },
}));
