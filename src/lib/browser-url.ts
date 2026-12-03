/**
 * Which URLs the Browser panel opens. The renderer's copy of the backend's
 * policy (`crates/fleetify-backend/src/services/browser_url.rs`, rule for
 * rule), which the shell applies again to every URL it is asked to load:
 *
 * - http, https and `about:blank` only;
 * - never a link-local address (169.254.0.0/16, fe80::/10) or a cloud
 *   metadata endpoint (`fd00:ec2::254`, Alibaba's `100.100.100.200`,
 *   `metadata.google.internal`, `metadata`, `instance-data`);
 * - never the app itself: its own origin, a loopback host on one of its
 *   ports (the backend's and the dev server's, which the shell reports:
 *   `browser_url_app_ports`), or a host Tauri serves its schemes on.
 *
 * An IPv6 address that carries an IPv4 one (IPv4-mapped or -compatible,
 * 6to4, NAT64) is judged by that IPv4 address. Other loopback and private
 * addresses stay allowed, for dev servers.
 */

const METADATA_NAMES = ["metadata.google.internal", "metadata", "instance-data"];
const APP_HOSTS = ["tauri.localhost", "asset.localhost", "ipc.localhost", "fleetify-startup.localhost"];

/** The 8 segments of a bracketed IPv6 hostname, as `URL.hostname` gives it
 *  (compressed, lowercase hex: the parser has already rewritten an embedded
 *  dotted IPv4 part), or null. */
function ipv6Segments(hostname: string): number[] | null {
  if (!hostname.startsWith("[") || !hostname.endsWith("]")) return null;
  const body = hostname.slice(1, -1);
  const halves = body.split("::");
  if (halves.length > 2) return null;
  const part = (s: string) => (s === "" ? [] : s.split(":").map((h) => parseInt(h, 16)));
  const head = part(halves[0]!);
  const tail = halves.length === 2 ? part(halves[1]!) : [];
  const fill = 8 - head.length - tail.length;
  if ((halves.length === 2 && fill < 0) || (halves.length === 1 && fill !== 0)) return null;
  const segs = [...head, ...Array<number>(Math.max(fill, 0)).fill(0), ...tail];
  return segs.length === 8 && segs.every((n) => Number.isInteger(n) && n >= 0 && n <= 0xffff) ? segs : null;
}

/** The IPv4 address an IPv6 one carries: 6to4 (2002::/16), NAT64
 *  (64:ff9b::/96), IPv4-compatible (::a.b.c.d) or IPv4-mapped
 *  (::ffff:a.b.c.d). As four octets. */
function embeddedIpv4(s: number[]): number[] | null {
  const v4 = (hi: number, lo: number) => [hi >> 8, hi & 0xff, lo >> 8, lo & 0xff];
  if (s[0] === 0x2002) return v4(s[1]!, s[2]!);
  if (s[0] === 0x64 && s[1] === 0xff9b && s.slice(2, 6).every((n) => n === 0)) return v4(s[6]!, s[7]!);
  if (s.slice(0, 5).every((n) => n === 0) && (s[5] === 0 || s[5] === 0xffff)) return v4(s[6]!, s[7]!);
  return null;
}

/** The four octets of a dotted IPv4 hostname, or null. */
function ipv4Octets(hostname: string): number[] | null {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(hostname);
  return m ? m.slice(1).map(Number) : null;
}

/** 169.254.0.0/16, or Alibaba Cloud's metadata address 100.100.100.200. */
const v4LinkLocal = (o: number[]) =>
  (o[0] === 169 && o[1] === 254) || (o[0] === 100 && o[1] === 100 && o[2] === 100 && o[3] === 200);
const v4Loopback = (o: number[]) => o[0] === 127 || o.every((n) => n === 0);

/** The hostname without its trailing dots, as the backend trims them. */
function bareName(hostname: string): string {
  return hostname.replace(/\.+$/, "");
}

/** A link-local address or a cloud metadata endpoint. */
function isLinkLocal(hostname: string): boolean {
  const v4 = ipv4Octets(hostname);
  if (v4) return v4LinkLocal(v4);
  const v6 = ipv6Segments(hostname);
  if (v6) {
    const ec2 = [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254];
    const embedded = embeddedIpv4(v6);
    return (v6[0]! & 0xffc0) === 0xfe80 || v6.every((n, i) => n === ec2[i]) || (!!embedded && v4LinkLocal(embedded));
  }
  return METADATA_NAMES.includes(bareName(hostname));
}

/** A name or address that reaches this machine. */
function isLoopback(hostname: string): boolean {
  const v4 = ipv4Octets(hostname);
  if (v4) return v4Loopback(v4);
  const v6 = ipv6Segments(hostname);
  if (v6) {
    const unspecified = v6.every((n) => n === 0);
    const one = v6.slice(0, 7).every((n) => n === 0) && v6[7] === 1;
    const embedded = embeddedIpv4(v6);
    return unspecified || one || (!!embedded && v4Loopback(embedded));
  }
  const name = bareName(hostname);
  return name === "localhost" || name.endsWith(".localhost");
}

function portOf(url: URL): number {
  return Number(url.port || (url.protocol === "https:" ? 443 : 80));
}

/**
 * Whether the Browser panel may open `raw`. `appOrigin` is the origin the
 * app itself is served from (the page's own, by default); `appPorts` are the
 * app's loopback ports as the shell reports them.
 */
export function browserUrlAllowed(
  raw: string,
  appOrigin: string = window.location.origin,
  appPorts: readonly number[] = [],
): boolean {
  let url: URL;
  try { url = new URL(raw.trim()); } catch { return false; }
  if (url.href === "about:blank") return true;
  if (url.protocol !== "http:" && url.protocol !== "https:") return false;
  if (isLinkLocal(url.hostname)) return false;
  if (APP_HOSTS.includes(bareName(url.hostname))) return false;
  const ports = new Set(appPorts);
  try {
    const app = new URL(appOrigin);
    if (app.protocol === "http:" || app.protocol === "https:") {
      if (url.origin === app.origin) return false;
      // Tauri's synthetic origin (`http(s)://tauri.localhost`) is no
      // listener of ours, so its default port isn't one either.
      if (bareName(app.hostname) !== "tauri.localhost") ports.add(portOf(app));
    }
  } catch { /* no app origin to compare with */ }
  return !(isLoopback(url.hostname) && ports.has(portOf(url)));
}
