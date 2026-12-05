/**
 * The router or the gateway Fleet uses, picked among the ones there always
 * are (Built-in, Direct) and the services the user connected: a click puts
 * one to use. Nothing is typed.
 */
import { useState } from "react";

import { routers, type RouterTile } from "@/lib/routers-api";
import { RouterLogo } from "./router-logo";

type Role = "decision" | "proxy";

interface Props {
  role: Role;
  label: string;
  caption: string;
  choices: RouterTile[];
  /** A choice's name on its segment. */
  nameOf: (t: RouterTile) => string;
  onChanged: () => Promise<void> | void;
}

const row: React.CSSProperties = {
  display: "flex",
  alignItems: "flex-start",
  gap: 14,
};

const roleLabel: React.CSSProperties = {
  width: 64,
  flexShrink: 0,
  paddingTop: 7,
  fontSize: 12.5,
  fontWeight: 600,
  color: "var(--c-high)",
};

const wrap: React.CSSProperties = {
  display: "inline-flex",
  flexWrap: "wrap",
  gap: 2,
  padding: 3,
  borderRadius: 9,
  background: "var(--c-srf2)",
  border: "1px solid var(--c-brd)",
};

const segment: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 7,
  fontSize: 12.5,
  fontWeight: 600,
  padding: "5px 11px",
  borderRadius: 6,
  border: "none",
  background: "transparent",
  color: "var(--c-low)",
  cursor: "pointer",
  fontFamily: "inherit",
  whiteSpace: "nowrap",
  transition: "background 120ms ease, color 120ms ease",
};

// As the card's other segmented pickers show their pick.
const segmentOn: React.CSSProperties = {
  ...segment,
  background: "#ffffff",
  color: "#0d0d0d",
  boxShadow: "0 1px 2px rgba(0,0,0,0.15)",
  cursor: "default",
};

const captionStyle: React.CSSProperties = {
  fontSize: 11.5,
  color: "var(--c-dim)",
  marginTop: 6,
  lineHeight: 1.45,
};

export function RoleSwitch({ role, label, caption, choices, nameOf, onChanged }: Props) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inUse = (t: RouterTile) =>
    role === "decision" ? t.active_for_decision : t.active_for_proxy;

  const pick = async (t: RouterTile) => {
    if (inUse(t) || busy) return;
    setBusy(true);
    setError(null);
    try {
      const r = await routers.setActive(role, t.id);
      if (!r.ok) {
        setError(r.error || `Couldn't switch to ${nameOf(t)}`);
        return;
      }
      await onChanged();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={row} data-testid={`router-role-${role}`}>
      <div style={roleLabel}>{label}</div>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div role="radiogroup" aria-label={label} style={wrap}>
          {choices.map((t) => {
            const on = inUse(t);
            return (
              <button
                key={t.id}
                type="button"
                role="radio"
                aria-checked={on}
                disabled={busy && !on}
                onClick={() => void pick(t)}
                style={{ ...(on ? segmentOn : segment), opacity: busy && !on ? 0.6 : 1 }}
                data-testid={`router-role-${role}-${t.id}`}
              >
                <RouterLogo id={t.id} name={nameOf(t)} size={15} />
                {nameOf(t)}
              </button>
            );
          })}
        </div>
        <div style={captionStyle}>
          {caption}
          {choices.length === 1 && " Connect a service below to pick it here."}
        </div>
        {error && <div style={{ fontSize: 11.5, color: "#fca5a5", marginTop: 4 }}>{error}</div>}
      </div>
    </div>
  );
}
