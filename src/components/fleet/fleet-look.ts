/** How Fleet's map looks: the house style while it is being chosen. Each look sets the space behind the
 *  map, how the cables are drawn, the cards, the mark, the composer and the opening, through
 *  `data-fleet-look` on the root element (styles in globals.css) and `useFleetLook` (geometry and
 *  timing in fleet-roots). The choice is kept on this machine. */
import { create } from "zustand";

export type Look = "metro" | "studio" | "classic" | "beams" | "circuit" | "roots";
export const LOOKS: { id: Look; label: string; hint: string }[] = [
  { id: "metro", label: "Metro", hint: "lines like a transit map: straight runs, rounded corners, a station where each line meets its card" },
  { id: "studio", label: "Studio", hint: "calm and exact: hairlines, soft depth, system type, frosted composer" },
  { id: "classic", label: "Classic", hint: "the map as it was: soft cables, the plain composer" },
  { id: "beams", label: "Light beams", hint: "deep space, cables of light, glass cards" },
  { id: "circuit", label: "Circuit", hint: "a board: square traces, chips, a terminal composer" },
  { id: "roots", label: "Living roots", hint: "roots that taper from the core, bare cards" },
];

// v6: Metro is the default again (Stations was tried and dropped); an earlier pick is not carried over
const KEY = "fleet:look:v6";
function load(): Look {
  try { const v = localStorage.getItem(KEY); if (v && LOOKS.some(l => l.id === v)) return v as Look; } catch { /* default */ }
  return "metro";
}
function apply(look: Look) {
  if (typeof document === "undefined") return;
  document.documentElement.dataset.fleetLook = look;
  delete document.documentElement.dataset.fleetMap;
}

export const useFleetLook = create<{ look: Look; setLook: (l: Look) => void }>(set => {
  const look = load();
  apply(look);
  return {
    look,
    setLook: l => { try { localStorage.setItem(KEY, l); } catch { /* not kept */ } apply(l); set({ look: l }); },
  };
});

/** How Fleet's island draws the fleet while it is being chosen: Rings (the fleet as one ring, two lines) or Live
 *  activity (an app tile, status badges, the plan as a ring). Kept on this machine. */
export type IslandStyle = "rings" | "live";
export const ISLAND_STYLES: { id: IslandStyle; label: string }[] = [{ id: "rings", label: "Rings" }, { id: "live", label: "Live activity" }];
const ISLAND_KEY = "fleet:island:v1";
export const useIslandStyle = create<{ style: IslandStyle; setStyle: (s: IslandStyle) => void }>(set => {
  let style: IslandStyle = "rings";
  try { const v = localStorage.getItem(ISLAND_KEY); if (v === "rings" || v === "live") style = v; } catch { /* default */ }
  return { style, setStyle: s => { try { localStorage.setItem(ISLAND_KEY, s); } catch { /* not kept */ } set({ style: s }); } };
});
