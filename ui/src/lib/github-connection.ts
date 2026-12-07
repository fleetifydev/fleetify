/**
 * GitHub, the built-in plugin. Fleetify keeps the GitHub plugin installed
 * (it is added at launch whenever it's missing), and its server uses the
 * app's GitHub sign-in (the Fleetify OAuth link or the gh CLI; the choice is
 * kept in localStorage), so the backend is told which one the user chose.
 * Until GitHub is connected no agent session gets its server.
 */
import { apiFetch } from "./api";
import { listCatalog } from "./plugin-api";
import { installFor, usePluginStore } from "@/stores/plugin-store";

const KEY_METHOD = "fleet:github-auth-method";
const KEY_ENABLED = "fleet:settings:github-enabled";

/** The GitHub sign-in in use: none while GitHub is paused (its switch). */
function chosenMethod(): "oauth" | "cli" | null {
  try {
    if (localStorage.getItem(KEY_ENABLED) === "0") return null;
    const m = localStorage.getItem(KEY_METHOD);
    return m === "oauth" || m === "cli" ? m : null;
  } catch {
    return null;
  }
}

let syncing: Promise<void> = Promise.resolve();

/** Tell the backend which GitHub sign-in the user chose (none: not
 *  connected, or paused). One at a time, each reading the choice when it
 *  goes out, so an older one can't land after a newer one. */
export function syncGithubMethod(): Promise<void> {
  const send = () =>
    apiFetch("/api/mcp/github", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ method: chosenMethod() }),
    }).then(() => undefined);
  const run = syncing.then(send, send);
  syncing = run.catch(() => {});
  return run;
}

let adding: Promise<void> | null = null;
/** Why the last setup failed, kept here: the plugin page reloads (and its
 *  setup button remounts) whenever the install list refreshes. */
let setupError: string | null = null;

export function githubSetupError(): string | null {
  return setupError;
}

export function clearGithubSetupError(): void {
  setupError = null;
}

/** Install the GitHub plugin from the official catalog when it's missing.
 *  Rejects when it can't (offline, not in the catalog yet, another plugin
 *  named github in its place). */
export function ensureGithubPlugin(): Promise<void> {
  adding ??= addOnce()
    .then(
      () => {
        setupError = null;
      },
      (e: unknown) => {
        setupError = e instanceof Error ? e.message : String(e);
        throw e;
      },
    )
    .finally(() => {
      adding = null;
    });
  return adding;
}

async function addOnce(): Promise<void> {
  const store = usePluginStore.getState();
  await store.refreshInstalls();
  const catalog = await listCatalog({ q: "github" });
  // Usually one; two while a source row under the repository's old name
  // and one under the new name both exist.
  const official = catalog.filter((c) => c.source_is_official && c.manifest.name === "github");
  const entry = official[0];
  if (!entry) throw new Error("GitHub isn't in the official plugin catalog yet.");
  const installs = usePluginStore.getState().installs;
  // An official one, at any version: updates bring the rest.
  if (official.some((c) => installFor(installs, c))) return;
  // Another plugin by that name holds its place: say so instead of skipping.
  if (installs.some((i) => i.plugin_name === "github")) {
    throw new Error(
      "Another plugin named github is installed. Remove it in Plugins → Installed so Fleetify can set up GitHub.",
    );
  }
  // Only the version that signs in with the app's GitHub sign-in: an older
  // catalog's GitHub plugin asks for a token the user would have to paste.
  if ((entry.manifest.requires_secrets ?? []).length > 0) {
    throw new Error("GitHub isn't in the official plugin catalog yet.");
  }
  await store.install({
    source_id: entry.source_id,
    plugin_path: entry.path,
    scope: { scope_type: "user", scope_id: null },
    expected_version: entry.manifest.version,
    expected_declares: entry.manifest.declares,
  });
  // The install refreshes the list, but a failed refresh keeps the old one:
  // fail so the page offers Retry (which finds the install) instead of
  // waiting on a list that won't change.
  if (!official.some((c) => installFor(usePluginStore.getState().installs, c))) {
    throw new Error("GitHub was set up, but the plugin list couldn't be refreshed. Retry.");
  }
}

/** At launch and after the GitHub sign-in changes: tell the backend, and
 *  install the GitHub plugin if it's missing. Best-effort. */
export function githubConnected(): void {
  void syncGithubMethod()
    .catch(() => {})
    .then(() => ensureGithubPlugin())
    .catch(() => {});
}
