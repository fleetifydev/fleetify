/**
 * Three-column model picker shared between the session toolbar
 * (Pick-folder-adjacent chip) and the chat composer (Routing-adjacent
 * chip). Columns: Providers | Models | Effort.
 *
 * Selection callbacks DO NOT close the menu. The caller passes an
 * onClose handler that this component fires on outside click / Escape.
 *
 * Effort column is rendered disabled when the active model's
 * `supports_effort` is false. The catalog ships the flag per-entry.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { Check, ChevronDown } from "lucide-react";
import { ProviderLogo } from "@/components/ui/provider-logo";
import type { PickerGroup, PickerModel } from "@/lib/picker-groups";
import { resolveDispatchTool } from "@/lib/picker-groups";

export type Effort = "low" | "medium" | "high" | "extra_high" | "max" | "ultra_code";

/** Map capability level ids (xhigh, etc.) to their display labels.
 *  Falls back to capitalizing the raw level for values not in this table. */
const EFFORT_LABELS: Record<string, string> = {
  minimal: "Minimal",
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra high",
  max: "Max",
  ultra_code: "Ultracode",
};

/** Translate a capability level id to the session's effort vocabulary. */
const capToSession = (lvl: string): string => (lvl === "xhigh" ? "extra_high" : lvl);
/** Translate the session's effort vocabulary back to a capability level id. */
const sessionToCap = (e: string): string => (e === "extra_high" ? "xhigh" : e);

export interface UnifiedModelPickerProps {
  /** Active catalog provider id (e.g. "claude-code", "perplexity"). For
   *  Perplexity Agent brand splits the picker still highlights the
   *  source-provider row matching this value AND the brand-split row
   *  whose models include the active `model`. */
  tool: string;
  model: string | null;
  effort: Effort;
  groups: PickerGroup[];
  onPickModel: (groupId: string, modelId: string) => void;
  onPickEffort: (effort: Effort) => void;
  onClose: () => void;
  /** Set when the session can't move to another provider: every provider
   *  but its own is disabled, with this text as the tooltip that says why.
   *  The models of its own provider stay pickable. */
  providerLock?: string;
  /** Determines which edge the popover sits flush against. */
  anchor: "top" | "bottom";
  /** Horizontal edge the popover pins to within its positioned ancestor.
   *  "left" (default) → `left: 0`, the composer's far-left open. "right" →
   *  `right: 0` so the menu hangs under a right-aligned trigger (Settings →
   *  Providers → Sessions Default). */
  align?: "left" | "right";
  /** Context-window usage — shown as a bar at the foot of the picker
   *  (moved here from the toolbar). All optional; the bar hides when
   *  there's nothing to show. */
  contextPercent?: number;
  contextUsedTokens?: number;
  contextMaxTokens?: number;
  /** Auto only: what the last message was routed to, as display text. */
  autoRouted?: { model: string; agent: string; effort: string; requested?: string };
}

/** Auto asks every routed model for the session's effort; each agent then
 *  runs the nearest level it has. So Auto offers the whole ladder. */
const AUTO_LEVELS = ["low", "medium", "high", "xhigh", "max", "ultra_code"];

export function UnifiedModelPicker({
  tool,
  model,
  effort,
  groups,
  onPickModel,
  onPickEffort,
  onClose,
  providerLock,
  anchor,
  align = "left",
  contextPercent = 0,
  contextUsedTokens,
  contextMaxTokens,
  autoRouted,
}: UnifiedModelPickerProps) {
  // Open on what is selected now. Auto first: its "auto" sentinel is also
  // GitHub Copilot's own `auto` model id, which used to open Copilot. Then
  // the session's own provider, when it lists the model (several agents
  // share ids), and only then any group that lists it.
  const initialGroupId = useMemo(() => {
    if (tool === "auto" && groups.some((g) => g.id === "auto")) return "auto";
    const ownsModel = (g: PickerGroup) => !!model && g.models.some((m) => m.id === model);
    const own = groups.find((g) => resolveDispatchTool(g.id) === tool && ownsModel(g));
    if (own) return own.id;
    const containing = groups.find(ownsModel);
    if (containing) return containing.id;
    const direct = groups.find((g) => g.id === tool);
    if (direct) return direct.id;
    return groups[0]?.id ?? "";
  }, [groups, tool, model]);

  const [activeGroupId, setActiveGroupId] = useState(initialGroupId);
  const visibleGroup = groups.find((g) => g.id === activeGroupId) ?? groups[0];
  // Under a provider lock, a group the session would have to change provider
  // for. Its rail row can't be opened and its models can't be picked.
  const lockedOut = (g: PickerGroup): boolean =>
    providerLock !== undefined && (g.id === "auto" ? tool !== "auto" : resolveDispatchTool(g.id) !== tool);
  const visibleGroupLocked = !!visibleGroup && lockedOut(visibleGroup);
  // Search query for the Models column — only surfaced for `searchable`
  // groups (e.g. OpenRouter's large live catalog). Reset on rail change.
  const [modelQuery, setModelQuery] = useState("");
  // Selected provider for groups that carry a provider dropdown (Hermes).
  // null when the active group has no providers.
  const [activeProvider, setActiveProvider] = useState<string | null>(null);
  // Whether the provider dropdown (above the models) is open.
  const [providerMenuOpen, setProviderMenuOpen] = useState(false);

  const rootRef = useRef<HTMLDivElement | null>(null);
  // Hover switches the models column only once the pointer has really moved
  // inside the picker. It opens under a pointer that is still travelling from
  // the chip, and a row it crossed used to take over the column.
  const railArmed = useRef(false);
  useEffect(() => {
    const t = window.setTimeout(() => { railArmed.current = true; }, 350);
    return () => window.clearTimeout(t);
  }, []);

  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      const target = e.target as Element | null;
      // Ignore clicks on the trigger chip — otherwise clicking it while the
      // picker is OPEN races: this handler closes the picker, then the
      // trigger's own onClick toggles it back open ("won't close" bug). By
      // skipping the trigger here, the trigger's onClick alone owns the
      // toggle and a second click closes it cleanly.
      if (target?.closest?.("[data-model-trigger]")) return;
      if (!rootRef.current?.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // Claim the key so closing this does nothing else: no stop, no back
      // to Fleet, no permission deny. This document listener runs before
      // those window ones.
      claimEscape(e);
      onClose();
    };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("keydown", onKey);
    };
  }, [onClose]);

  const activeModel: PickerModel | undefined = useMemo(() => {
    if (!model) return undefined;
    for (const g of groups) {
      const m = g.models.find((mm) => mm.id === model);
      if (m) return m;
    }
    return undefined;
  }, [groups, model]);
  const isAuto = tool === "auto";
  const eff = isAuto
    ? { kind: "levels" as const, levels: AUTO_LEVELS }
    : (activeModel?.effort ?? { kind: "none" as const });
  // Effort levels are catalog-driven: the backend catalog ships each model's
  // ladder verbatim (e.g. Opus → low·medium·high·xhigh·max·ultra_code), so the
  // picker renders exactly what the catalog provides — no client-side tiers.
  // `max` and `ultra_code` still get their animated treatment below, keyed on
  // the level id, whenever the catalog includes them.
  const levels = (eff.kind === "levels" || eff.kind === "thinking_level") ? eff.levels : [];
  const effortEnabled = levels.length > 0;

  // Clear the filter whenever the active provider rail changes so switching
  // from OpenRouter back to a curated provider doesn't carry a stale query.
  useEffect(() => {
    setModelQuery("");
    setProviderMenuOpen(false);
  }, [activeGroupId]);

  // Default the provider chip selection (Hermes) to the active model's provider
  // when it belongs to this group, else the first provider. Keyed on a stable
  // provider-id string so it re-runs on rail / model / provider-set changes —
  // not on every render (visibleGroup is a fresh ref each time).
  const providerKey = (visibleGroup?.providers ?? []).map((p) => p.id).join(",");
  useEffect(() => {
    const provs = visibleGroup?.providers;
    const first = provs?.[0];
    if (!provs || !first) {
      setActiveProvider(null);
      return;
    }
    let next = first.id;
    if (model) {
      const i = model.indexOf(":");
      if (i > 0) {
        const slug = model.slice(0, i);
        if (provs.some((p) => p.id === slug)) next = slug;
      }
    }
    setActiveProvider(next);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeGroupId, model, providerKey]);

  const shownModels = useMemo(() => {
    let all = visibleGroup?.models ?? [];
    // Provider chip filter (Hermes): narrow to the selected provider's models
    // (ids are `provider:model`).
    if (visibleGroup?.providers && visibleGroup.providers.length > 0 && activeProvider) {
      all = all.filter((m) => {
        const i = m.id.indexOf(":");
        return i > 0 && m.id.slice(0, i) === activeProvider;
      });
    }
    const q = modelQuery.trim().toLowerCase();
    if (!visibleGroup?.searchable || !q) return all;
    return all.filter(
      (m) => m.label.toLowerCase().includes(q) || m.id.toLowerCase().includes(q),
    );
  }, [visibleGroup, modelQuery, activeProvider]);

  const railRows = useMemo(() => {
    const rows: Array<{ kind: "divider" } | { kind: "row"; group: PickerGroup }> = [];
    let lastCategory: "cli" | "http" | "ppx-agent" | null = null;
    for (const g of groups) {
      const cat: "cli" | "http" | "ppx-agent" = g.id.startsWith("perplexity:")
        ? "ppx-agent"
        : isCliId(g.id)
          ? "cli"
          : "http";
      if (lastCategory && cat !== lastCategory) rows.push({ kind: "divider" });
      rows.push({ kind: "row", group: g });
      lastCategory = cat;
    }
    return rows;
  }, [groups]);

  return (
    <div
      ref={rootRef}
      role="menu"
      style={{
        position: "absolute",
        ...(anchor === "bottom"
          ? { bottom: "calc(100% + 6px)" }
          : { top: "calc(100% + 6px)" }),
        ...(align === "right" ? { right: 0 } : { left: 0 }),
        zIndex: 60,
        display: "flex",
        flexDirection: "column",
        background: "var(--popover, #1a1a1a)",
        border: "1px solid var(--c-brd, rgba(255,255,255,0.10))",
        borderRadius: 7,
        boxShadow:
          anchor === "bottom"
            ? "0 -14px 36px rgba(0,0,0,0.45)"
            : "0 14px 36px rgba(0,0,0,0.45)",
        animation: "fleet-popover-up 0.14s ease-out both",
        overflow: "hidden",
        textAlign: "left",
        maxWidth: "calc(100vw - 32px)",
      }}
    >
      {/* Columns row */}
      <div style={{ display: "flex" }}>
      {/* Providers column */}
      <div
        style={{
          display: "flex",
          flexDirection: "column",
          padding: 4,
          width: 152,
          height: 272,
          overflowY: "auto",
          borderRight: "1px solid var(--c-brd, rgba(255,255,255,0.08))",
        }}
      >
        <SectionHeader>Providers</SectionHeader>
        {railRows.map((row, idx) => {
          if (row.kind === "divider") {
            return (
              <div
                key={`div-${idx}`}
                data-rail-divider="true"
                style={{
                  height: 1,
                  background: "var(--c-brd, rgba(255,255,255,0.08))",
                  margin: "4px 6px",
                }}
              />
            );
          }
          const g = row.group;
          const isHovered = g.id === activeGroupId;
          // The "auto" row is a one-click action (no model sub-list): it's
          // active whenever the session is in Auto mode, and clicking it
          // selects Auto directly instead of just switching the column.
          const isAuto = g.id === "auto";
          const isActiveProvider = isAuto
            ? model === "auto" || tool === "auto"
            : resolveDispatchTool(g.id) === tool && g.models.some((m) => m.id === model);
          const locked = lockedOut(g);
          return (
            <button
              key={g.id}
              disabled={locked}
              title={locked ? providerLock : undefined}
              onMouseEnter={locked ? undefined : () => { if (railArmed.current) setActiveGroupId(g.id); }}
              onFocus={locked ? undefined : () => setActiveGroupId(g.id)}
              onClick={locked ? undefined : () => (isAuto ? onPickModel("auto", "auto") : setActiveGroupId(g.id))}
              style={{
                display: "flex",
                alignItems: "center",
                gap: 9,
                width: "100%",
                textAlign: "left",
                padding: "4px 9px",
                background: isHovered ? "var(--c-srf, rgba(255,255,255,0.06))" : "transparent",
                border: "none",
                outline: "none",
                cursor: locked ? "not-allowed" : "pointer",
                opacity: locked ? 0.4 : 1,
                borderRadius: 5,
                // `--c-fg` is never defined in globals.css — the literal
                // fallback `#e6e6e6` made provider names invisible on
                // the light-theme white popover. Route through `--c-high`
                // which IS themed (dark text in light, light text in dark).
                color: "var(--c-high)",
                fontFamily: "var(--font-sans)",
                fontSize: 12,
                fontWeight: isActiveProvider ? 600 : 500,
              }}
            >
              <ProviderLogo tool={resolveDispatchTool(g.id)} size={12} />
              <div style={{ flex: 1, minWidth: 0 }}>
                <div style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                  {g.label}
                </div>
                {g.subtitle && (
                  <div style={{ fontSize: 10, color: "var(--c-dim, #7a7a7a)" }}>{g.subtitle}</div>
                )}
              </div>
              {isActiveProvider && (
                <span
                  style={{
                    width: 5,
                    height: 5,
                    borderRadius: "50%",
                    background: "var(--c-high)",
                    flexShrink: 0,
                  }}
                />
              )}
            </button>
          );
        })}
      </div>

      {/* Models column */}
      <div
        style={{
          display: "flex",
          flexDirection: "column",
          padding: 4,
          width: 222,
          height: 272,
          borderRight: "1px solid var(--c-brd, rgba(255,255,255,0.08))",
        }}
      >
        <SectionHeader>Models</SectionHeader>
        {visibleGroup?.providers && visibleGroup.providers.length > 0 && (
          <div style={{ position: "relative", padding: "0 6px 6px" }}>
            <button
              aria-haspopup="listbox"
              aria-expanded={providerMenuOpen}
              onClick={() => setProviderMenuOpen((o) => !o)}
              onMouseDown={(e) => e.preventDefault()}
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 6,
                width: "100%",
                padding: "5px 9px",
                background: "var(--c-srf, rgba(255,255,255,0.06))",
                border: "1px solid var(--c-brd, rgba(255,255,255,0.12))",
                borderRadius: 6,
                color: "var(--c-high)",
                fontFamily: "var(--font-sans)",
                fontSize: 11.5,
                fontWeight: 500,
                cursor: "pointer",
                outline: "none",
              }}
            >
              <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                {visibleGroup.providers.find((p) => p.id === activeProvider)?.label ??
                  visibleGroup.providers[0]?.label ??
                  "Provider"}
              </span>
              <ChevronDown
                size={13}
                style={{
                  flexShrink: 0,
                  opacity: 0.6,
                  transform: providerMenuOpen ? "rotate(180deg)" : "none",
                  transition: "transform 0.12s ease",
                }}
              />
            </button>
            {providerMenuOpen && (
              <div
                role="listbox"
                aria-label="Provider"
                style={{
                  position: "absolute",
                  top: "calc(100% + 2px)",
                  left: 6,
                  right: 6,
                  zIndex: 5,
                  background: "var(--popover, #1a1a1a)",
                  border: "1px solid var(--c-brd, rgba(255,255,255,0.14))",
                  borderRadius: 6,
                  boxShadow: "0 10px 24px rgba(0,0,0,0.45)",
                  overflow: "hidden auto",
                  maxHeight: 220,
                }}
              >
                {visibleGroup.providers.map((p) => {
                  const isActive = activeProvider === p.id;
                  return (
                    <button
                      key={p.id}
                      role="option"
                      aria-selected={isActive}
                      onClick={() => {
                        setActiveProvider(p.id);
                        setProviderMenuOpen(false);
                      }}
                      onMouseDown={(e) => e.preventDefault()}
                      style={{
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        width: "100%",
                        padding: "6px 9px",
                        background: isActive ? "var(--c-srf, rgba(255,255,255,0.10))" : "transparent",
                        border: "none",
                        color: isActive ? "var(--c-high)" : "var(--c-low)",
                        fontFamily: "var(--font-sans)",
                        fontSize: 11.5,
                        fontWeight: isActive ? 600 : 400,
                        cursor: "pointer",
                        textAlign: "left",
                        outline: "none",
                      }}
                      onMouseEnter={(e) => {
                        if (!isActive) e.currentTarget.style.background = "var(--c-srf, rgba(255,255,255,0.06))";
                      }}
                      onMouseLeave={(e) => {
                        if (!isActive) e.currentTarget.style.background = "transparent";
                      }}
                    >
                      <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {p.label}
                      </span>
                      {isActive && <Check size={10} style={{ color: "var(--c-dim, #9a9a9a)", flexShrink: 0 }} />}
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        )}
        {visibleGroup?.searchable && (
          <input
            autoFocus
            value={modelQuery}
            onChange={(e) => setModelQuery(e.target.value)}
            onKeyDown={(e) => {
              // Let Escape bubble to the menu's close handler; keep every
              // other key local so typing a query never trips app shortcuts.
              if (e.key !== "Escape") e.stopPropagation();
            }}
            placeholder="Search models…"
            aria-label="Search models"
            style={{
              margin: "0 6px 6px",
              padding: "5px 8px",
              fontSize: 12,
              color: "var(--c-high)",
              background: "var(--c-srf, rgba(255,255,255,0.06))",
              border: "1px solid var(--c-brd, rgba(255,255,255,0.10))",
              borderRadius: 6,
              outline: "none",
              fontFamily: "var(--font-sans)",
            }}
          />
        )}
        <div style={{ flex: 1, overflowY: "auto" }}>
          {shownModels.map((m) => {
            // Auto's "auto" sentinel is not Copilot's own `auto` model.
            const active = model === m.id && !(tool === "auto" && visibleGroup?.id !== "auto");
            // Catalog-retired (`active: false`) models stay listed but are shown
            // greyed + non-clickable; the picker is the one place they remain
            // visible. Dispatch is gated separately (resolveSessionModel).
            const retired = m.active === false;
            // The picker can open on another provider's models when the
            // session's own isn't in the catalog yet. Under a provider lock
            // those are shown and can't be picked.
            const off = retired || visibleGroupLocked;
            return (
              <button
                key={m.id}
                role="option"
                aria-selected={active}
                aria-disabled={off}
                disabled={off}
                aria-label={m.label}
                title={retired ? "Retired — no longer available" : visibleGroupLocked ? providerLock : undefined}
                onClick={off ? undefined : () => visibleGroup && onPickModel(visibleGroup.id, m.id)}
                onMouseDown={(e) => e.preventDefault()}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  width: "100%",
                  padding: "4px 9px",
                  background: active ? "var(--c-srf, rgba(255,255,255,0.10))" : "transparent",
                  border: "none",
                  cursor: off ? "not-allowed" : "pointer",
                  textAlign: "left",
                  outline: "none",
                  borderRadius: 5,
                  opacity: off ? 0.4 : 1,
                }}
                onMouseEnter={(e) => {
                  if (!active && !off) e.currentTarget.style.background = "var(--c-srf, rgba(255,255,255,0.06))";
                }}
                onMouseLeave={(e) => {
                  if (!active && !off) e.currentTarget.style.background = "transparent";
                }}
              >
                <span
                  style={{
                    fontSize: 12,
                    color: active ? "var(--c-high, #ffffff)" : "var(--c-low, #c0c0c0)",
                    fontWeight: active ? 500 : 400,
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                  }}
                >
                  {m.label}
                </span>
                <span style={{ display: "flex", alignItems: "center", gap: 7, flexShrink: 0 }}>
                  {m.ctx && (
                    <span style={{ fontSize: 10, color: "var(--c-ghost, #6a6a6a)", fontFamily: "var(--font-mono)" }}>
                      {m.ctx}
                    </span>
                  )}
                  {active && <Check size={10} style={{ color: "var(--c-dim, #9a9a9a)" }} />}
                </span>
              </button>
            );
          })}
          {visibleGroup?.searchable && shownModels.length === 0 && (
            <div style={{ padding: "8px 10px", fontSize: 11.5, color: "var(--c-dim, #7a7a7a)" }}>
              No models match “{modelQuery.trim()}”.
            </div>
          )}
          {visibleGroup?.id === "auto" && (
            <div style={{ padding: "10px 12px", fontSize: 12, color: "var(--c-low)", lineHeight: 1.5 }}>
              Fleetify routes each message to the best model automatically (Not
              Diamond). Pick a provider on the left to choose a model yourself.
              {autoRouted && (
                <div style={{ marginTop: 10, color: "var(--c-mid, var(--c-low))" }}>
                  <div style={{ fontSize: 10.5, textTransform: "uppercase", letterSpacing: 0.4, color: "var(--c-dim)" }}>
                    Last message
                  </div>
                  <div style={{ color: "var(--c-high)", fontWeight: 500 }}>{autoRouted.model}</div>
                  <div>{autoRouted.agent} · effort {autoRouted.effort}</div>
                  {autoRouted.requested && autoRouted.requested !== autoRouted.effort && (
                    <div style={{ fontSize: 11, color: "var(--c-dim)" }}>
                      Asked for {autoRouted.requested}; this model runs {autoRouted.effort}.
                    </div>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      </div>

      {/* Effort column */}
      <div
        style={{
          display: "flex",
          flexDirection: "column",
          padding: 4,
          width: 122,
          height: 272,
          opacity: effortEnabled ? 1 : 0.4,
          pointerEvents: effortEnabled ? "auto" : "none",
        }}
        title={effortEnabled ? undefined : "This model has no reasoning effort control"}
      >
        <SectionHeader>Effort</SectionHeader>
        {levels.map((level) => {
          const active = sessionToCap(effort) === level;
          const label = EFFORT_LABELS[level] ?? (level.charAt(0).toUpperCase() + level.slice(1));
          return (
            <button
              key={level}
              disabled={!effortEnabled}
              onClick={() => onPickEffort(capToSession(level) as Effort)}
              onMouseDown={(ev) => ev.preventDefault()}
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                width: "100%",
                padding: "4px 9px",
                background: active ? "var(--c-srf, rgba(255,255,255,0.10))" : "transparent",
                border: "none",
                cursor: effortEnabled ? "pointer" : "default",
                textAlign: "left",
                outline: "none",
                borderRadius: 5,
              }}
              onMouseEnter={(ev) => {
                if (effortEnabled && !active)
                  ev.currentTarget.style.background = "var(--c-srf, rgba(255,255,255,0.06))";
              }}
              onMouseLeave={(ev) => {
                if (effortEnabled && !active) ev.currentTarget.style.background = "transparent";
              }}
            >
              <span
                className={/* "max" RGB animation removed (kaldırıldı) — was: level === "max" ? "effort-rgb" : */ level === "ultra_code" ? "effort-ultra" : undefined}
                style={{
                  fontSize: 12,
                  // Only ULTRA CODE (purple) owns its text fill via the class.
                  // "max" RGB animation removed → it renders with the normal color.
                  // Was: color: (level === "max" || level === "ultra_code") ? undefined : …
                  color: level === "ultra_code"
                    ? undefined
                    : active ? "var(--c-high, #ffffff)" : "var(--c-low, #c0c0c0)",
                  fontWeight: active ? 500 : 400,
                }}
              >
                {label}
              </span>
              {active && <Check size={10} style={{ color: "var(--c-dim, #9a9a9a)" }} />}
            </button>
          );
        })}
      </div>
      </div>

      {/* Context-window footer — moved here from the toolbar. Shows the
          conversation's token usage as a thin bar + numbers; hidden when
          there's nothing to report yet (fresh session). */}
      {(() => {
        const used = contextUsedTokens ?? 0;
        const max = contextMaxTokens ?? 0;
        const ratio = max > 0 ? Math.min(1, used / max) : Math.min(1, contextPercent);
        if (used <= 0 && contextPercent <= 0) return null;
        // 1M windows read "1M" (as in the model list above), not "1000k"
        const fmt = (n: number) =>
          n >= 1_000_000 ? `${Number((n / 1_000_000).toFixed(1))}M`
          : n >= 1000 ? `${(n / 1000).toFixed(n >= 10000 ? 0 : 1)}k`
          : String(n);
        const pctNum = Math.round(ratio * 100);
        const barColor = ratio > 0.9 ? "rgb(216,110,118)" : ratio > 0.7 ? "rgb(210,170,90)" : "rgb(64,180,120)";
        return (
          <div style={{
            borderTop: "1px solid var(--c-brd, rgba(255,255,255,0.08))",
            padding: "8px 11px 9px",
            display: "flex", flexDirection: "column", gap: 6,
          }}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
              <span style={{ fontSize: 10, fontWeight: 500, letterSpacing: 0.3, textTransform: "uppercase", color: "var(--c-dim)" }}>
                Context window
              </span>
              <span style={{ fontSize: 11, color: "var(--c-low)", fontFamily: "var(--font-mono)" }}>
                {max > 0 ? `${fmt(used)} / ${fmt(max)}` : `${pctNum}%`}
                <span style={{ color: "var(--c-dim)", marginLeft: 6 }}>{pctNum}%</span>
              </span>
            </div>
            <div style={{ height: 4, borderRadius: 2, background: "rgba(var(--fg-rgb),0.08)", overflow: "hidden" }}>
              <div style={{ width: `${pctNum}%`, height: "100%", background: barColor, borderRadius: 2, transition: "width 0.3s" }} />
            </div>
          </div>
        );
      })()}
    </div>
  );
}

function SectionHeader({ children }: { children: React.ReactNode }) {
  return (
    <div
      style={{
        padding: "3px 9px 4px",
        fontSize: 10,
        fontWeight: 500,
        letterSpacing: 0.3,
        textTransform: "uppercase",
        color: "var(--c-dim, #7a7a7a)",
      }}
    >
      {children}
    </div>
  );
}

// Every CLI-agent group id (catalog `kind: cli`). Drives the rail's
// category grouping: all CLI agents share one block, so the divider only
// falls between CLI and the HTTP/API rail — NOT between, say, Kimi and
// GitHub Copilot. Must stay in sync with the CLI ProviderSpecs in the
// backend catalog; a missing id here mis-buckets that agent as HTTP and
// splits it off below the divider.
const CLI_IDS = new Set([
  "claude-code",
  "codex-cli",
  "kimi-code",
  "opencode",
  "cursor-cli",
  "github-copilot",
  "grok-build",
  "hermes-agent",
  "antigravity-cli",
  "antigravity-sdk",
  "kilo-cli",
  "cline-cli",
  "qwen-code",
  "goose",
  "kiro-cli",
  "oh-my-pi",
  "pi-agent",
  "openclaw",
]);
function isCliId(id: string): boolean {
  return CLI_IDS.has(id);
}
