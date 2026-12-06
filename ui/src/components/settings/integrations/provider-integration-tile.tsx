/**
 * Settings → Integrations → one built-in connector provider's tile (Google,
 * Slack, Asana).
 *
 * One sign-in connects the provider's services for every agent, through the
 * vendor's official MCP servers (the backend's `/api/mcp/providers/{id}`).
 * The user picks the services (when there are several), connects in the
 * browser, and the tile polls until the backend has the sign-in. Tokens never
 * reach the renderer.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { Loader2 } from "lucide-react";
import { ConnectionStatusPill } from "@/components/settings/shared/connection-status-pill";
import {
  connectProvider,
  disconnectProvider,
  getProviderStatus,
  type ProviderId,
  type ProviderStatus,
} from "@/lib/connector-providers-api";
import { openExternalUrl } from "@/lib/links";

export interface ProviderService {
  id: string;
  label: string;
  icon?: React.ReactNode;
}

export interface ProviderTileProps {
  id: ProviderId;
  title: string;
  mark: React.ReactNode;
  /** The provider's services. One service shows no picker. */
  services: ProviderService[];
  /** The line under the title while nothing is connected. */
  blurb: string;
  /** A caveat shown at the bottom (review pending, workspace limits). */
  note?: string;
}

const POLL_MS = 2000;
const POLL_LIMIT_MS = 5 * 60 * 1000;

export function ProviderIntegrationTile({ id, title, mark, services, blurb, note }: ProviderTileProps) {
  const [status, setStatus] = useState<ProviderStatus | null>(null);
  const [picked, setPicked] = useState<string[]>(() => services.map((s) => s.id));
  const [waiting, setWaiting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pollRef = useRef<ReturnType<typeof setInterval> | null>(null);

  const stopPolling = useCallback(() => {
    if (pollRef.current) clearInterval(pollRef.current);
    pollRef.current = null;
    setWaiting(false);
  }, []);

  // State is set in the promise's resolvers, not the effect body
  // (react-hooks/set-state-in-effect).
  const refresh = useCallback(
    (): Promise<ProviderStatus | null> =>
      getProviderStatus(id).then(
        (s) => {
          setStatus(s);
          if (s.connected && s.services.length) setPicked(s.services);
          return s;
        },
        (e: unknown) => {
          setError(e instanceof Error ? e.message : String(e));
          return null;
        },
      ),
    [id],
  );

  useEffect(() => {
    void refresh();
    return stopPolling;
  }, [refresh, stopPolling]);

  const toggle = (serviceId: string) =>
    setPicked((cur) =>
      cur.includes(serviceId) ? cur.filter((x) => x !== serviceId) : [...cur, serviceId],
    );

  const connect = async () => {
    setError(null);
    setBusy(true);
    try {
      const url = await connectProvider(id, picked);
      openExternalUrl(url);
      const before = JSON.stringify(status?.services ?? []);
      const startedAt = Date.now();
      stopPolling();
      setWaiting(true);
      pollRef.current = setInterval(async () => {
        const s = await refresh();
        const done = s?.connected && JSON.stringify(s.services) !== before;
        if (done || Date.now() - startedAt > POLL_LIMIT_MS) stopPolling();
      }, POLL_MS);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const disconnect = async () => {
    setError(null);
    setBusy(true);
    stopPolling();
    try {
      await disconnectProvider(id);
      await refresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  if (!status) {
    return (
      <div style={{ ...tileStyle, marginTop: 10, display: "flex", alignItems: "center", gap: 10 }}>
        <Loader2 size={18} style={{ animation: "spin 1.2s linear infinite", color: "var(--c-dim)" }} />
        <div style={{ fontSize: 13, color: "var(--c-low)" }}>Loading…</div>
      </div>
    );
  }

  const connectedLabels = services.filter((s) => status.services.includes(s.id))
    .map((s) => s.label)
    .join(", ");
  const unchanged =
    status.connected &&
    picked.length === status.services.length &&
    picked.every((id) => status.services.includes(id));

  return (
    <div style={{ ...tileStyle, marginTop: 10 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
        {mark}
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <span style={{ fontSize: 13.5, fontWeight: 500, color: "var(--c-high)" }}>{title}</span>
            {status.connected && <ConnectionStatusPill status="connected" />}
            {waiting && <ConnectionStatusPill status="testing" label={`Waiting for ${title}`} busy />}
          </div>
          <div style={{ fontSize: 12, color: "var(--c-low)", marginTop: 3 }}>
            {status.connected
              ? `${connectedLabels} for every agent, with your ${title} account.`
              : blurb}
          </div>
        </div>
      </div>

      {services.length > 1 && (
      <div style={{ display: "flex", gap: 6, marginTop: 12, flexWrap: "wrap" }}>
        {services.map((s) => {
          const on = picked.includes(s.id);
          return (
            <button
              key={s.id}
              type="button"
              aria-pressed={on}
              onClick={() => toggle(s.id)}
              style={{ ...chipStyle, ...(on ? chipOn : null) }}
            >
              {s.icon}
              {s.label}
            </button>
          );
        })}
      </div>
      )}

      <div style={{ display: "flex", gap: 8, marginTop: 12, alignItems: "center" }}>
        <button
          type="button"
          onClick={connect}
          disabled={busy || waiting || picked.length === 0 || unchanged}
          style={{ ...primaryBtn, opacity: busy || waiting || picked.length === 0 || unchanged ? 0.5 : 1 }}
        >
          {status.connected ? "Update" : `Connect ${title}`}
        </button>
        {status.connected && (
          <button type="button" onClick={disconnect} disabled={busy} style={ghostBtn}>
            Disconnect
          </button>
        )}
        {waiting && (
          <button type="button" onClick={stopPolling} style={ghostBtn}>
            Cancel
          </button>
        )}
      </div>

      {error && <div style={{ fontSize: 12, color: "rgb(220,90,90)", marginTop: 10 }}>{error}</div>}
      {note && (
        <div style={{ fontSize: 11.5, color: "var(--c-dim)", marginTop: 10, lineHeight: 1.5 }}>
          {note}
        </div>
      )}
    </div>
  );
}

export function GoogleMark() {
  return (
    <svg width="20" height="20" viewBox="0 0 48 48" aria-hidden style={{ flexShrink: 0 }}>
      <path fill="#FFC107" d="M43.6 20.5H42V20H24v8h11.3C33.7 32.7 29.2 36 24 36c-6.6 0-12-5.4-12-12s5.4-12 12-12c3.1 0 5.8 1.2 7.9 3.1l5.7-5.7C34 6.1 29.3 4 24 4 12.9 4 4 12.9 4 24s8.9 20 20 20 20-8.9 20-20c0-1.3-.1-2.4-.4-3.5z" />
      <path fill="#FF3D00" d="M6.3 14.7l6.6 4.8C14.7 15.1 19 12 24 12c3.1 0 5.8 1.2 7.9 3.1l5.7-5.7C34 6.1 29.3 4 24 4 16.3 4 9.7 8.3 6.3 14.7z" />
      <path fill="#4CAF50" d="M24 44c5.2 0 9.9-2 13.4-5.2l-6.2-5.2C29.2 35.1 26.7 36 24 36c-5.2 0-9.6-3.3-11.3-7.9l-6.5 5C9.5 39.6 16.2 44 24 44z" />
      <path fill="#1976D2" d="M43.6 20.5H42V20H24v8h11.3c-.8 2.2-2.2 4.2-4.1 5.6l6.2 5.2C37 39.2 44 34 44 24c0-1.3-.1-2.4-.4-3.5z" />
    </svg>
  );
}

const tileStyle: React.CSSProperties = {
  border: "1px solid var(--c-brd)",
  borderRadius: 10,
  background: "var(--card)",
  padding: "14px 16px",
};
const chipStyle: React.CSSProperties = {
  display: "inline-flex", alignItems: "center", gap: 6,
  height: 28, padding: "0 11px",
  fontSize: 12, fontWeight: 500,
  borderRadius: 6,
  background: "transparent",
  border: "1px solid var(--c-brd)",
  color: "var(--c-low)",
  cursor: "pointer", fontFamily: "inherit",
};
const chipOn: React.CSSProperties = {
  background: "var(--c-srf2)",
  borderColor: "var(--c-brd2, var(--c-brd))",
  color: "var(--c-high)",
};
const primaryBtn: React.CSSProperties = {
  padding: "6px 12px", borderRadius: 6,
  background: "var(--c-high)", border: "1px solid var(--c-high)",
  color: "var(--c-bg, #000)", cursor: "pointer", fontSize: 12, fontWeight: 500,
  fontFamily: "inherit",
};
const ghostBtn: React.CSSProperties = {
  padding: "6px 12px", borderRadius: 6,
  background: "transparent", border: "1px solid var(--c-brd)",
  color: "var(--c-high)", cursor: "pointer", fontSize: 12,
  fontFamily: "inherit",
};

export function AsanaMark() {
  return (
    <svg width="20" height="20" viewBox="0 0 24 24" aria-hidden style={{ flexShrink: 0 }}>
      <circle cx="12" cy="6.5" r="4.5" fill="#F06A6A" />
      <circle cx="5.5" cy="16.5" r="4.5" fill="#F06A6A" />
      <circle cx="18.5" cy="16.5" r="4.5" fill="#F06A6A" />
    </svg>
  );
}
