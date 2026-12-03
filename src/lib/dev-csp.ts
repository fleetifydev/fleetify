/**
 * The Content-Security-Policy the Vite dev server sends the UI with
 * (`vite.config.ts`, `server.headers`). A release build serves the UI from
 * the embedded backend under its own policy
 * (`crates/fleetify-backend/src/ui.rs`, `content_security_policy`); without
 * one in dev, the dev window ran with full IPC and no policy at all.
 *
 * It is the release policy with two additions Vite's dev server needs:
 * `'unsafe-inline'` scripts, for the React Refresh preamble Vite writes into
 * index.html, and the dev server's own WebSocket, for hot reload. The app's
 * sockets go through the dev server's proxy, so they're on that port too.
 *
 * Not used by the renderer itself: only by `vite.config.ts`.
 */

/** Where product analytics sends by default, as `src/lib/posthog.ts`. */
const DEFAULT_POSTHOG_HOST = "https://eu.i.posthog.com";

/**
 * `scheme://host[:port]` of `raw`, the PostHog host the renderer is built
 * with; a missing or unusable value (not an http or https URL) is the
 * default host, as for the renderer and the release policy.
 */
export function posthogOrigin(raw: string | undefined): string {
  try {
    const url = new URL(raw ?? "");
    if (url.protocol === "http:" || url.protocol === "https:") return url.origin;
  } catch {
    // Not a URL: the default.
  }
  return DEFAULT_POSTHOG_HOST;
}

/** The dev server's policy, for Vite on `vitePort` and analytics sent to `posthog`. */
export function devContentSecurityPolicy(vitePort: number, posthog: string): string {
  return [
    "default-src 'self'",
    "script-src 'self' 'wasm-unsafe-eval' 'unsafe-inline'",
    "style-src 'self' 'unsafe-inline'",
    "img-src 'self' data: https:",
    "font-src 'self' data:",
    `connect-src 'self' ipc: http://ipc.localhost ws://localhost:${vitePort} ws://127.0.0.1:${vitePort} ${posthog}`,
    "media-src 'self' https:",
    "frame-src http://localhost:* http://127.0.0.1:* https://localhost:* https://127.0.0.1:*",
    "worker-src 'none'",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
    "frame-ancestors 'none'",
    "report-uri /api/csp-report",
  ].join("; ");
}
