/** WebSocket builders for a session's chat stream and the sessions list; both add the per-run API token to the URL. */
import { withApiTokenQuery } from "@/lib/api-token";

export async function createChatWebSocket(sessionId: string): Promise<WebSocket> {
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  const host = window.location.host;
  // WebSocket browsers don't expose a way to send Authorization headers,
  // so the JWT rides as a query param, next to the per-run API token.
  // Backend validates + ownership-checks before accepting any messages on
  // the socket.
  const t = await window.fleetify?.getAccessToken();
  const qs = t?.token ? `?token=${encodeURIComponent(t.token)}` : "";
  return new WebSocket(await withApiTokenQuery(`${protocol}//${host}/ws/chat/${sessionId}${qs}`));
}

/** Open the multiplexed sessions socket — ONE physical connection
 *  carries traffic for every active session. The renderer uses
 *  type="subscribe" / "unsubscribe" wire messages to manage which
 *  session ids ride this socket; outgoing payloads include
 *  `session_id` so the backend can route. */
export async function createSessionsWebSocket(): Promise<WebSocket> {
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  const host = window.location.host;
  // Try cached/expiry-aware token first. If we got nothing back (the
  // refresh threw silently — network blip, revoked refresh token,
  // etc.) try once more with force:true so we don't open a WS with
  // an empty `?token=` query string just to have the backend reject
  // it with "Unauthorized — missing or invalid token". A clean throw
  // is much better UX than that delayed system message.
  let t = await window.fleetify?.getAccessToken();
  if (!t?.token) {
    t = await window.fleetify?.getAccessToken({ force: true });
  }
  if (!t?.token) {
    throw new Error("No access token — sign in required");
  }
  const qs = `?token=${encodeURIComponent(t.token)}`;
  return new WebSocket(await withApiTokenQuery(`${protocol}//${host}/ws/sessions${qs}`));
}
