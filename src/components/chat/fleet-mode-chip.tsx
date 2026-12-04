import { useState, useRef, useEffect } from "react";
import { ChevronDown, Check, ShieldAlert } from "lucide-react";
import { useFleetStore, type FleetMode } from "@/stores/fleet-store";
import { getFleetAgentMode, setFleetAgentMode, type FleetAgentMode } from "@/lib/api";
import { capture } from "@/lib/posthog";
import { LogoMark } from "@/components/brand/logo-mark";
import { fleetModeMeta } from "./fleet-mode-meta";
import { ComposerDropMenu } from "./composer-drop-menu";

const MODES: FleetMode[] = ["manual", "refine-only", "copilot", "auto"];

/** How the agents Fleet starts run (backend `fleet_agent_mode`). */
const AGENT_MODES: { mode: FleetAgentMode; label: string; hint: string; color: string }[] = [
  { mode: "ask", label: "Ask first", hint: "each agent asks before it edits or runs a command", color: "rgba(96,165,250,0.95)" },
  { mode: "full", label: "Full access", hint: "agents run without asking; Fleet may task full-access agents", color: "rgba(245,158,11,0.95)" },
];

/**
 * FleetModeChip — compact in-box composer chip that opens an upward
 * dropdown to pick the Fleet mode (Manual / Refine only / Co-pilot /
 * Auto). Lives in the toolbar next to the model picker so Fleet mode +
 * model read as one status cluster. Fleet-hub only.
 *
 * The hub (controlCenter) drives the global mode; a bound session drives
 * its own per-session mode — the same contract the former FleetModeRow
 * exposed, now folded into a single chip + dropdown.
 */
export function FleetModeChip({
  sessionId,
  controlCenter,
}: {
  sessionId: string | null;
  controlCenter: boolean;
}) {
  const [open, setOpen] = useState(false);
  const btnRef = useRef<HTMLButtonElement>(null);

  const globalMode = useFleetStore(s => s.globalMode);
  const setGlobalMode = useFleetStore(s => s.setGlobalMode);
  const sessionMode = useFleetStore(s =>
    sessionId ? s.getSession(sessionId).mode : ("manual" as FleetMode),
  );
  const setMode = useFleetStore(s => s.setMode);

  const active = controlCenter ? globalMode : sessionMode;
  const activeMeta = fleetModeMeta(active);

  // The hub also picks how the agents Fleet starts run. Read when the chip
  // mounts and each time the menu opens, as another window may change it.
  const [agentMode, setAgentMode] = useState<FleetAgentMode | null>(null);
  useEffect(() => {
    if (!controlCenter) return;
    let gone = false;
    getFleetAgentMode()
      .then(m => { if (!gone) setAgentMode(m); })
      .catch(() => { /* the menu shows no pick until it loads */ });
    return () => { gone = true; };
  }, [controlCenter, open]);
  const pickAgentMode = (m: FleetAgentMode) => {
    const before = agentMode;
    setAgentMode(m);
    setFleetAgentMode(m).catch(() => setAgentMode(before));
    if (m !== before) capture("fleet_agent_mode_changed", { mode: m, previous_mode: before });
  };

  const pick = (m: FleetMode) => {
    if (m !== active) {
      capture("fleet_mode_changed", {
        mode: m,
        previous_mode: active,
        scope: controlCenter ? "fleet" : "session",
      });
    }
    if (controlCenter) setGlobalMode(m);
    else if (sessionId) setMode(sessionId, m);
    setOpen(false);
  };

  return (
    <div style={{ position: "relative", flexShrink: 0 }}>
      {/* Trigger — same chip face as ModelChip (leading glyph + label +
          chevron) so the two sit side by side as one status cluster. The
          label takes the active mode's colour (Manual stays calm/neutral
          since it means "Fleet off"). */}
      <button
        ref={btnRef}
        data-testid="fleet-mode-trigger"
        aria-label={`Fleet mode: ${activeMeta.label}`}
        title="Fleet mode"
        onClick={() => setOpen(o => !o)}
        onMouseDown={e => e.preventDefault()}
        style={{
          display: "flex", alignItems: "center", gap: 5,
          padding: "2px 7px", borderRadius: 5, border: "none", cursor: "pointer",
          background: open ? "var(--c-srf2)" : "none",
          fontSize: 12, fontFamily: "var(--font-sans)",
          transition: "background 0.12s", outline: "none",
        }}
        onMouseEnter={e => { if (!open) e.currentTarget.style.background = "var(--c-srf)"; }}
        onMouseLeave={e => { if (!open) e.currentTarget.style.background = "none"; }}
      >
        <LogoMark size={11} style={{ flexShrink: 0 }} />
        <span style={{
          color: active === "manual" ? "var(--c-med)" : activeMeta.color,
          fontWeight: 500,
        }}>
          {activeMeta.label}
        </span>
        {controlCenter && agentMode === "full" && (
          <span title="Fleet's agents start with full access" style={{ display: "flex" }}>
            <ShieldAlert size={10} strokeWidth={2.2} style={{ color: "rgba(245,158,11,0.95)", flexShrink: 0 }} />
          </span>
        )}
        <ChevronDown
          size={9}
          strokeWidth={2}
          style={{
            color: "var(--c-low)",
            transform: open ? "rotate(180deg)" : "none",
            transition: "transform 0.15s",
          }}
        />
      </button>

      <ComposerDropMenu
        anchorRef={btnRef}
        open={open}
        onClose={() => setOpen(false)}
        role="listbox"
        ariaLabel="Fleet mode"
        style={{
          minWidth: 234,
          background: "var(--popover, #161616)",
          border: "1px solid var(--c-brd)",
          borderRadius: 8,
          padding: 3,
          boxShadow: "0 -8px 28px rgba(0,0,0,0.42)",
          fontFamily: "var(--font-sans)",
          animation: "fleet-popover-up 0.14s ease-out both",
        }}
      >
          {/* Section label — same hairline-quiet header the other toolbar
              popovers use, with the Fleet glyph for identity. */}
          <div style={{
            padding: "4px 8px 5px",
            fontSize: 10, fontWeight: 600,
            letterSpacing: 0.3, textTransform: "uppercase",
            color: "var(--c-dim)",
            display: "flex", alignItems: "center", gap: 6,
          }}>
            <LogoMark size={10} style={{ flexShrink: 0 }} />
            Fleet mode
          </div>

          {MODES.map(m => {
            const meta = fleetModeMeta(m);
            const on = m === active;
            return (
              <button
                key={m}
                role="option"
                aria-selected={on}
                data-testid={`fleet-mode-opt-${m}`}
                onClick={() => pick(m)}
                onMouseDown={e => e.preventDefault()}
                style={{
                  display: "flex", alignItems: "center", gap: 9,
                  width: "100%", padding: "5px 8px",
                  background: on ? "rgba(var(--fg-rgb),0.06)" : "transparent",
                  border: "none", outline: "none", cursor: "pointer",
                  borderRadius: 5, textAlign: "left", fontFamily: "inherit",
                  transition: "background 0.1s",
                }}
                onMouseEnter={e => { if (!on) (e.currentTarget as HTMLButtonElement).style.background = "rgba(var(--fg-rgb),0.04)"; }}
                onMouseLeave={e => { if (!on) (e.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
              >
                {/* Mode colour dot — glows when active, giving the menu a
                    quiet "live state" read without shouting. */}
                <span
                  aria-hidden
                  style={{
                    width: 7, height: 7, borderRadius: "50%", flexShrink: 0,
                    background: meta.color,
                    boxShadow: on ? `0 0 6px ${meta.color}` : "none",
                    transition: "box-shadow 0.15s",
                  }}
                />
                <span style={{ display: "flex", flexDirection: "column", gap: 1, flex: 1, minWidth: 0 }}>
                  <span style={{
                    fontSize: 12.5,
                    fontWeight: on ? 600 : 500,
                    color: on ? "var(--c-high)" : "var(--c-med)",
                  }}>
                    {meta.label}
                  </span>
                  <span style={{ fontSize: 10.5, color: "var(--c-dim)", lineHeight: 1.2 }}>
                    {meta.hint}
                  </span>
                </span>
                {on && <Check size={11} strokeWidth={2.2} style={{ color: "var(--c-low)", flexShrink: 0 }} />}
              </button>
            );
          })}

          {/* How the agents Fleet starts run. Hub only: it is one choice for
              the whole fleet, kept by the backend. */}
          {controlCenter && (
            <>
              <div style={{ height: 1, margin: "4px 6px", background: "var(--c-brd)" }} />
              <div style={{
                padding: "4px 8px 5px",
                fontSize: 10, fontWeight: 600,
                letterSpacing: 0.3, textTransform: "uppercase",
                color: "var(--c-dim)",
              }}>
                Agents Fleet starts
              </div>
              {AGENT_MODES.map(a => {
                const on = a.mode === agentMode;
                return (
                  <button
                    key={a.mode}
                    role="option"
                    aria-selected={on}
                    data-testid={`fleet-agent-mode-opt-${a.mode}`}
                    onClick={() => pickAgentMode(a.mode)}
                    onMouseDown={e => e.preventDefault()}
                    style={{
                      display: "flex", alignItems: "center", gap: 9,
                      width: "100%", padding: "5px 8px",
                      background: on ? "rgba(var(--fg-rgb),0.06)" : "transparent",
                      border: "none", outline: "none", cursor: "pointer",
                      borderRadius: 5, textAlign: "left", fontFamily: "inherit",
                      transition: "background 0.1s",
                    }}
                    onMouseEnter={e => { if (!on) (e.currentTarget as HTMLButtonElement).style.background = "rgba(var(--fg-rgb),0.04)"; }}
                    onMouseLeave={e => { if (!on) (e.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
                  >
                    <span
                      aria-hidden
                      style={{
                        width: 7, height: 7, borderRadius: "50%", flexShrink: 0,
                        background: a.color,
                        boxShadow: on ? `0 0 6px ${a.color}` : "none",
                        transition: "box-shadow 0.15s",
                      }}
                    />
                    <span style={{ display: "flex", flexDirection: "column", gap: 1, flex: 1, minWidth: 0 }}>
                      <span style={{
                        fontSize: 12.5,
                        fontWeight: on ? 600 : 500,
                        color: on ? "var(--c-high)" : "var(--c-med)",
                      }}>
                        {a.label}
                      </span>
                      <span style={{ fontSize: 10.5, color: "var(--c-dim)", lineHeight: 1.2 }}>
                        {a.hint}
                      </span>
                    </span>
                    {on && <Check size={11} strokeWidth={2.2} style={{ color: "var(--c-low)", flexShrink: 0 }} />}
                  </button>
                );
              })}
            </>
          )}
      </ComposerDropMenu>
    </div>
  );
}
