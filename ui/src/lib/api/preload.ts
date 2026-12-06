/**
 * The bridge the Tauri shell's preload script puts on `window.fleetify`
 * (sign-in, tokens, feedback, editors, updater), and the updater status it
 * reports. Types only: the shell implements it (src-tauri/src/preload.js).
 */

/** Where the in-app updater is, as the shell sends it: `UpdateStatus` in
 *  src-tauri/src/shell/updater.rs. `total` is null when the server gives no
 *  size. */
export type UpdateStatus =
  | { state: "disabled" }
  | { state: "idle" }
  | { state: "checking" }
  | { state: "upToDate" }
  | { state: "downloading"; version: string; downloaded: number; total: number | null }
  | { state: "ready"; version: string }
  | { state: "installing"; version: string }
  | { state: "failed"; message: string };

// ── window.fleetify (provided by the Tauri preload) ───────────
declare global {
  interface Window {
    fleetify?: {
      signIn:         () => Promise<{ ok: boolean; user?: any; expiresAt?: number; error?: string; kind?: string }>;
      signOut:        () => Promise<{ ok: boolean }>;
      userinfo:       () => Promise<any>;
      getAccessToken: (opts?: { force?: boolean }) => Promise<{ token: string; expiresAt: number } | null>;
      /** `transient`: the sign-in server was unreachable; the saved sign-in was kept. */
      getState:       () => Promise<{ signedIn: boolean; user?: any; noAuth?: boolean; transient?: boolean }>;
      /** This run's backend API token (the shell's `backend_api_token` command). */
      getApiToken:    () => Promise<string>;
      // Renderer → main bridge for the sidebar's "Give Feedback" modal.
      // The token is attached in main so the renderer never has to
      // touch it; the response is the {ok, data?, error?} envelope the
      // ipcMain handler wraps around the dashboard's reply.
      sendFeedback:   (body: {
        comment: string;
        email?: string | null;
        attachments?: Array<{ name: string; mime: string; data_url: string }>;
      }) => Promise<
        | { ok: true; data?: unknown }
        // Failure shape mirrors the dashboard Worker's envelope, flattened
        // by main:
        //   error     — user-facing message (rendered in the red banner)
        //   code      — stable server-side code (VALIDATION, UNAUTHORIZED, …)
        //   status    — HTTP status; -1 for pre-flight failures (no token, no bridge)
        //   requestId — for support / log correlation
        | { ok: false; error: string; code?: string; status?: number; requestId?: string }
      >;
      onAuthEvent:    (cb: (event: { kind: string; [k: string]: any }) => void) => () => void;
      /** List code editors installed on PATH (VS Code / Cursor / Visual Studio / …). */
      detectEditors(): Promise<{ editors: { id: string; label: string }[] }>;
      /** Launch a project directory in the chosen editor (id from detectEditors). */
      openInEditor(editorId: string, path: string): Promise<{ ok: boolean; error?: string }>;
      /** The updater's current status (`updater_status`). */
      updaterStatus:   () => Promise<UpdateStatus>;
      /** Checks for an update now (`updater_check`), and answers with the
       *  status the check ends on. */
      updaterCheck:    () => Promise<UpdateStatus>;
      /** The light colour (`#rrggbb`) for the onboarding backdrop, from the
       *  desktop picture (macOS); null where it can't be read. */
      wallpaperTint?:  () => Promise<string | null>;
      /** Every change of that colour, as the user picks another desktop
       *  picture. Returns the unsubscribe. */
      onWallpaperTint?: (cb: (tint: string | null) => void) => () => void;
      /** Installs the update that has downloaded and restarts into it
       *  (`updater_restart`). Rejects with the shell's message when no update
       *  is ready or the install fails. A failed install usually leaves the
       *  update ready; if the install task itself dies, the status is failed
       *  and the update is gone. */
      updaterRestart:  () => Promise<void>;
      /** Every status change (`fleet:updater-status`). Returns the unsubscribe. */
      onUpdaterStatus: (cb: (status: UpdateStatus) => void) => () => void;
    };
  }
}
