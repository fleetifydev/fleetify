/**
 * Product-analytics events about how Fleetify is used: where people go,
 * which models they pick, how they steer Fleet. Sent through the opted-in
 * PostHog stream (src/lib/posthog.ts), so nothing leaves the machine while
 * product analytics is off. Properties come from product-facts.ts: ids,
 * categories and counts, never text.
 *
 * docs/ANALYTICS.md lists every event and property.
 */
import { capture, pageview } from "@/lib/posthog";
import { sessionFacts } from "@/lib/product-facts";
import { isDisplayOnlySession } from "@/lib/session-backends";
import { useAppStore } from "@/stores/app-store";

type AppState = ReturnType<typeof useAppStore.getState>;

interface View {
  /** Changes when the user goes somewhere else. */
  key: string;
  path: string;
  sessionId: string | null;
}

/** Where in the main screen the user is. */
function viewOf(s: AppState): View {
  if (s.appMode === "studio") return { key: "studio", path: "/main/studio", sessionId: null };
  if (s.mainView !== "fleet") {
    return { key: s.mainView, path: `/main/${s.mainView}`, sessionId: null };
  }
  if (s.composer.open) return { key: "composer", path: "/main/new-session", sessionId: null };
  if (s.activeSessionId) {
    return { key: `session:${s.activeSessionId}`, path: "/main/session", sessionId: s.activeSessionId };
  }
  return { key: "fleet", path: "/main/fleet", sessionId: null };
}

let started = false;

/**
 * Follow navigation inside the main screen: a `$pageview` for each place
 * the user goes (Fleet, a session, the composer, Workflows, Marketplace,
 * Studio), and `session_opened` with the session's provider and model.
 * Call once; later calls do nothing.
 */
export function startProductEvents(): void {
  if (started) return;
  started = true;
  let last = viewOf(useAppStore.getState());
  useAppStore.subscribe((state) => {
    const view = viewOf(state);
    if (view.key === last.key) return;
    last = view;
    // A display-only session (another backend's) gets no event at all.
    if (isDisplayOnlySession(view.sessionId)) return;
    pageview(view.path, view.path.slice("/main/".length));
    if (view.sessionId) {
      const facts = sessionFacts(view.sessionId);
      const session = state.sessions.find((x) => x.id === view.sessionId);
      capture("session_opened", {
        surface: facts.surface,
        provider: facts.provider,
        model: facts.model,
        // Where the session came from: Fleetify itself, or a CLI run it mirrors.
        origin: session?.origin ?? "fleetify",
        open_elsewhere: session?.external_where ?? null,
      });
    }
  });
}

/** The user picked a model (or Auto) in the composer's model menu. */
export function trackModelSelected(
  sessionId: string | null | undefined,
  pick: {
    provider: string;
    model: string;
    previousProvider: string | null;
    previousModel: string | null;
  },
): void {
  if (isDisplayOnlySession(sessionId)) return;
  const facts = sessionFacts(sessionId);
  capture("model_selected", {
    surface: facts.surface,
    provider: pick.provider,
    model: pick.model,
    previous_provider: pick.previousProvider,
    previous_model: pick.previousModel,
    changed_provider: pick.previousProvider !== null && pick.previousProvider !== pick.provider,
  });
}
