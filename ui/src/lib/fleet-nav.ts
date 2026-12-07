import { create } from "zustand";
import { useAppStore } from "@/stores/app-store";

/** Fleet's two ways to look at the fleet: the map (the main surface) or the plain
 *  conversation with Fleet. The sidebar's top switch sets it; chat-view reads it. */
export type FleetView = "map" | "chat";

const VIEW_KEY = "fleet:view";

export const useFleetView = create<{ view: FleetView; setView: (v: FleetView) => void }>(set => ({
  view: (() => { try { return localStorage.getItem(VIEW_KEY) === "chat" ? "chat" : "map"; } catch { return "map"; } })(),
  setView: (view) => {
    set({ view });
    try { localStorage.setItem(VIEW_KEY, view); } catch { /* the choice just isn't remembered */ }
  },
}));

/** Back / forward through the places the user went: which page (Fleet, Routines,
 *  Marketplace) and which session. Recorded from the app store, so every way of
 *  moving (sidebar, map, shortcuts) lands in the history. */
type Place = { view: string; session: string | null };

const same = (a: Place, b: Place) => a.view === b.view && a.session === b.session;

export const useNavHistory = create<{ stack: Place[]; index: number }>(() => ({ stack: [], index: -1 }));

let replaying = false;
let listening = false;
let recordQueued = false;

/** Records where the user is now, once the move that changed it is done. */
function record() {
  recordQueued = false;
  const s = useAppStore.getState();
  const place: Place = { view: s.mainView, session: s.activeSessionId };
  const { stack, index } = useNavHistory.getState();
  const here = stack[index];
  if (here && same(here, place)) return;
  // a new move drops whatever was ahead, as a browser does; keep the last 100 places
  const next = [...stack.slice(0, index + 1), place].slice(-100);
  useNavHistory.setState({ stack: next, index: next.length - 1 });
}

/** Starts recording on first use (the arrows mount), not on import: a module
 *  that imports this one shouldn't touch the app store until it's needed. */
export function listenToNavigation() {
  if (listening) return;
  listening = true;
  const s = useAppStore.getState();
  useNavHistory.setState({ stack: [{ view: s.mainView, session: s.activeSessionId }], index: 0 });
  useAppStore.subscribe((s, prev) => {
    if (replaying || (s.mainView === prev.mainView && s.activeSessionId === prev.activeSessionId)) return;
    // One move is often several store updates in a row: opening a session from the sidebar, the palette or
    // Cmd/Ctrl+1-9 sets the Fleet page (which clears the session) and then the session. Record once they're all
    // in, at the end of the task, so Back from that session returns to the one before, not to Fleet.
    if (recordQueued) return;
    recordQueued = true;
    queueMicrotask(record);
  });
}

function go(step: -1 | 1) {
  const { stack, index } = useNavHistory.getState();
  const target = stack[index + step];
  if (!target) return;
  const app = useAppStore.getState();
  // a session that was deleted since is skipped over: land on the page it was on
  const session = target.session && app.sessions.some(x => x.id === target.session) ? target.session : null;
  replaying = true;
  try {
    app.setMainView(target.view as typeof app.mainView);
    app.setActiveSession(session);
  } finally {
    replaying = false;
  }
  useNavHistory.setState({ index: index + step });
}

export const goBack = () => go(-1);
export const goForward = () => go(1);
