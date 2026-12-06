/**
 * Settings → Account → "Devices and sign-ins": every desktop install and
 * browser signed in to the account, with this one marked, the open agent
 * sessions on each desktop that syncs, and sign-out for any of them or for
 * all. The shell makes the calls (lib/account-devices-api); no token
 * reaches the renderer.
 */
import { useCallback, useEffect, useRef, useState } from "react";

import { ChevronDown, ChevronRight, Globe, Monitor, MoreHorizontal } from "lucide-react";

import {
  accountDevicesApi,
  formatLocation,
  osLabel,
  type AccountBrowser,
  type AccountDesktop,
  type AccountDevicesList,
} from "../../../lib/account-devices-api";
import { formatAgo } from "../../../lib/format";

const REFRESH_MS = 30_000;

const CARD: React.CSSProperties = {
  background: "var(--c-srf)",
  border: "1px solid var(--c-brd)",
  borderRadius: 10,
  overflow: "hidden",
  marginBottom: 10,
};

const ROW: React.CSSProperties = {
  padding: "12px 14px",
  borderTop: "1px solid var(--c-brd)",
};

const BADGE: React.CSSProperties = {
  fontSize: 10.5,
  fontWeight: 600,
  letterSpacing: "0.04em",
  padding: "1px 6px",
  borderRadius: 5,
  border: "1px solid var(--c-brd2, var(--c-brd))",
  color: "var(--c-low)",
};

const META: React.CSSProperties = { fontSize: 11.5, color: "var(--c-low)", marginTop: 3 };

const SMALL_BUTTON: React.CSSProperties = {
  padding: "4px 9px",
  borderRadius: 6,
  fontSize: 11.5,
  fontFamily: "inherit",
  cursor: "pointer",
  background: "var(--c-srf2)",
  border: "1px solid var(--c-brd)",
  color: "var(--c-high)",
};

const DANGER_BUTTON: React.CSSProperties = {
  ...SMALL_BUTTON,
  background: "rgba(248,113,113,0.10)",
  border: "1px solid rgba(248,113,113,0.30)",
  color: "rgb(248,113,113)",
};

function ago(iso: string): string {
  return formatAgo(Date.now() - new Date(iso).getTime(), { suffix: true });
}

/** A small menu of actions; built here because native <select> ignores
 * colours in WebKitGTK. */
function ActionsMenu({ items }: { items: { label: string; danger?: boolean; onClick: () => void }[] }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);
  return (
    <div ref={ref} style={{ position: "relative", flexShrink: 0 }}>
      <button
        type="button"
        aria-label="Actions"
        onClick={() => setOpen((o) => !o)}
        style={{ ...SMALL_BUTTON, padding: "3px 6px", display: "inline-flex" }}
      >
        <MoreHorizontal size={14} />
      </button>
      {open ? (
        <div
          role="menu"
          style={{
            position: "absolute", right: 0, top: "calc(100% + 4px)", zIndex: 20,
            minWidth: 190, padding: 4, borderRadius: 8,
            background: "var(--c-srf2)", border: "1px solid var(--c-brd)",
            boxShadow: "0 8px 24px rgba(0,0,0,0.25)",
          }}
        >
          {items.map((item) => (
            <button
              key={item.label}
              type="button"
              role="menuitem"
              onClick={() => {
                setOpen(false);
                item.onClick();
              }}
              style={{
                display: "block", width: "100%", textAlign: "left",
                padding: "7px 10px", borderRadius: 6, border: "none",
                background: "transparent", cursor: "pointer", fontFamily: "inherit",
                fontSize: 12.5, color: item.danger ? "rgb(248,113,113)" : "var(--c-high)",
              }}
              onMouseEnter={(e) => { e.currentTarget.style.background = "rgba(var(--fg-rgb), 0.06)"; }}
              onMouseLeave={(e) => { e.currentTarget.style.background = "transparent"; }}
            >
              {item.label}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}

function Confirm({ question, busy, onConfirm, onCancel }: {
  question: string;
  busy: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <div style={{ display: "flex", alignItems: "center", gap: 8, flexShrink: 0 }}>
      <span style={{ fontSize: 12, color: "var(--c-low)" }}>{question}</span>
      <button type="button" disabled={busy} onClick={onConfirm} style={DANGER_BUTTON}>
        {busy ? "Working…" : "Confirm"}
      </button>
      <button type="button" disabled={busy} onClick={onCancel} style={SMALL_BUTTON}>
        Cancel
      </button>
    </div>
  );
}

type DesktopMode = "view" | "rename" | "confirm-sign-out" | "confirm-remove";

function DesktopRow({ desktop, isCurrent, first, onChanged }: {
  desktop: AccountDesktop;
  isCurrent: boolean;
  first: boolean;
  onChanged: () => void;
}) {
  const [mode, setMode] = useState<DesktopMode>("view");
  const [busy, setBusy] = useState(false);
  const [expanded, setExpanded] = useState(isCurrent);
  const [draft, setDraft] = useState(desktop.name ?? "");
  const label = desktop.name ?? `Fleetify · ${osLabel(desktop.platform)}`;
  const where = formatLocation(desktop.location);

  const run = async (action: () => Promise<{ ok: boolean }>) => {
    setBusy(true);
    try {
      await action();
    } finally {
      setBusy(false);
      setMode("view");
      onChanged();
    }
  };

  const items: { label: string; danger?: boolean; onClick: () => void }[] = [];
  if (!desktop.legacy && !desktop.signedOut) {
    items.push({ label: "Rename", onClick: () => { setDraft(desktop.name ?? ""); setMode("rename"); } });
  }
  if (isCurrent) {
    items.push({
      label: "Sign out of this device",
      danger: true,
      onClick: () => window.dispatchEvent(new CustomEvent("fleet:logout")),
    });
  } else if (!desktop.legacy && !desktop.signedOut) {
    items.push({ label: "Sign this device out", danger: true, onClick: () => setMode("confirm-sign-out") });
  }
  // Only a signed-out install can be taken off the list: a signed-in one
  // would vanish while it still works.
  if (desktop.signedOut && !isCurrent) {
    items.push({ label: "Remove from list", onClick: () => setMode("confirm-remove") });
  }

  return (
    <div style={{ ...ROW, borderTop: first ? "none" : ROW.borderTop, opacity: desktop.signedOut ? 0.6 : 1 }}>
      <div style={{ display: "flex", alignItems: "flex-start", gap: 10 }}>
        <Monitor size={15} style={{ color: "var(--c-low)", marginTop: 2, flexShrink: 0 }} />
        <div style={{ flex: 1, minWidth: 0 }}>
          {mode === "rename" ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                const name = draft.trim();
                if (!name || name === desktop.name) { setMode("view"); return; }
                void run(() => accountDevicesApi.rename(desktop.id, name));
              }}
              style={{ display: "flex", gap: 6 }}
            >
              <input
                autoFocus
                value={draft}
                maxLength={64}
                placeholder={label}
                onChange={(e) => setDraft(e.target.value)}
                aria-label="Device name"
                style={{
                  flex: 1, padding: "4px 8px", borderRadius: 6, fontSize: 12.5,
                  fontFamily: "inherit", background: "var(--c-srf2)",
                  border: "1px solid var(--c-brd)", color: "var(--c-high)", outline: "none",
                }}
              />
              <button type="submit" disabled={busy} style={SMALL_BUTTON}>Save</button>
              <button type="button" onClick={() => setMode("view")} style={SMALL_BUTTON}>Cancel</button>
            </form>
          ) : (
            <div style={{ display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
              <span style={{ fontSize: 13, fontWeight: 600, color: "var(--c-high)" }}>{label}</span>
              {isCurrent ? <span style={BADGE}>This device</span> : null}
              {desktop.signedOut ? <span style={BADGE}>Signed out</span> : null}
              {desktop.legacy ? <span style={BADGE}>Old version</span> : null}
              {!desktop.signedOut ? (
                <span style={{ fontSize: 11.5, color: desktop.online ? "rgb(74,222,128)" : "var(--c-dim)" }}>
                  {desktop.online ? "● Online" : "○ Offline"}
                </span>
              ) : null}
            </div>
          )}
          <div style={META}>
            {[
              desktop.appVersion !== "unknown" ? desktop.appVersion : null,
              where,
              desktop.online ? "now" : ago(desktop.lastActiveAt),
            ].filter(Boolean).join(" · ")}
          </div>
          {desktop.legacy ? (
            <div style={META}>Update this install to sign it out on its own; "Sign out of all" covers it.</div>
          ) : null}
          {!desktop.signedOut && !desktop.legacy ? (
            desktop.sessions.length > 0 ? (
              <div style={{ marginTop: 6 }}>
                <button
                  type="button"
                  onClick={() => setExpanded((x) => !x)}
                  style={{
                    display: "inline-flex", alignItems: "center", gap: 4, padding: 0,
                    background: "none", border: "none", cursor: "pointer",
                    fontFamily: "inherit", fontSize: 11.5, color: "var(--c-low)",
                  }}
                >
                  {expanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
                  {desktop.sessions.length} open {desktop.sessions.length === 1 ? "session" : "sessions"}
                </button>
                {expanded ? (
                  <div style={{ marginTop: 4, display: "flex", flexDirection: "column", gap: 3, paddingLeft: 16 }}>
                    {desktop.sessions.map((s) => (
                      <div key={s.localSessionId} style={{ display: "flex", justifyContent: "space-between", gap: 10, fontSize: 12 }}>
                        <span style={{ color: "var(--c-high)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {s.sessionTitle ?? s.projectPath ?? "Untitled session"}
                        </span>
                        <span style={{ color: "var(--c-low)", flexShrink: 0 }}>
                          {s.tool} · {s.status === "running" ? "running" : "waiting"}
                        </span>
                      </div>
                    ))}
                  </div>
                ) : null}
              </div>
            ) : !desktop.online ? null : (
              <div style={META}>No open sessions shared from this device.</div>
            )
          ) : null}
        </div>
        {mode === "confirm-sign-out" ? (
          <Confirm question="Sign out?" busy={busy} onConfirm={() => void run(() => accountDevicesApi.signOutDevice(desktop.id))} onCancel={() => setMode("view")} />
        ) : mode === "confirm-remove" ? (
          <Confirm question="Remove?" busy={busy} onConfirm={() => void run(() => accountDevicesApi.hide(desktop.id))} onCancel={() => setMode("view")} />
        ) : mode === "view" && items.length > 0 ? (
          <ActionsMenu items={items} />
        ) : null}
      </div>
    </div>
  );
}

function BrowserRow({ browser, first, onChanged }: { browser: AccountBrowser; first: boolean; onChanged: () => void }) {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const where = formatLocation(browser.location);
  return (
    <div style={{ ...ROW, borderTop: first ? "none" : ROW.borderTop }}>
      <div style={{ display: "flex", alignItems: "flex-start", gap: 10 }}>
        <Globe size={15} style={{ color: "var(--c-low)", marginTop: 2, flexShrink: 0 }} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <span style={{ fontSize: 13, fontWeight: 600, color: "var(--c-high)" }}>
            {browser.label} <span style={{ fontWeight: 400, color: "var(--c-low)" }}>(app.fleetify.dev)</span>
          </span>
          <div style={META}>{[where, ago(browser.updatedAt)].filter(Boolean).join(" · ")}</div>
        </div>
        {confirming ? (
          <Confirm
            question="Sign out?"
            busy={busy}
            onConfirm={async () => {
              setBusy(true);
              try { await accountDevicesApi.signOutBrowser(browser.id); } finally {
                setBusy(false); setConfirming(false); onChanged();
              }
            }}
            onCancel={() => setConfirming(false)}
          />
        ) : (
          <ActionsMenu items={[{ label: "Sign out", danger: true, onClick: () => setConfirming(true) }]} />
        )}
      </div>
    </div>
  );
}

export function DevicesCard() {
  const [list, setList] = useState<AccountDevicesList | null>(null);
  const [currentDeviceId, setCurrentDeviceId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmAll, setConfirmAll] = useState(false);
  const [busyAll, setBusyAll] = useState(false);

  // State is set in the promise's resolver, not the effect body
  // (react-hooks/set-state-in-effect).
  const load = useCallback(
    () =>
      accountDevicesApi.list().then((r) => {
        if (r.ok) {
          setList(r.data);
          setCurrentDeviceId(r.currentDeviceId ?? null);
          setError(null);
        } else {
          setError(r.error);
        }
      }),
    [],
  );

  useEffect(() => {
    void load();
    const t = window.setInterval(() => void load(), REFRESH_MS);
    return () => window.clearInterval(t);
  }, [load]);

  if (!list) {
    return (
      <div style={{ ...CARD, padding: "12px 14px", fontSize: 12.5, color: "var(--c-low)" }}>
        {error === "unavailable" ? "Available in the desktop app." : error ? "Couldn't load your devices." : "Loading your devices…"}
      </div>
    );
  }

  const desktops = [...list.desktops].sort((a, b) =>
    a.deviceId === currentDeviceId ? -1 : b.deviceId === currentDeviceId ? 1 : 0,
  );

  return (
    <>
      <div style={CARD}>
        {desktops.map((d, i) => (
          <DesktopRow key={d.id} desktop={d} isCurrent={d.deviceId === currentDeviceId} first={i === 0} onChanged={() => void load()} />
        ))}
        {list.browsers.map((b, i) => (
          <BrowserRow key={b.id} browser={b} first={desktops.length === 0 && i === 0} onChanged={() => void load()} />
        ))}
      </div>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12, marginBottom: 22 }}>
        <span style={{ fontSize: 11.5, color: "var(--c-dim)" }}>
          A Fleetify account is for one person. Don't recognise something? Sign it out.
        </span>
        {confirmAll ? (
          <Confirm
            question="Sign out everywhere, this device included?"
            busy={busyAll}
            onConfirm={async () => {
              setBusyAll(true);
              try { await accountDevicesApi.signOutAll(); } finally { setBusyAll(false); setConfirmAll(false); }
            }}
            onCancel={() => setConfirmAll(false)}
          />
        ) : (
          <button type="button" onClick={() => setConfirmAll(true)} style={DANGER_BUTTON}>
            Sign out of all
          </button>
        )}
      </div>
    </>
  );
}
