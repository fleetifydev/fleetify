import { useState, useCallback, useEffect, useRef, lazy, Suspense } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { AppShell } from "@/components/layout/app-shell";
import { SplashScreen } from "@/components/onboarding/splash-screen";
import { WelcomeScreen } from "@/components/onboarding/welcome-screen";
import { DashboardSyncNotice } from "@/components/onboarding/dashboard-sync-notice";
import { OnboardingBackdrop } from "@/components/onboarding/onboarding-backdrop";
import { EntryLockup } from "@/components/onboarding/entry-lockup";
import { UpdateBannerSlotContext, UpdateReadyBanner } from "@/components/layout/update-ready-banner";
import { useAppStore } from "@/stores/app-store";
import { usePluginStore } from "@/stores/plugin-store";
import { useUpdateStore } from "@/stores/update-store";
import { useRemoteStore } from "@/stores/remote-store";
import { RemotePromptDialog } from "@/components/remote/remote-prompt-dialog";
import { WaitingNotice } from "@/components/layout/waiting-notice";
import { clearToken, type AuthUser } from "@/lib/api";
import { readCachedUser } from "@/lib/cached-user";
import { handleAuthEvent } from "@/lib/auth-events";
import { identifyUser, initPostHog, pageview } from "@/lib/posthog";
import { startProductEvents } from "@/lib/product-events";
import { isIntroComplete } from "@/lib/onboarding-gate";
import { showsLogoGallery } from "@/lib/dev-gallery";
import { loadServerFeatures } from "@/lib/features/server-features";
import { loadPersonas } from "@/lib/features/personas";
import { preloadModelLists } from "@/lib/startup-models";
import { installSmoothWheel } from "@/lib/smooth-wheel";

/** The longest the splash waits at start for the sign-in state before it
 *  moves on to the sign-in screen anyway, ms. */
const STARTUP_AUTH_CAP_MS = 10_000;

// Heavy routes that are rarely the first surface a user sees — pulled
// out of the initial bundle so cold-start ships fewer KB of JS and the
// chat surface paints sooner. Each chunk is fetched only when the user
// actually navigates to it.
//
//   • SettingsPage   — ~1.3k LOC + lucide-react/icons + MCP plumbing.
//                      Returning users may go an entire session without
//                      opening it.
//   • OnboardingChat — ~2.2k LOC + react-markdown + remark-gfm. Only
//                      ever rendered for new sign-ups or users who
//                      haven't completed setup yet. Returning users on
//                      the main screen never pay for it.
//   • CommandPalette — ~750 LOC + lucide icons. Gated behind ⌘K; the
//                      vast majority of cold-starts never open it, so
//                      keep the module out of the entry chunk and only
//                      fetch when it's first toggled open.
//   • LogoGallery    — dev-only surface behind the #logos hash. Should
//                      NEVER be part of a production cold start.
const SettingsPage = lazy(() =>
  import("@/components/settings-page").then(m => ({ default: m.SettingsPage })),
);
// LibraryPage — full-viewport "what's installed" route, mounted under
// the same hide-the-shell pattern Settings uses. Lazy-imported because
// the page hangs off plugin-store + lucide-react and most cold starts
// never open it.
const LibraryPage = lazy(() =>
  import("@/components/library-page").then(m => ({ default: m.LibraryPage })),
);
const OnboardingChat = lazy(() =>
  import("@/components/onboarding/onboarding-chat").then(m => ({ default: m.OnboardingChat })),
);
const CommandPalette = lazy(() =>
  import("@/components/command-palette").then(m => ({ default: m.CommandPalette })),
);
const LogoGallery = lazy(() =>
  import("@/components/brand/logo-gallery").then(m => ({ default: m.LogoGallery })),
);

const queryClient = new QueryClient({
  defaultOptions: { queries: { refetchOnWindowFocus: false, retry: 1 } },
});

// Resolve whether the one-time onboarding intro has already been completed
// on THIS device. The authoritative signal is the durable, device-scoped
// backend config (`fleet.config.json::onboardingComplete`), which survives
// sign-out/sign-in, app restarts, and run-mode/port changes. The legacy
// `fleet:setup-done` localStorage marker is origin-scoped (keyed by port),
// so it's honoured only as a migration path — and when it's the sole signal
// we promote it into the durable config so the gate stays correct from then
// on. Reads/writes are best-effort: a slow/absent IPC bridge must never
// strand the user, so failures fall through to "not complete".
async function resolveIntroComplete(): Promise<boolean> {
  const legacySetupDone = localStorage.getItem("fleet:setup-done") === "1";
  let cfg: FleetConfig | null;
  try {
    cfg = (await window.electronAPI?.getConfig?.()) ?? null;
  } catch {
    cfg = null;
  }
  const onboardingComplete = cfg?.onboardingComplete === true;
  const complete = isIntroComplete({ onboardingComplete, legacySetupDone });
  if (complete && !onboardingComplete) {
    // Migration backfill — config_set is a full replace, so spread the
    // existing config to avoid wiping routing/providers/telemetry/etc.
    try {
      const base: FleetConfig = cfg ?? { onboardingComplete: false, apiKeys: {} };
      await window.electronAPI?.setConfig?.({ ...base, onboardingComplete: true });
    } catch {
      /* best-effort */
    }
  }
  return complete;
}

type Screen = "splash" | "welcome" | "onboarding-chat" | "main";

// Window dimensions per screen mode. Onboarding screens fit the
// welcome/setup content snugly. The chat-style onboarding wants
// vertical breathing room for the conversation. Main expands to a
// full editor canvas.
const ONBOARDING_SIZE = { w: 760, h: 740 };
// The same size as the welcome screen, so signing in moves straight on to
// the chat without the window jumping (the chat scrolls in any height).
const ONBOARDING_CHAT_SIZE = ONBOARDING_SIZE;
const MAIN_SIZE = { w: 1500, h: 960 };

/** Whether the system asks for reduced motion. The global reset in
 *  globals.css then cancels every animation, the backdrop's exit fade
 *  included, so that fade would never end (and never fire animationend). */
function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
}

export function App() {
  const [screen, setScreen] = useState<Screen>("splash");
  // True while the start holds the splash: from the first frame until the
  // start knows whether the user is signed in (getState), and then for the
  // model lists (preloadModelLists) if it goes on to the main shell. The
  // splash neither fades out nor moves on to the sign-in screen meanwhile,
  // so a signed-in user never sees it on a slow start.
  const [splashHeld, setSplashHeld] = useState(() => Boolean(window.fleetify));
  // Bumped by every sign-out and sign-in, so a start or a sign-in still
  // loading the model lists when one comes doesn't go on to the main shell
  // afterwards, and a start-up answer that comes after one is ignored.
  const authGeneration = useRef(0);
  // Entering the main shell, the onboarding backdrop fades out over it
  // instead of vanishing, and goes away when its fade ends. Under reduced
  // motion it goes at once: no fade would run to end it. Set while
  // rendering when the screen changes (no effect, no extra paint).
  const [prevScreen, setPrevScreen] = useState<Screen>(screen);
  const [backdropExiting, setBackdropExiting] = useState(false);
  if (screen !== prevScreen) {
    setPrevScreen(screen);
    setBackdropExiting(screen === "main" && prevScreen !== "main" && !prefersReducedMotion());
  }
  const [introReveal, setIntroReveal] = useState(false);
  // The way into the app at the end of onboarding, carried by the lockup.
  const [entering, setEntering] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<string>("General");
  const [libraryOpen, setLibraryOpen] = useState(false);
  const [cmdPalette, setCmdPalette] = useState(false);
  // Sticky once-opened flag — gates the CommandPalette lazy chunk fetch.
  // First ⌘K downloads and mounts the palette; from then on the open
  // prop alone drives visibility so toggling stays instant.
  const [cmdPaletteEverOpened, setCmdPaletteEverOpened] = useState(false);
  useEffect(() => { if (cmdPalette) setCmdPaletteEverOpened(true); }, [cmdPalette]);
  // Every scrollable area glides on the wheel like the chat does (lib/smooth-wheel.ts).
  useEffect(() => installSmoothWheel(), []);

  // Track screen transitions as $pageview. Fleetify is a state-machine
  // app with no router, so autocapture can't synthesise these on its
  // own — manual emit keeps PostHog's Persons + funnel timelines
  // coherent across splash → welcome → setup → onboarding-chat → main.
  useEffect(() => {
    pageview(`/${screen}`, screen);
  }, [screen]);

  // ── In-app updates ──
  // Follow the shell's updater status once, here, outside the screen gates:
  // the shell checks for updates whether anyone is signed in or not, and a
  // release that breaks sign-in must still be able to update. The one update
  // banner (rendered below) shows on every screen after the splash. While the
  // main shell shows, the banner goes in the place the shell gives it under
  // its title bar (UpdateBannerSlot hands it over through the context).
  useEffect(() => useUpdateStore.getState().init(), []);

  // What the backend offers (optional features, the ready-made agent roles),
  // asked once the main shell is up: its routes need the signed-in session.
  useEffect(() => {
    if (screen !== "main") return;
    void loadServerFeatures();
    void loadPersonas();
  }, [screen]);
  const [shellBannerSlot, setShellBannerSlot] = useState<HTMLElement | null>(null);

  // Auto-update sweep, once per launch, the first time we reach the
  // authenticated shell (`screen === "main"`). The sweep talks to the
  // installs + catalog endpoints, which are only meaningful post-auth —
  // firing it earlier (splash/welcome) would hit them before sign-in and
  // no-op or 401. Gating on "main" + a ref guard means it runs exactly
  // once even if the user logs out and back in within the same session.
  // `usePluginStore.getState()` (not a hook subscription) keeps this off
  // the store's selector graph so it never re-subscribes / re-fires.
  const launchSweepDone = useRef(false);
  useEffect(() => {
    if (screen !== "main" || launchSweepDone.current) return;
    launchSweepDone.current = true;
    void (async () => {
      const store = usePluginStore.getState();
      await Promise.all([store.refreshInstalls(), store.refreshCatalog({ refresh: true })]);
      void usePluginStore.getState().autoUpdateSweep();
    })();
  }, [screen]);

  // Saved servers: their live states and ssh's sign-in questions, once the
  // authenticated shell shows (the list and the socket are the signed-in
  // user's). `init` opens one socket however often it runs; each run tries
  // a failed import of the old Remote tab's hosts again. Signing out stops
  // it (both sign-out paths below).
  useEffect(() => {
    if (screen === "main") useRemoteStore.getState().init();
  }, [screen]);

  // Size the window to match the active screen mode. Onboarding screens
  // share one small size; entering main grows + recenters once. The splash
  // leaves the window as it opened: the shell opens it at the last screen's
  // size, so a launch straight into main doesn't shrink for the splash and
  // grow again.
  const lastWindowSize = useRef<string | null>(null);
  useEffect(() => {
    if (screen === "splash") return;
    const target =
      screen === "main"
        ? MAIN_SIZE
        : screen === "onboarding-chat"
          ? ONBOARDING_CHAT_SIZE
          : ONBOARDING_SIZE;
    // Always recenter on a screen change: each mode has its own size
    // (760×820 vs 1500×960 etc.) and without recentering, shrinking
    // from the larger main canvas to the onboarding panel leaves the
    // smaller window anchored to the previous top-left — the user
    // sees it pinned to the side of where main used to sit.
    // Same size as the screen before (welcome → chat): leave the window
    // where it is, so it doesn't jump back to the middle if it was moved.
    const key = `${target.w}x${target.h}`;
    if (lastWindowSize.current === key) return;
    lastWindowSize.current = key;
    window.electronAPI?.setWindowSize(target.w, target.h, { center: true, animate: true });
  }, [screen]);

  // System-theme-aware OS taskbar icon. Light system ⇒ light taskbar ⇒
  // dark logo (so it stays visible). Dark system ⇒ light logo.
  useEffect(() => {
    const setTaskbar = window.electronAPI?.setTaskbarIcon;
    if (!setTaskbar) return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      void setTaskbar(mq.matches ? "light" : "dark");
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, []);

  // Signing in moves on from the welcome screen by letting it go out of
  // focus where it stands first (WelcomeScreen `leaving`), then the next
  // screen comes into focus: one continuous change, no cut. A sign-out
  // calls it off (the listeners below).
  const [leavingTo, setLeavingTo] = useState<Screen | null>(null);
  const leaveWelcome = useCallback((next: Screen) => {
    if (prefersReducedMotion()) setScreen(next);
    else setLeavingTo(next);
  }, []);

// Verify token on startup before deciding which screen to show
  useEffect(() => {
    // no shell bridge: nothing to wait for, and the splash was never held
    if (!window.fleetify) return;

    // The sign-in state can take a while (a token refresh and the user's
    // details over the network); past STARTUP_AUTH_CAP_MS the splash lets go
    // and moves on to the sign-in screen, and the start still goes on to the
    // main shell from there if the answer says signed in. The cap runs until
    // the start knows where to go, the onboarding state included (`enter`).
    let decided = false;
    const authCap = setTimeout(() => { if (!decided) setSplashHeld(false); }, STARTUP_AUTH_CAP_MS);
    const decide = () => { decided = true; clearTimeout(authCap); };

    // Product analytics: hand the wrapper the backend's device id and the
    // live opt-in. posthog-js starts only when that is on (off by default);
    // otherwise it isn't loaded until the user opts in.
    void window.electronAPI?.telemetryGetConfig?.()
      .then((cfg) => initPostHog({
        distinctId: cfg.distinct_id,
        enabled: cfg.posthog_enabled,
      }))
      .catch((err) => {
        // Don't tip over the renderer if the IPC bridge is slow / down —
        // PostHog stays uninitialised and all `capture(…)` calls no-op.
        console.warn("[posthog] bootstrap failed:", err);
      });
    // Navigation events; like every capture, sent only once posthog-js runs.
    startProductEvents();

    // Into the main shell once every provider's model list is loaded, so the
    // model picker is right the first time it opens; the splash stays up
    // meanwhile, for at most STARTUP_MODELS_TIMEOUT_MS (lib/startup-models.ts).
    // Onboarding loads the lists it shows itself.
    // The generation the start began in: a sign-in or sign-out after it (the
    // sign-in screen shows once the cap has let the splash go) makes the
    // start's answer out of date, wherever it is by then.
    const startGeneration = authGeneration.current;
    const enter = async (introComplete: boolean) => {
      decide();
      try {
        // superseded during the intro check: no model lists to wait for
        if (introComplete && startGeneration === authGeneration.current) await preloadModelLists();
      } finally {
        setSplashHeld(false);
      }
      // Signed in or out meanwhile: stay where that sent the app.
      if (startGeneration !== authGeneration.current) return;
      setScreen(introComplete ? "main" : "onboarding-chat");
    };

    window.fleetify.getState().then(async (state) => {
      // A sign-in or sign-out came first: this answer is out of date.
      if (startGeneration !== authGeneration.current) return;
      // FLEETIFY_NOAUTH=1: shell stubs a "John Doe" identity and tags
      // the payload with `noAuth: true`. Treat the welcome/sign-in
      // step as already complete so the user lands on onboarding-chat
      // (or main, if setup-done) without seeing the Fleetify CTA.
      if (state.noAuth && state.signedIn && state.user) {
        localStorage.setItem("fleet:onboarded", "1");
      }
      const onboarded = localStorage.getItem("fleet:onboarded") === "1";
      if (!onboarded) { setSplashHeld(false); return; }

      if (state.signedIn && state.user) {
        const u = state.user;
        const user: AuthUser = {
          id: u.sub ?? u.id ?? "",
          name: u.name ?? u.email?.split("@")[0] ?? "",
          email: u.email ?? "",
        };
        localStorage.setItem("fleet:user", JSON.stringify(user));
        setAuthedUser(user);
        // Product analytics: link this launch to the account too, with the id
        // only. Sends nothing while product analytics is off; the id is used
        // if the user opts in later in this session.
        identifyUser(user.id);
        // Returning users who haven't completed the intro yet land in the
        // chat-style onboarding once; everyone who already finished it (on
        // any port / run mode) goes straight to main.
        await enter(await resolveIntroComplete());
      } else if (state.transient) {
        // The shell couldn't reach the sign-in server (offline at launch,
        // server down) and kept the saved sign-in. Carry on as the last
        // signed-in user; requests pick up a fresh token once it's back.
        const cached = readCachedUser(localStorage.getItem("fleet:user"));
        if (cached) {
          setAuthedUser(cached);
          await enter(await resolveIntroComplete());
        } else {
          setSplashHeld(false);
        }
      } else {
        clearToken();
        localStorage.removeItem("fleet:onboarded");
        setSplashHeld(false);
      }
    }).catch((err) => {
      // IPC channel down at cold-start (preload not yet wired, main
      // process slow to spawn). Don't strand the user on splash —
      // route to the auth screen so they can retry sign-in manually.
      console.error("[auth] getState() failed:", err);
      decide();
      setSplashHeld(false);
    });

    const off = window.fleetify.onAuthEvent((event) =>
      handleAuthEvent(event, {
        onSignedOut: () => {
          authGeneration.current += 1;
          clearToken();
          useRemoteStore.getState().stop();
          setAuthedUser(null);
          // a sign-in the welcome screen was still leaving for has ended too
          setLeavingTo(null);
          setScreen("welcome");
        },
      }),
    );
    return () => { clearTimeout(authCap); off(); };
  }, []);

  // The welcome screen takes over the splash's lockup only when it comes straight after the splash; after
  // a sign-out it fades in as one.
  const [welcomeIntro, setWelcomeIntro] = useState(false);
  // The chat's code, fetched while the welcome screen shows, so the chat is
  // drawn the moment sign-in finishes: straight, not through Suspense, which
  // holds back what it reveals by a few hundred ms and would leave a gap
  // between the welcome screen going and the chat coming.
  const [chatModule, setChatModule] = useState<typeof import("@/components/onboarding/onboarding-chat") | null>(null);
  useEffect(() => {
    if (screen !== "welcome" || chatModule) return;
    let alive = true;
    void import("@/components/onboarding/onboarding-chat").then((m) => { if (alive) setChatModule(m); });
    return () => { alive = false; };
  }, [screen, chatModule]);
  const handleSplashDone = useCallback(() => { setWelcomeIntro(true); setScreen("welcome"); }, []);

  const [authedUser, setAuthedUser] = useState<AuthUser | null>(null);

  const handleAuth = useCallback(async (user: AuthUser, _token: string, isNew: boolean) => {
    setWelcomeIntro(false);
    authGeneration.current += 1;
    const generation = authGeneration.current;
    localStorage.setItem("fleet:onboarded", "1");
    localStorage.setItem("fleet:user", JSON.stringify(user));
    setAuthedUser(user);
    // Product analytics: link the device's events to the account, with the
    // user id only. Sends nothing while product analytics is off; the id is
    // used if the user opts in later in this session.
    identifyUser(user.id);

    // Read the durable config once. We persist the display name with a
    // read-merge-write (config_set is a full replace), and crucially we do
    // NOT mark onboardingComplete on sign-in — that flag means "the user
    // finished the intro" and is set only in handleOnboardingDone.
    let cfg: FleetConfig | null;
    try {
      cfg = (await window.electronAPI?.getConfig?.()) ?? null;
    } catch {
      cfg = null;
    }
    const base: FleetConfig = cfg ?? { onboardingComplete: false, apiKeys: {} };

    if (isNew) {
      // Fresh registration: force the intro exactly once — clear both the
      // legacy marker and the durable flag.
      localStorage.removeItem("fleet:setup-done");
      try {
        await window.electronAPI?.setConfig?.({ ...base, userName: user.name, onboardingComplete: false });
      } catch {
        /* best-effort */
      }
      if (generation !== authGeneration.current) return;
      leaveWelcome("onboarding-chat");
      return;
    }

    // Returning users skip straight to main once they've completed the intro
    // on any device/port. Persist the name AND backfill the durable flag from
    // the legacy localStorage marker in a single write.
    const complete = isIntroComplete({
      onboardingComplete: cfg?.onboardingComplete === true,
      legacySetupDone: localStorage.getItem("fleet:setup-done") === "1",
    });
    try {
      await window.electronAPI?.setConfig?.({ ...base, userName: user.name, onboardingComplete: complete });
    } catch {
      /* best-effort */
    }
    // The model lists first, as at a signed-in start (see `enter` above).
    // WelcomeScreen keeps its button busy until this returns.
    if (complete) await preloadModelLists();
    if (generation !== authGeneration.current) return;
    leaveWelcome(complete ? "main" : "onboarding-chat");
  }, [leaveWelcome]);

  /** The chat has gone: into the main shell. */
  const leaveChat = useCallback(() => {
    setLeavingTo(null);
    setIntroReveal(true);
    setScreen("main");
  }, []);

  const handleOnboardingDone = useCallback(() => {
    // Legacy origin-scoped marker — kept for back-compat with any reader.
    localStorage.setItem("fleet:setup-done", "1");
    // Authoritative, device-scoped completion flag. This is what makes the
    // intro a true one-time-per-device event across sign-out/sign-in, app
    // restarts and run-mode/port changes. Read-merge-write because
    // config_set replaces the whole file.
    void (async () => {
      try {
        const cfg = (await window.electronAPI?.getConfig?.()) ?? null;
        const base: FleetConfig = cfg ?? { onboardingComplete: false, apiKeys: {} };
        await window.electronAPI?.setConfig?.({ ...base, onboardingComplete: true });
      } catch {
        /* best-effort */
      }
    })();
    // The chat goes out of view first (OnboardingChat `leaving`), then the
    // window opens into the main shell (setWindowSize animates on macOS).
    if (prefersReducedMotion()) {
      setIntroReveal(true);
      setScreen("main");
    } else {
      // Fleetify's lockup carries the way in (EntryLockup).
      setEntering(true);
      setLeavingTo("main");
    }
  }, []);

  const beginDraft = useAppStore(s => s.beginDraft);
  const handleCmdAction = useCallback((action: string) => {
    if (action === "open") { setCmdPalette(true); return; }
    setCmdPalette(false);
    if (action === "settings") setSettingsOpen(true);
    else if (action === "new-agent") void beginDraft();
  }, [beginDraft]);

  // Global settings listener — supports optional tab via CustomEvent detail
  useEffect(() => {
    const handler = (e: Event) => {
      const tab = (e as CustomEvent<{ tab?: string }>).detail?.tab;
      if (tab) setSettingsTab(tab);
      else setSettingsTab("General");
      setSettingsOpen(true);
    };
    window.addEventListener("fleet:open-settings", handler);
    return () => window.removeEventListener("fleet:open-settings", handler);
  }, []);

  // Library listener — sibling of the settings listener. Sidebar's
  // "Library" row dispatches ``fleet:open-library`` and any caller
  // (command palette, keyboard shortcut later) can use the same event
  // without needing a prop drilled down to the sidebar.
  useEffect(() => {
    const handler = () => setLibraryOpen(true);
    window.addEventListener("fleet:open-library", handler);
    return () => window.removeEventListener("fleet:open-library", handler);
  }, []);

  // Logout listener
  useEffect(() => {
    const handler = async () => {
      // No-auth dev mode keeps the "Sign out" button visible but inert —
      // there's nothing to sign out of and the welcome screen would just
      // bounce back to onboarding-chat anyway.
      try {
        const state = await window.fleetify?.getState();
        if (state?.noAuth) return;
      } catch { /* fall through to normal logout on IPC failure */ }
      authGeneration.current += 1;
      try { await window.fleetify?.signOut(); } catch { /* best-effort */ }
      clearToken();
      // The remote socket is the signed-out user's: the next one gets a new one.
      useRemoteStore.getState().stop();
      setAuthedUser(null);
      setLeavingTo(null);
      setSettingsOpen(false);
      setScreen("welcome");
    };
    window.addEventListener("fleet:logout", handler);
    return () => window.removeEventListener("fleet:logout", handler);
  }, []);

  // Command palette event bus — allows useCommandPalette() hook to work from
  // any depth without prop drilling.
  useEffect(() => {
    const handler = (e: Event) => {
      const action = (e as CustomEvent<{ action: string }>).detail?.action;
      if (action === "open")   setCmdPalette(true);
      else if (action === "close")  setCmdPalette(false);
      else if (action === "toggle") setCmdPalette(v => !v);
    };
    window.addEventListener("fleet:cmd-palette", handler);
    return () => window.removeEventListener("fleet:cmd-palette", handler);
  }, []);


  // Dev-only logo gallery — navigate to <app>/#logos to compare every
  // brand-mark candidate side-by-side at four sizes against light + dark
  // surfaces. Dev builds only (showsLogoGallery): a release build never
  // shows it, whatever the hash says.
  // Re-checks on hashchange so the gallery toggles without a refresh.
  const [showLogos, setShowLogos] = useState(
    typeof window !== "undefined" && showsLogoGallery(window.location.hash),
  );
  useEffect(() => {
    const onHash = () => setShowLogos(showsLogoGallery(window.location.hash));
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);
  if (showLogos) {
    return (
      <QueryClientProvider client={queryClient}>
        <Suspense fallback={<div style={{ position: "fixed", inset: 0, background: "var(--background)" }} />}>
          <LogoGallery />
        </Suspense>
      </QueryClientProvider>
    );
  }

  return (
    <QueryClientProvider client={queryClient}>
      {/* Settings and Library are full-viewport ROUTES — when either
          is open it replaces the main shell entirely. AppShell stays
          mounted underneath via `display: none` so per-session
          WebSocket / poll state isn't torn down every time the user
          dips into one of these surfaces. */}
      {screen === "main" && (
        <div style={{ display: (settingsOpen || libraryOpen) ? "none" : "contents" }}>
          <UpdateBannerSlotContext.Provider value={setShellBannerSlot}>
            <AppShell introReveal={introReveal} />
          </UpdateBannerSlotContext.Provider>
        </div>
      )}
      {screen === "main" && settingsOpen && (
        // Suspense fallback is a transparent placeholder — the page
        // background is already painted underneath, so we just need to
        // hold the layout for the ~50ms it takes to fetch the chunk.
        <Suspense fallback={<div style={{ position: "fixed", inset: 0, background: "var(--background)" }} />}>
          <SettingsPage
            initialTab={settingsTab}
            onClose={() => setSettingsOpen(false)}
          />
        </Suspense>
      )}
      {screen === "main" && libraryOpen && !settingsOpen && (
        // Settings takes precedence when both are open — the user
        // explicitly navigated there last and we don't want to stack
        // two full-viewport routes on top of each other.
        <Suspense fallback={<div style={{ position: "fixed", inset: 0, background: "var(--background)" }} />}>
          <LibraryPage onClose={() => setLibraryOpen(false)} />
        </Suspense>
      )}

      {/* The one update banner: on every screen after the splash, signed in
          or not. In the main shell's place for it while the shell shows;
          otherwise floating across the top of the window. */}
      {screen !== "splash" && (
        <UpdateReadyBanner
          slot={screen === "main" && !settingsOpen && !libraryOpen ? shellBannerSlot : null}
        />
      )}

      {/* The screens before the main shell share one moving backdrop,
          mounted once so its motion carries on from screen to screen. On
          the way into the main shell the same element stays, lifted over
          the shell, and fades out there (onboarding-stage--exit). */}
      {(screen !== "main" || backdropExiting) && (
        <div
          className={screen === "main" ? "onboarding-stage onboarding-stage--exit" : "onboarding-stage"}
          onAnimationEnd={(e) => {
            if (e.animationName === "onboarding-stage-out") setBackdropExiting(false);
          }}
        >
          <OnboardingBackdrop />
          {screen === "splash"          && <SplashScreen onDone={handleSplashDone} hold={splashHeld} />}
          {screen === "welcome"         && (
            <WelcomeScreen
              onAuth={handleAuth}
              intro={welcomeIntro}
              leaving={leavingTo !== null}
              onLeft={() => {
                if (leavingTo) setScreen(leavingTo);
                setLeavingTo(null);
              }}
            />
          )}
          {/* The chat mounts as the welcome screen starts to go, under it, so
              one comes into focus while the other goes out of it. */}
          {(screen === "onboarding-chat" || leavingTo === "onboarding-chat") && chatModule && (
            <chatModule.OnboardingChat
              user={authedUser}
              onDone={handleOnboardingDone}
              leaving={screen === "onboarding-chat" && leavingTo === "main"}
              onLeft={leaveChat}
            />
          )}
          {(screen === "onboarding-chat" || leavingTo === "onboarding-chat") && !chatModule && (
            // nothing of its own while the chat's code arrives: the backdrop shows through
            <Suspense fallback={null}>
              <OnboardingChat
                user={authedUser}
                onDone={handleOnboardingDone}
                leaving={screen === "onboarding-chat" && leavingTo === "main"}
                onLeft={leaveChat}
              />
            </Suspense>
          )}
        </div>
      )}

      {entering && <EntryLockup main={screen === "main"} onDone={() => setEntering(false)} />}

      {/* The dashboard sync question for an install that finished
          onboarding before onboarding asked it: the main screen is past
          the intro, and the notice asks only while no choice is saved.
          Mounted for the whole session, so an answer isn't asked again
          after signing in again. */}
      <DashboardSyncNotice signedIn={authedUser !== null} introComplete={screen === "main"} />

      {/* ssh's questions while it connects to a server (trust a host key, a
          password): over the shell, Settings and Library alike. */}
      {screen === "main" && <RemotePromptDialog />}

      {/* Sessions waiting for approval that no view shows: "Open" brings the
          shell back from Settings or Library and shows the session. */}
      {screen === "main" && (
        <WaitingNotice
          onOpen={() => {
            setSettingsOpen(false);
            setLibraryOpen(false);
          }}
        />
      )}

      {/* Only mount the palette once it has actually been opened.
          Without this guard the lazy import would resolve immediately
          on first render (since <CommandPalette /> would mount with
          open=false), defeating the chunk split. After the first open
          we keep it mounted so the open/close toggle stays instant. */}
      {cmdPaletteEverOpened && (
        <Suspense fallback={null}>
          <CommandPalette open={cmdPalette} onClose={() => setCmdPalette(false)} onAction={handleCmdAction} />
        </Suspense>
      )}
    </QueryClientProvider>
  );
}
