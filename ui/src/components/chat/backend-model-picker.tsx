/**
 * The model of another backend's session (`lib/session-backends.ts`), in its
 * composer, and the menu that switches it. Shown when the session's
 * capabilities allow `model` and its backend says which one it runs on.
 *
 * The menu offers the models of the session's agent, asked of the backend
 * each time it opens (`GET /api/session-backends/{backend}/choices`): a pick,
 * never typed. A pick goes out as a local session's does
 * (`wsManager.switchModel`), and the session's next turn runs on it. The
 * label shows the new model once the backend says it took it; a switch that
 * came to nothing is said in the chat.
 */
import { useEffect, useRef, useState } from "react";

import { Check, ChevronDown } from "lucide-react";

import {
  backendIdOf,
  fetchBackendChoices,
  useBackendSession,
  type Choice,
} from "@/lib/session-backends";
import { wsManager } from "@/services/ws-manager";

import { ComposerDropMenu } from "./composer-drop-menu";

const quiet: React.CSSProperties = { padding: "5px 8px", fontSize: 12, color: "var(--c-dim)" };

const clipped: React.CSSProperties = {
  overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
};

export function BackendModelPicker({ sessionId }: { sessionId: string }) {
  const { session } = useBackendSession(sessionId);
  const [open, setOpen] = useState(false);
  const buttonRef = useRef<HTMLButtonElement>(null);

  const current = session?.model;
  if (!current || !session.capabilities.model) return null;

  const pick = (model: string) => {
    setOpen(false);
    if (model !== current) wsManager.switchModel(sessionId, model);
  };

  return (
    <div style={{ height: 30, flexShrink: 0, display: "flex", alignItems: "center" }}>
      <button
        ref={buttonRef}
        type="button"
        onClick={() => setOpen((was) => !was)}
        // None while the menu is open: the webview draws it over the rows, and
        // it takes their clicks.
        title={open ? undefined : "Model for the next message"}
        aria-label={`Model: ${current}`}
        aria-haspopup="menu"
        aria-expanded={open}
        style={{
          display: "flex", alignItems: "center", gap: 5, maxWidth: 200,
          padding: "2px 7px", borderRadius: 5, border: "none", cursor: "pointer",
          background: open ? "var(--c-srf2)" : "none",
          color: "var(--c-med)", fontSize: 12, fontWeight: 500, fontFamily: "inherit",
        }}
      >
        <span style={clipped}>{current}</span>
        <ChevronDown size={9} strokeWidth={2} style={{ color: "var(--c-low)", flexShrink: 0 }} />
      </button>
      <ComposerDropMenu
        anchorRef={buttonRef}
        open={open}
        onClose={() => setOpen(false)}
        align="right"
        ariaLabel="Model"
        style={{
          minWidth: 200, maxWidth: 340, maxHeight: 320, overflowY: "auto",
          background: "var(--popover, #161616)",
          border: "1px solid var(--c-brd)", borderRadius: 8, padding: 3,
          boxShadow: "0 -8px 28px rgba(0,0,0,0.42)", fontFamily: "var(--font-sans)",
        }}
      >
        <Models sessionId={sessionId} agent={session.agent} current={current} onPick={pick} />
      </ComposerDropMenu>
    </div>
  );
}

/** The open menu's rows: the agent's models, the session's own checked. */
function Models({ sessionId, agent, current, onPick }: {
  sessionId: string;
  /** The session's agent, by its tool name. */
  agent: string;
  current: string;
  onPick: (model: string) => void;
}) {
  const [models, setModels] = useState<Choice[] | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const backend = backendIdOf(sessionId);
    if (!backend) return;
    let gone = false;
    fetchBackendChoices(backend)
      .then((choices) => {
        if (!gone) setModels(choices.agents.find((a) => a.tool === agent)?.models ?? []);
      })
      .catch(() => { if (!gone) setFailed(true); });
    return () => { gone = true; };
  }, [sessionId, agent]);

  if (failed) return <div style={quiet}>Couldn't load the models.</div>;
  if (!models) return <div style={quiet}>Loading models…</div>;
  if (models.length === 0) return <div style={quiet}>No models to pick</div>;
  return models.map((m) => {
    const on = m.id === current;
    return (
      <button
        key={m.id}
        type="button"
        role="menuitemradio"
        aria-checked={on}
        title={m.label}
        onClick={() => onPick(m.id)}
        style={{
          display: "flex", alignItems: "center", gap: 8, width: "100%",
          padding: "5px 8px", borderRadius: 5, border: "none", cursor: "pointer",
          background: on ? "rgba(var(--fg-rgb),0.06)" : "transparent",
          color: "var(--c-high)", fontSize: 12.5, textAlign: "left", fontFamily: "inherit",
        }}
      >
        <span style={{ ...clipped, flex: 1, minWidth: 0 }}>{m.label}</span>
        {on && <Check size={12} style={{ color: "var(--c-med)", flexShrink: 0 }} />}
      </button>
    );
  });
}
