/**
 * GitHub among the plugins. The app's GitHub sign-in (the Fleetify OAuth
 * link or the gh CLI; the choice is kept in localStorage) is also what the
 * GitHub plugin's server uses, so the backend is told which one the user
 * chose. Once GitHub is connected, in onboarding or later, the GitHub plugin
 * is added, once: a user who removes it afterwards keeps it removed.
 */
import { apiFetch } from "./api";
import { listCatalog } from "./plugin-api";
import { usePluginStore } from "@/stores/plugin-store";

const KEY_METHOD = "fleet:github-auth-method";
const KEY_ADDED = "fleet:github-plugin-added";

function chosenMethod(): "oauth" | "cli" | null {
  try {
    const m = localStorage.getItem(KEY_METHOD);
    return m === "oauth" || m === "cli" ? m : null;
  } catch {
    return null;
  }
}

/** Tell the backend which GitHub sign-in the user chose (none: not connected). */
export async function syncGithubMethod(): Promise<void> {
  await apiFetch("/api/mcp/github", {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ method: chosenMethod() }),
  });
}

let adding: Promise<void> | null = null;

/** Add the GitHub plugin from the official marketplace the first time
 *  GitHub is connected. Retried on the next launch until it is added. */
export function ensureGithubPlugin(): Promise<void> {
  adding ??= addOnce().finally(() => {
    adding = null;
  });
  return adding;
}

async function addOnce(): Promise<void> {
  if (!chosenMethod()) return;
  try {
    if (localStorage.getItem(KEY_ADDED) === "1") return;
  } catch {
    return;
  }
  const markAdded = () => {
    try { localStorage.setItem(KEY_ADDED, "1"); } catch { /* private mode */ }
  };
  const store = usePluginStore.getState();
  await store.refreshInstalls();
  if (usePluginStore.getState().installs.some((i) => i.plugin_name === "github")) {
    markAdded();
    return;
  }
  const catalog = await listCatalog({ q: "github" });
  // Only the version that signs in with the app's GitHub sign-in: an older
  // catalog's GitHub plugin asks for a token the user would have to paste.
  const entry = catalog.find(
    (c) =>
      c.source_is_official &&
      c.manifest.name === "github" &&
      (c.manifest.requires_secrets ?? []).length === 0,
  );
  if (!entry) return;
  await store.install({
    source_id: entry.source_id,
    plugin_path: entry.path,
    scope: { scope_type: "user", scope_id: null },
    expected_version: entry.manifest.version,
    expected_declares: entry.manifest.declares,
  });
  markAdded();
}

/** After the GitHub sign-in changes (or at launch): tell the backend, then
 *  add the GitHub plugin if it's the first connection. Best-effort. */
export function githubConnected(): void {
  void syncGithubMethod()
    .catch(() => {})
    .then(() => ensureGithubPlugin())
    .catch(() => {});
}
