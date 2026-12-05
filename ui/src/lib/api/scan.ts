/** The provider scan onboarding and Settings run: which CLI agents and keys are installed and signed in, and the Python runtime check. */
import { API_BASE, apiFetch } from "./client";

// ── Providers ────────────────────────────────────────────────
/** One CLI agent's bucket in `/api/providers/scan` (cut from the agent scan). */
export interface CliScanBucket {
  installed: boolean;
  authenticated: boolean;
  path: string | null;
  /** How Fleetify signs it in; null when it needs no sign-in. */
  login_kind?: "browser" | "api_key" | "provider_key" | "command" | null;
  /** For `provider_key`: the providers a key can be added for. */
  key_providers?: { id: string; label: string }[];
  /** The agent's own sign-in command (shown for a `command` kind). */
  login_hint?: string;
}

export interface ProviderScan {
  claude_code:     CliScanBucket;
  codex_cli:       CliScanBucket;
  kimi_code:       CliScanBucket;
  antigravity_cli: CliScanBucket;
  /** Python interpreter + `google-antigravity` package + GEMINI_API_KEY
   *  state. Driving the SDK from Fleetify needs all three; this surface
   *  rolls them into the same `installed`/`authenticated` pair the other
   *  CLI agents report so the Settings → Agents card renders identically. */
  antigravity_sdk: CliScanBucket;
  // CLI agents installed via npm (`opencode-ai`, `@github/copilot`) or a shell
  // script (Cursor, Hermes). Detected so onboarding shows Installed / Not
  // installed + an Install button instead of "Set up in Settings". Cursor /
  // Copilot / Hermes resolve off-PATH via their backend bridge helpers.
  opencode:        CliScanBucket;
  cursor_cli:      CliScanBucket;
  grok_build:      CliScanBucket;
  github_copilot:  CliScanBucket;
  hermes_agent:    CliScanBucket;
  // Added 2026-11-30: the catalog id with `-` → `_`.
  kilo_cli:        CliScanBucket;
  cline_cli:       CliScanBucket;
  qwen_code:       CliScanBucket;
  goose:           CliScanBucket;
  kiro_cli:        CliScanBucket;
  oh_my_pi:        CliScanBucket;
  pi_agent:        CliScanBucket;
  openclaw:        CliScanBucket;
  // `running` = live daemon probe; `installed` = durable presence (daemon
  // reachable OR the `ollama` binary on disk) the onboarding picker buckets on,
  // so an installed-but-stopped daemon isn't mislabelled "Installable".
  ollama: { running: boolean; installed: boolean; models: string[] };
  env_keys: { anthropic: boolean; openai: boolean; gemini: boolean; groq: boolean };
}

/** The provider scan. The backend serves its cached agent scan (up to 30 s
 *  old) unless `force` asks it to rescan, as the check right after a sign-in
 *  must. */
export async function apiScanProviders(force = false): Promise<ProviderScan> {
  const res = await apiFetch(`${API_BASE}/providers/scan${force ? "?refresh=1" : ""}`);
  if (!res.ok) throw new Error("Scan failed");
  return res.json();
}

export async function checkPythonRuntime(): Promise<PythonRuntimeResult> {
  if (!window.electronAPI?.checkPythonRuntime) {
    return { installed: false, version: null, path: null };
  }
  return window.electronAPI.checkPythonRuntime();
}
