/**
 * What the Browser panel shows, for the panel's tab (workspace/panes/tabs.tsx):
 * the page's title and its icon, as Claude's tab shows them. The browser view sets them.
 * Also whether a menu from outside the view lies over the page (the tab bar's "+"): the
 * native webview paints above the DOM, so the view tucks it away meanwhile, as it does for
 * its own popovers.
 */
import { create } from "zustand";

export const useBrowserPage = create<{
  title: string; icon: string; overlay: boolean;
  setTitle: (t: string) => void; setIcon: (i: string) => void; setOverlay: (on: boolean) => void;
}>((set) => ({
  title: "",
  icon: "",
  overlay: false,
  setTitle: (title) => set(st => (st.title === title ? st : { title })),
  // only a web or inline image: the address the page itself names for its icon
  setIcon: (icon) => set(st => {
    const ok = /^(https?:|data:image\/)/i.test(icon) ? icon : "";
    return st.icon === ok ? st : { icon: ok };
  }),
  setOverlay: (overlay) => set(st => (st.overlay === overlay ? st : { overlay })),
}));
