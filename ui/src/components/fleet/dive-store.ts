/** Which agent Fleet's map has dived into, if any: the app's right panel shows that agent's workspace. */
import { create } from "zustand";

/** The sessions whose latest messages Fleet is loading right now, so an open card can say so. */
export const useHistoryLoading = create<{ ids: Record<string, true>; mark: (id: string, on: boolean) => void }>(set => ({
  ids: {},
  mark: (id, on) => set(s => {
    if (on === !!s.ids[id]) return s;
    const ids = { ...s.ids };
    if (on) ids[id] = true; else delete ids[id];
    return { ids };
  }),
}));

export const useFleetDive = create<{ id: string | null; set: (id: string | null) => void }>(set => ({
  id: null,
  set: id => set(s => (s.id === id ? s : { id })),
}));
