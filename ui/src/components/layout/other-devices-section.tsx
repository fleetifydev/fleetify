/**
 * Sidebar → "On other devices": the open agent sessions on the account's
 * other desktop installs, read-only. A session runs on the machine that
 * started it and stays there; this lists what those machines share
 * through dashboard sync (title, agent, status), the same list Settings →
 * Account → Devices and sign-ins shows. Nothing here opens or steers a
 * session; a device's header opens that Settings page.
 *
 * The list comes from the shell's account bridge (lib/account-devices-api),
 * refreshed every 30 seconds while the window is visible. Signed out, in
 * no-auth mode or in a plain browser it stays empty and the section hides.
 */
import { useEffect, useMemo, useState } from "react";

import { ChevronDown, ChevronRight, Monitor } from "lucide-react";

import { ProviderLogo, providerName } from "@/components/ui/provider-logo";
import { StateMark, type MarkKind } from "@/components/ui/state-mark";
import {
  accountDevicesApi,
  osLabel,
  type AccountDesktop,
  type AccountDeviceSession,
} from "@/lib/account-devices-api";
import { folderName } from "@/lib/utils";

const REFRESH_MS = 30_000;
const OPEN_KEY = "fleet:sidebar:other-devices-open";

/** Errors after which there is nothing to show: no sign-in or no bridge.
 * Any other failure (offline, a server error) keeps the last list until
 * the next answer. */
const CLEARING_ERRORS = new Set(["not_signed_in", "unavailable", "http_401"]);

function useOtherDevices(): AccountDesktop[] {
  const [devices, setDevices] = useState<AccountDesktop[]>([]);

  useEffect(() => {
    let alive = true;
    // The timer and the window coming back into view can overlap: only
    // the latest request may write, so a late older answer can't bring
    // back sessions a newer one dropped.
    let latest = 0;
    const load = () => {
      if (document.visibilityState === "hidden") return;
      const request = ++latest;
      void accountDevicesApi.list().then((r) => {
        if (!alive || request !== latest) return;
        if (r.ok) {
          const current = r.currentDeviceId;
          setDevices(
            r.data.desktops.filter(
              (d) => d.deviceId !== current && d.online && !d.signedOut && d.sessions.length > 0,
            ),
          );
        } else if (CLEARING_ERRORS.has(r.error)) {
          setDevices((prev) => (prev.length === 0 ? prev : []));
        }
      });
    };
    load();
    const timer = window.setInterval(load, REFRESH_MS);
    const onVisible = () => {
      if (document.visibilityState === "visible") load();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      alive = false;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, []);

  return devices;
}

function deviceLabel(d: AccountDesktop): string {
  return d.name ?? `Fleetify · ${osLabel(d.platform)}`;
}

function sessionLabel(s: AccountDeviceSession): string {
  return s.sessionTitle || folderName(s.projectPath) || "Untitled session";
}

function markFor(status: string): MarkKind {
  if (status === "running" || status === "starting") return "work";
  if (status === "waiting") return "need";
  if (status === "error") return "fail";
  return "idle";
}

function statusLabel(status: string): string {
  if (status === "running" || status === "starting") return "running";
  if (status === "waiting") return "waiting for you";
  if (status === "error") return "stopped with an error";
  return "idle";
}

function matches(s: AccountDeviceSession, q: string): boolean {
  return [s.sessionTitle, s.projectPath, s.tool].some(
    (v) => typeof v === "string" && v.toLowerCase().includes(q),
  );
}

const HEADER_TEXT: React.CSSProperties = {
  fontSize: 10.5,
  fontWeight: 500,
  letterSpacing: 0.5,
  textTransform: "uppercase",
  color: "var(--c-ghost)",
};

function SessionRow({ session, device }: { session: AccountDeviceSession; device: string }) {
  const label = sessionLabel(session);
  const kind = markFor(session.status);
  const hint = [
    label,
    session.projectPath,
    `${providerName(session.tool)} · ${statusLabel(session.status)}`,
    `Runs on ${device}. Open it there to continue.`,
  ]
    .filter(Boolean)
    .join("\n");
  return (
    <div
      title={hint}
      style={{
        display: "flex", alignItems: "center", gap: 10,
        padding: "6px 10px", borderRadius: 7, cursor: "default",
      }}
    >
      <span style={{
        display: "inline-flex", alignItems: "center", justifyContent: "center",
        width: 13, height: 13, flexShrink: 0,
        color: kind === "work" ? "var(--c-med)" : undefined,
      }}>
        <StateMark kind={kind} size={11} />
      </span>
      <span style={{
        flex: 1, minWidth: 0,
        fontSize: 13, lineHeight: "18px",
        color: kind === "work" ? "var(--c-high)" : "var(--c-med)",
        whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis",
      }}>
        {label}
      </span>
      <span style={{ display: "flex", flexShrink: 0, opacity: 0.8 }}>
        <ProviderLogo tool={session.tool} size={12} />
      </span>
    </div>
  );
}

export function OtherDevicesSection({ search }: { search: string }) {
  const devices = useOtherDevices();
  const [open, setOpen] = useState(() => {
    try {
      return localStorage.getItem(OPEN_KEY) !== "0";
    } catch {
      return true;
    }
  });

  const q = search.trim().toLowerCase();
  const shown = useMemo(
    () =>
      devices
        .map((device) => ({
          device,
          sessions: q ? device.sessions.filter((s) => matches(s, q)) : device.sessions,
        }))
        .filter((group) => group.sessions.length > 0),
    [devices, q],
  );

  if (shown.length === 0) return null;
  const total = shown.reduce((n, group) => n + group.sessions.length, 0);

  const toggle = () => {
    const next = !open;
    setOpen(next);
    try {
      localStorage.setItem(OPEN_KEY, next ? "1" : "0");
    } catch {
      /* the choice just isn't kept */
    }
  };

  return (
    <div style={{ paddingBottom: 8 }}>
      <button
        type="button"
        onClick={toggle}
        aria-expanded={open}
        style={{
          display: "flex", alignItems: "center", gap: 6, width: "100%",
          padding: "12px 10px 4px", background: "none", border: "none",
          cursor: "pointer", textAlign: "left", fontFamily: "inherit",
        }}
      >
        <span style={{ ...HEADER_TEXT, flex: 1 }}>On other devices</span>
        <span style={{
          fontSize: 11, color: "var(--c-ghost)",
          fontVariantNumeric: "tabular-nums", lineHeight: 1,
        }}>
          {total}
        </span>
        {open
          ? <ChevronDown size={11} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />
          : <ChevronRight size={11} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />}
      </button>
      {open ? shown.map(({ device, sessions }) => {
        const name = deviceLabel(device);
        return (
          <div key={device.id}>
            <button
              type="button"
              title="Devices and sign-ins, in Settings"
              onClick={() =>
                window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "Account" } }))
              }
              style={{
                display: "flex", alignItems: "center", gap: 6, width: "100%",
                padding: "4px 10px 2px", background: "none", border: "none",
                cursor: "pointer", textAlign: "left", fontFamily: "inherit",
              }}
            >
              <Monitor size={11} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />
              <span style={{
                ...HEADER_TEXT, opacity: 0.8, flex: 1, minWidth: 0,
                overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
              }}>
                {name}
              </span>
              <span
                aria-label="online"
                style={{ width: 6, height: 6, borderRadius: 3, background: "rgb(74,222,128)", flexShrink: 0 }}
              />
            </button>
            {sessions.map((s) => (
              <SessionRow key={s.localSessionId} session={s} device={name} />
            ))}
          </div>
        );
      }) : null}
    </div>
  );
}
