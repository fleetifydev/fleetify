/**
 * Which URLs the Browser panel opens. The renderer's copy of the backend's
 * policy (`crates/fleetify-backend/src/services/browser_url.rs`), which the
 * shell applies again to every URL it is asked to load:
 *
 * - http, https and `about:blank` only;
 * - never a link-local address (169.254.0.0/16, fe80::/10) or a cloud
 *   metadata endpoint (`fd00:ec2::254`, `metadata.google.internal`);
 * - never the app's own origin, nor another loopback name on its port.
 *
 * Other loopback and private addresses stay allowed, for dev servers.
 */

const LOOPBACK_V4 = /^(127(?:\.\d{1,3}){3}|0\.0\.0\.0)$/;

/** Whether `hostname` (as `URL.hostname` gives it) is link-local or a cloud
 * metadata endpoint. The URL parser has already turned every IPv4 spelling
 * into dotted decimal and lowercased the rest. */
function isLinkLocal(hostname: string): boolean {
  const name = hostname.replace(/\.$/, "");
  if (name === "metadata.google.internal") return true;
  if (/^169\.254\.\d{1,3}\.\d{1,3}$/.test(name)) return true;
  if (!name.startsWith("[")) return false;
  // fe80::/10, the EC2 metadata address, and IPv4-mapped 169.254.x.x
  // (which the parser writes as ::ffff:a9fe:xxxx).
  return /^\[fe[89ab][0-9a-f]:/.test(name)
    || name === "[fd00:ec2::254]"
    || name.startsWith("[::ffff:a9fe:");
}

/** Whether `hostname` reaches this machine. */
function isLoopback(hostname: string): boolean {
  const name = hostname.replace(/\.$/, "");
  return name === "localhost"
    || name.endsWith(".localhost")
    || LOOPBACK_V4.test(name)
    || name === "[::1]"
    || name === "[::]";
}

function portOf(url: URL): string {
  return url.port || (url.protocol === "https:" ? "443" : "80");
}

/**
 * Whether the Browser panel may open `raw`. `appOrigin` is the origin the
 * app itself is served from (the page's own, by default).
 */
export function browserUrlAllowed(raw: string, appOrigin: string = window.location.origin): boolean {
  let url: URL;
  try { url = new URL(raw.trim()); } catch { return false; }
  if (url.href === "about:blank") return true;
  if (url.protocol !== "http:" && url.protocol !== "https:") return false;
  if (isLinkLocal(url.hostname)) return false;
  let app: URL | null = null;
  try { app = new URL(appOrigin); } catch { /* no app origin to compare with */ }
  if (app && (app.protocol === "http:" || app.protocol === "https:")) {
    if (url.origin === app.origin) return false;
    if (isLoopback(url.hostname) && portOf(url) === portOf(app)) return false;
  }
  return true;
}
