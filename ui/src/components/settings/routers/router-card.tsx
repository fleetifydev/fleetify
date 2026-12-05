/**
 * One service of Settings → Routers, as a row of its list: its mark, its
 * name and a line of what it does, a chip for each role it can take (Router,
 * Gateway) with a check on the one it is in use for, and its state:
 * "Connected", "Needs setup", or "Built in" for the one that needs nothing.
 *
 * Which service is the router and which the gateway is picked at the top of
 * the page (`role-switch.tsx`), not here: a click on the row opens its form,
 * to connect it or change its key, mode, URL or router choice. A service
 * connected for the first time is handed to `onConnected`, which may put it
 * to use (`routers-section.tsx`).
 *
 * Form behaviour when re-opening a connected router:
 *   - The card fetches `routers.getKeyPreview(id)` to display a masked
 *     version of the stored key (e.g. `sk-•••abcd`) along with an
 *     underlined "edit" link.
 *   - Clicking edit reveals the real password input (empty by default —
 *     full key never leaves the keychain), at which point the user can
 *     paste a new value and hit "Connect & activate" to rotate it.
 *   - For self-hosted routers, the saved `metadata.base_url` is also
 *     pre-populated so the user doesn't have to retype it.
 */
import type { MouseEvent } from "react";
import { useEffect, useState } from "react";
import { getRoutingModels, setRoutingModel } from "@/lib/api";
import { Check, ChevronRight, ExternalLink } from "lucide-react";

import { routers, type RouterMode, type RouterTile } from "@/lib/routers-api";
import { ConnectionStatusPill } from "@/components/settings/shared/connection-status-pill";
import { followLink } from "@/components/markdown-link";
import { RouterLogo } from "./router-logo";

type Category = "decision" | "proxy";

interface RouterMeta {
  /** One line for its row; without it, the row shows `description`. */
  summary?: string;
  /** What it does in full: in its open form when it has a summary. */
  description: string;
  docsUrl?: string;
  managedBaseUrl?: string;
}

interface Props {
  tile: RouterTile;
  /** The role a list shows it under. The services list shows every role it
   *  can take, so it leaves this out; it only names the test ids. */
  category?: Category;
  meta: RouterMeta;
  onChanged: () => Promise<void> | void;
  /** Called once it is connected for the first time. */
  onConnected?: (tile: RouterTile) => Promise<void> | void;
}

// ── Row chrome ────────────────────────────────────────────────────
const rowBase: React.CSSProperties = {
  padding: "11px 14px",
  display: "flex",
  flexDirection: "column",
  gap: 10,
  transition: "background 120ms ease",
};

const headerRow: React.CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 12,
};

const roleChip: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 3,
  fontSize: 10.5,
  fontWeight: 600,
  letterSpacing: 0.2,
  padding: "1px 7px",
  borderRadius: 999,
  border: "1px solid var(--c-brd)",
  color: "var(--c-low)",
  lineHeight: 1.6,
};

// The role it is in use for: high contrast, with a check.
const roleChipOn: React.CSSProperties = {
  ...roleChip,
  borderColor: "var(--c-high)",
  color: "var(--c-high)",
};

const builtInTag: React.CSSProperties = {
  fontSize: 11,
  color: "var(--c-dim)",
  whiteSpace: "nowrap",
};

// ── Buttons ───────────────────────────────────────────────────────
const primaryBtn: React.CSSProperties = {
  fontSize: 12.5,
  padding: "7px 14px",
  borderRadius: 7,
  background: "#ffffff",
  border: "1px solid #e5e5e5",
  color: "#0d0d0d",
  cursor: "pointer",
  fontWeight: 600,
  fontFamily: "inherit",
  whiteSpace: "nowrap",
  boxShadow: "0 1px 2px rgba(0,0,0,0.18)",
};

const secondaryBtn: React.CSSProperties = {
  fontSize: 12.5,
  padding: "6px 12px",
  borderRadius: 7,
  background: "transparent",
  border: "1px solid var(--c-brd)",
  color: "var(--c-high)",
  cursor: "pointer",
  fontFamily: "inherit",
  whiteSpace: "nowrap",
};

const ghostLink: React.CSSProperties = {
  fontSize: 11.5,
  padding: 0,
  background: "transparent",
  border: "none",
  color: "var(--c-low)",
  cursor: "pointer",
  textDecoration: "underline",
  fontFamily: "inherit",
};

const inputStyle: React.CSSProperties = {
  width: "100%",
  padding: "8px 10px",
  background: "var(--c-srf2)",
  border: "1px solid var(--c-brd)",
  borderRadius: 7,
  fontSize: 12.5,
  color: "var(--c-high)",
  fontFamily: "inherit",
  boxSizing: "border-box",
  outline: "none",
};

/** One routing model a router offers, picked on its card instead of typed. */
interface RoutingChoice {
  value: string;
  label: string;
  hint: string;
}

/** The routing model a router that routes and runs a call decides with
 *  (backend `routing_models`). A router with `choices` is picked from them,
 *  the first being the backend's default; the others are typed, being the
 *  user's own (a Requesty policy, a LiteLLM proxy's router). */
const ROUTING_MODEL: Record<string, { label: string; placeholder: string; hint: string; required: boolean; choices?: RoutingChoice[] }> = {
  requesty: {
    label: "Routing policy",
    placeholder: "policy/my-auto-policy",
    hint: "Requesty routes by a policy you create at app.requesty.ai/routing-policies; enter it as policy/<name>.",
    required: true,
  },
  litellm: {
    label: "Auto router model",
    placeholder: "auto_router",
    hint: "The model name your proxy's auto router has in its config.",
    required: false,
  },
  openrouter: {
    label: "Router",
    placeholder: "",
    hint: "",
    required: false,
    choices: [
      {
        value: "openrouter/auto-code",
        label: "Auto Code",
        hint: "OpenRouter's router for coding agents: the work Fleet gives out.",
      },
      {
        value: "openrouter/auto",
        label: "Auto",
        hint: "OpenRouter's router for mixed work.",
      },
    ],
  },
};

const labelStyle: React.CSSProperties = {
  fontSize: 10.5,
  color: "var(--c-low)",
  fontWeight: 600,
  textTransform: "uppercase",
  letterSpacing: 0.4,
  marginBottom: 5,
  display: "block",
};

const segmentedWrap: React.CSSProperties = {
  display: "inline-flex",
  background: "var(--c-srf2)",
  border: "1px solid var(--c-brd)",
  borderRadius: 8,
  padding: 3,
  gap: 2,
};

const segmentBtnBase: React.CSSProperties = {
  fontSize: 12,
  padding: "5px 14px",
  borderRadius: 5,
  border: "none",
  cursor: "pointer",
  fontFamily: "inherit",
  fontWeight: 600,
  letterSpacing: 0.3,
  transition: "background 120ms ease, color 120ms ease",
  background: "transparent",
  color: "var(--c-low)",
};

const segmentBtnActive: React.CSSProperties = {
  ...segmentBtnBase,
  background: "#ffffff",
  color: "#0d0d0d",
  boxShadow: "0 1px 2px rgba(0,0,0,0.15)",
};

const nameStyle: React.CSSProperties = {
  fontSize: 13.5,
  fontWeight: 600,
  color: "var(--c-high)",
};

const descStyle: React.CSSProperties = {
  fontSize: 12,
  color: "var(--c-low)",
  lineHeight: 1.5,
};

export function RouterCard({ tile, category, meta, onChanged, onConnected }: Props) {
  // Test ids name the role a list shows it under, else "service".
  const tag = category ?? "service";
  const roles = (["decision", "proxy"] as const).filter((r) => tile.capabilities.includes(r));
  const activeFor = (r: Category) =>
    r === "decision" ? tile.active_for_decision : tile.active_for_proxy;
  const isImmortal = tile.id === "builtin" || tile.id === "none-proxy";
  const needsSetup = tile.modes.length > 0 && !tile.connected;
  const savedBaseUrl = (() => {
    const m = tile.metadata as Record<string, unknown> | null | undefined;
    const v = m && typeof m === "object" ? m.base_url : undefined;
    return typeof v === "string" ? v : "";
  })();

  const [expanded, setExpanded] = useState(false);
  const [hover, setHover] = useState(false);
  const [mode, setMode] = useState<RouterMode>(() => {
    // Default the mode to the one that matches the saved metadata when we
    // can detect it (self-hosted iff a base_url was saved), otherwise the
    // first supported mode.
    if (savedBaseUrl && tile.modes.includes("self_hosted")) return "self_hosted";
    return tile.modes[0] ?? "managed";
  });
  const [secret, setSecret] = useState("");
  const [baseUrl, setBaseUrl] = useState(savedBaseUrl);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The masked preview of the stored key. Null until fetched OR when no
  // key is on file. While not null, the password input stays collapsed
  // behind the "edit" link.
  const [keyPreview, setKeyPreview] = useState<string | null>(null);
  // Once the user clicks "edit", reveal the password input so they can
  // type a new key. Independent of expansion so re-collapsing the card
  // resets the rotate flow.
  const [rotating, setRotating] = useState(false);

  const hasModeChoice = tile.modes.length > 1;
  const needsUrl = mode === "self_hosted";

  // A router that routes and runs a call decides through its own routing
  // model (backend `routing_models`): Requesty only by a policy of the
  // user's, so it is required there.
  const routingField = tile.capabilities.includes("decision") ? ROUTING_MODEL[tile.id] : undefined;
  const [routingModel, setRoutingModelValue] = useState("");
  const [savedRoutingModel, setSavedRoutingModel] = useState("");
  useEffect(() => {
    if (!expanded || !routingField) return;
    let cancelled = false;
    getRoutingModels()
      .then((m) => {
        if (cancelled) return;
        // Nothing saved is the backend's default: a router with choices
        // shows its first one picked.
        const v = m[tile.id] || routingField.choices?.[0]?.value || "";
        setRoutingModelValue(v);
        setSavedRoutingModel(v);
      })
      .catch(() => { /* the field stays empty */ });
    return () => {
      cancelled = true;
    };
  }, [expanded, routingField, tile.id]);
  // A model saved before the card offered choices stays one to pick.
  const routingChoices: RoutingChoice[] | undefined = routingField?.choices
    ? savedRoutingModel && !routingField.choices.some((c) => c.value === savedRoutingModel)
      ? [
          ...routingField.choices,
          { value: savedRoutingModel, label: savedRoutingModel, hint: "The router saved before." },
        ]
      : routingField.choices
    : undefined;

  // Fetch the masked key preview the first time the card is expanded for
  // a connected router. Cheap (single keychain read on the main process)
  // and never carries the real key over IPC.
  useEffect(() => {
    if (!expanded || !tile.connected || isImmortal) return;
    let cancelled = false;
    routers
      .getKeyPreview(tile.id)
      .then((r) => {
        if (cancelled) return;
        setKeyPreview(r.ok ? r.preview : null);
      })
      .catch(() => {
        if (!cancelled) setKeyPreview(null);
      });
    return () => {
      cancelled = true;
    };
  }, [expanded, tile.connected, tile.id, isImmortal]);

  // Keep baseUrl in sync with the saved metadata when the card opens, so
  // the user sees their previously-entered URL pre-filled. Repo style
  // discourages setState-in-effect (the autofocus / config-rehydrate
  // pattern is the well-known exception — same shape as use-router-config
  // and use-session-routing).
  useEffect(() => {
    if (expanded) {
      // eslint-disable-next-line react-hooks/set-state-in-effect
      setBaseUrl(savedBaseUrl);
    }
  }, [expanded, savedBaseUrl]);

  // The row opens its form; Built-in has none.
  const expandable = !isImmortal;
  const rowStyle: React.CSSProperties = {
    ...rowBase,
    cursor: expandable && !expanded ? "pointer" : "default",
    background: expanded
      ? "var(--c-srf)"
      : hover && expandable
        ? "var(--c-srf2)"
        : "transparent",
  };

  const collapseAndReset = () => {
    setExpanded(false);
    setSecret("");
    setBaseUrl(savedBaseUrl);
    setError(null);
    setRotating(false);
  };

  const changeMode = (m: RouterMode) => {
    setMode(m);
    // When the user explicitly flips the mode, drop any pre-fill so the
    // managed-default vs user-provided URL never leak into each other.
    setBaseUrl(m === "self_hosted" ? savedBaseUrl : "");
    setError(null);
  };

  const onRowClick = () => {
    if (!expandable) return;
    if (expanded) collapseAndReset();
    else setExpanded(true);
  };

  const stop = (e: MouseEvent) => e.stopPropagation();

  const submit = async (e: MouseEvent) => {
    stop(e);
    setSubmitting(true);
    setError(null);
    try {
      // The rotate flow: if the user is editing a connected router but
      // hasn't typed a new key, hold the existing one in keychain — we
      // only re-write the secret when they actually type a new value.
      const wantsKeyRotation = rotating || !tile.connected;
      if (wantsKeyRotation && !secret.trim()) {
        setError("API key is required");
        return;
      }
      if (needsUrl && !baseUrl.trim()) {
        setError("Base URL is required for self-hosted mode");
        return;
      }
      if (routingField?.required && !routingModel.trim()) {
        setError(`${routingField.label} is required: ${routingField.hint}`);
        return;
      }
      // Only the routing model changed: no key to re-enter for it.
      if (
        !secret.trim() &&
        tile.connected &&
        routingField &&
        routingModel.trim() !== savedRoutingModel
      ) {
        await setRoutingModel(tile.id, routingModel.trim());
        collapseAndReset();
        await onChanged();
        return;
      }

      const metadata: Record<string, unknown> = { mode };
      if (needsUrl) metadata.base_url = baseUrl.trim();

      // When the user didn't type a new key (just changed mode or URL on
      // an already-connected router), we can't write secret="" or we'd
      // wipe the keychain entry. Skip connect() in that case and only
      // re-activate / update metadata via a re-connect with the EXISTING
      // key — which means we DO need the real key. As a Day-1 compromise
      // we make the user type the key to "save" any change. The masked
      // preview makes that explicit.
      if (secret.trim()) {
        const r = await routers.connect(tile.id, secret.trim(), metadata);
        if (!r.ok) {
          setError("error" in r ? r.error : "Connection failed");
          return;
        }
      } else if (tile.connected) {
        // Mode / URL-only change with an existing key: just toggle the
        // saved metadata via a no-op "edit" by re-reading the key would
        // require crossing IPC for the full secret, which we deliberately
        // don't do. Tell the user to enter the key to confirm.
        setError("Enter your API key to confirm the change.");
        setRotating(true);
        return;
      }

      if (routingField) await setRoutingModel(tile.id, routingModel.trim());
      // A stored key isn't a working one: the router itself is asked.
      if (secret.trim()) {
        const t = await routers.testRouter(tile.id);
        if (!t.ok) {
          setError(`Connected, but ${tile.display_name} didn't accept the key${"error" in t && t.error ? `: ${t.error}` : "."}`);
          await onChanged();
          return;
        }
      }
      // Connected for the first time: the page may put it to use.
      if (!tile.connected) await onConnected?.(tile);
      collapseAndReset();
      await onChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  const disconnect = async (e: MouseEvent) => {
    stop(e);
    setSubmitting(true);
    setError(null);
    try {
      await routers.disconnect(tile.id);
      collapseAndReset();
      await onChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      data-testid={`router-card-${tag}-${tile.id}`}
      style={rowStyle}
      onClick={onRowClick}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
    >
      <div
        style={headerRow}
        role={expandable ? "button" : undefined}
        tabIndex={expandable ? 0 : undefined}
        aria-expanded={expandable ? expanded : undefined}
        onKeyDown={(e) => {
          if (!expandable) return;
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            onRowClick();
          }
        }}
      >
        <RouterLogo id={tile.id} name={tile.display_name} size={22} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
            <span style={nameStyle}>{tile.display_name}</span>
            {roles.map((r) => {
              const on = activeFor(r);
              return (
                <span key={r} style={on ? roleChipOn : roleChip} title={on ? "In use" : undefined}>
                  {on && (
                    <Check
                      size={10}
                      strokeWidth={3}
                      aria-label="Active"
                      data-testid={`router-active-check-${r}-${tile.id}`}
                    />
                  )}
                  {r === "decision" ? "Router" : "Gateway"}
                </span>
              );
            })}
          </div>
          <div style={{ ...descStyle, marginTop: 2 }}>{meta.summary ?? meta.description}</div>
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 10, flexShrink: 0 }}>
          {isImmortal ? (
            <span style={builtInTag}>Built in</span>
          ) : tile.connected ? (
            <ConnectionStatusPill status="connected" />
          ) : (
            needsSetup && (
              <span data-testid={`router-needs-setup-${tag}-${tile.id}`}>
                <ConnectionStatusPill status="needs_setup" label="Needs setup" />
              </span>
            )
          )}
          {expandable && (
            <ChevronRight
              size={15}
              aria-hidden
              style={{
                color: "var(--c-dim)",
                transform: expanded ? "rotate(90deg)" : undefined,
                transition: "transform 120ms ease",
              }}
            />
          )}
        </div>
      </div>

      {expanded && (
        <div
          data-testid={`router-form-${tag}-${tile.id}`}
          onClick={stop}
          style={{
            marginTop: 6,
            paddingTop: 12,
            borderTop: "1px solid var(--c-brd)",
            display: "flex",
            flexDirection: "column",
            gap: 12,
            cursor: "default",
          }}
        >
          {meta.summary && <div style={descStyle}>{meta.description}</div>}

          {meta.docsUrl && (
            <a
              href={meta.docsUrl}
              rel="noopener noreferrer"
              onClick={(e) => {
                stop(e);
                followLink(e, meta.docsUrl);
              }}
              style={{
                fontSize: 11.5,
                color: "#60a5fa",
                textDecoration: "none",
                display: "inline-flex",
                alignItems: "center",
                gap: 4,
              }}
            >
              Where to find your API key <ExternalLink size={11} />
            </a>
          )}

          {hasModeChoice && (
            <div>
              <span style={labelStyle}>Connection mode</span>
              <div
                style={segmentedWrap}
                role="radiogroup"
                aria-label="Connection mode"
              >
                {tile.modes.map((m) => {
                  const selected = mode === m;
                  return (
                    <button
                      key={m}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      onClick={(e) => {
                        stop(e);
                        if (!selected) changeMode(m);
                      }}
                      style={selected ? segmentBtnActive : segmentBtnBase}
                      data-testid={`router-mode-${tag}-${tile.id}-${m}`}
                    >
                      {m === "managed" ? "API" : "Local"}
                    </button>
                  );
                })}
              </div>
              <div
                style={{
                  fontSize: 11,
                  color: "var(--c-dim)",
                  marginTop: 6,
                  lineHeight: 1.5,
                }}
              >
                {mode === "managed"
                  ? meta.managedBaseUrl
                    ? `Uses the hosted API at ${meta.managedBaseUrl}. Provide your API key below.`
                    : "Uses the hosted API. Provide your API key below."
                  : "Self-hosted deployment. Provide the base URL of your instance + an API key."}
              </div>
            </div>
          )}

          {routingField && routingChoices && (
            <div>
              <span style={labelStyle}>{routingField.label}</span>
              <div
                style={segmentedWrap}
                role="radiogroup"
                aria-label={routingField.label}
              >
                {routingChoices.map((c) => {
                  const selected = routingModel === c.value;
                  return (
                    <button
                      key={c.value}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      onClick={(e) => {
                        stop(e);
                        if (!selected) setRoutingModelValue(c.value);
                      }}
                      style={selected ? segmentBtnActive : segmentBtnBase}
                      data-testid={`router-routing-model-${tag}-${tile.id}-${c.value}`}
                    >
                      {c.label}
                    </button>
                  );
                })}
              </div>
              <div style={{ fontSize: 11, color: "var(--c-dim)", marginTop: 6, lineHeight: 1.5 }}>
                {routingChoices.find((c) => c.value === routingModel)?.hint}
              </div>
            </div>
          )}

          {routingField && !routingChoices && (
            <div>
              <span style={labelStyle}>{routingField.label}</span>
              <input
                type="text"
                style={inputStyle}
                placeholder={routingField.placeholder}
                value={routingModel}
                onChange={(e) => setRoutingModelValue(e.target.value)}
                onClick={stop}
                data-testid={`router-routing-model-${tag}-${tile.id}`}
                autoComplete="off"
              />
              <div style={{ fontSize: 11, color: "var(--c-dim)", marginTop: 4, lineHeight: 1.4 }}>
                {routingField.hint}
              </div>
            </div>
          )}

          {needsUrl && (
            <div>
              <span style={labelStyle}>Base URL</span>
              <input
                type="text"
                style={inputStyle}
                placeholder={
                  tile.id === "litellm"
                    ? "http://localhost:4000"
                    : "https://router.your-domain.example"
                }
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                onClick={stop}
                data-testid={`router-baseurl-${tag}-${tile.id}`}
                autoComplete="off"
              />
            </div>
          )}

          <div>
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                marginBottom: 5,
              }}
            >
              <span style={{ ...labelStyle, marginBottom: 0 }}>API key</span>
              {tile.connected && keyPreview && !rotating && (
                <button
                  type="button"
                  style={{
                    ...ghostLink,
                    fontSize: 11,
                  }}
                  onClick={(e) => {
                    stop(e);
                    setRotating(true);
                  }}
                  data-testid={`router-rotate-${tag}-${tile.id}`}
                >
                  edit
                </button>
              )}
            </div>
            {tile.connected && keyPreview && !rotating ? (
              <div
                style={{
                  ...inputStyle,
                  display: "flex",
                  alignItems: "center",
                  color: "var(--c-low)",
                  fontFamily:
                    "ui-monospace, SFMono-Regular, Menlo, monospace",
                  letterSpacing: 0.5,
                }}
                data-testid={`router-key-preview-${tag}-${tile.id}`}
              >
                {keyPreview}
              </div>
            ) : (
              <input
                type="password"
                style={inputStyle}
                placeholder={
                  tile.connected
                    ? "Enter a new key to rotate (or leave blank to keep)"
                    : "••••••••••••••••••••"
                }
                value={secret}
                onChange={(e) => setSecret(e.target.value)}
                onClick={stop}
                data-testid={`router-secret-${tag}-${tile.id}`}
                autoComplete="off"
                autoFocus
              />
            )}
          </div>

          {error && (
            <div style={{ fontSize: 11.5, color: "#fca5a5" }}>{error}</div>
          )}

          <div
            style={{
              display: "flex",
              gap: 8,
              justifyContent: "flex-end",
              alignItems: "center",
              flexWrap: "wrap",
            }}
          >
            {tile.connected && (
              <button
                type="button"
                style={{ ...ghostLink, marginRight: "auto" }}
                onClick={disconnect}
                disabled={submitting}
                data-testid={`router-disconnect-${tag}-${tile.id}`}
              >
                Disconnect
              </button>
            )}
            <button
              type="button"
              style={secondaryBtn}
              onClick={(e) => {
                stop(e);
                collapseAndReset();
              }}
              disabled={submitting}
            >
              Cancel
            </button>
            <button
              type="button"
              style={{
                ...primaryBtn,
                opacity: submitting ? 0.55 : 1,
                cursor: submitting ? "not-allowed" : "pointer",
              }}
              disabled={submitting}
              onClick={submit}
              data-testid={`router-save-${tag}-${tile.id}`}
            >
              {submitting ? "Connecting…" : tile.connected ? "Save" : "Connect"}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
