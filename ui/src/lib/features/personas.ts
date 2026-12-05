/**
 * The ready-made agent roles (personas) the backend offers
 * (`GET /api/personas`): name, icon, short descriptions and the model a role
 * starts on. No prompt text: a role that has one names a backend template
 * (`agent_template`), and the backend applies its prompt when the session is
 * created. Fetched once after sign-in (`loadPersonas`, called from App);
 * the new-agent dialog and the routine form read the list from here. A
 * backend without personas answers an empty list.
 */
import { create } from "zustand";
import { apiFetch } from "@/lib/api/client";

export interface PersonaCard {
  id: string;
  icon: string;
  name: string;
  description: string;
  /** The shorter line the routine form shows. */
  brief: string;
  provider: string;
  model: string;
  /** The permission mode the role needs to work, if any. */
  permission_mode?: string;
  /** The backend template sent as the session's `agent_template`. */
  agent_template?: string;
}

interface PersonasState {
  personas: PersonaCard[];
  loaded: boolean;
}

export const usePersonasStore = create<PersonasState>(() => ({
  personas: [],
  loaded: false,
}));

function isPersonaCard(v: unknown): v is PersonaCard {
  const c = v as Partial<PersonaCard> | null;
  return !!c && typeof c.id === "string" && typeof c.name === "string";
}

let inFlight: Promise<void> | null = null;

/** Fetch the list once. A failed request leaves it empty and lets the next
 *  call try again. */
export function loadPersonas(): Promise<void> {
  if (usePersonasStore.getState().loaded) return Promise.resolve();
  if (inFlight) return inFlight;
  inFlight = (async () => {
    try {
      const res = await apiFetch("/api/personas");
      if (!res.ok) return;
      const data: unknown = await res.json();
      const personas = Array.isArray(data) ? data.filter(isPersonaCard) : [];
      usePersonasStore.setState({ personas, loaded: true });
    } catch {
      /* stays empty; the next call retries */
    } finally {
      inFlight = null;
    }
  })();
  return inFlight;
}

/** The roles, in the order the backend lists them. */
export function usePersonaCards(): PersonaCard[] {
  return usePersonasStore(s => s.personas);
}
