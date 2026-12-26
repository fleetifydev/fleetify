/**
 * Sidebar → a session backend's "New session": the picker that starts a
 * session there (`lib/session-backends.ts`). The repository, the agent, and
 * the agent's mode and model are picked among the choices the backend offers
 * (`GET /api/session-backends/{backend}/choices`), never typed: a
 * repository or an agent that is the only one offered is picked already,
 * and so are an agent's first mode and first model, its defaults. An agent
 * without models to pick runs on whatever its backend gives it. The only
 * free text is an optional title, which goes to the backend and nowhere
 * else. On confirm the session starts (`startBackendSession`, which retries
 * with the ID this dialog made for it) and opens, where the person writes
 * the first message. A start whose outcome isn't known keeps its ID and
 * choices: the picks stay fixed, and "Try again" sends that same start, so
 * a session that did start isn't started twice. Only a new start (the
 * dialog opened again, or a refusal answered) gets a new ID.
 *
 * Built on the app's `ConfirmDialog`. Nothing here is kept: the choices and
 * the picks live in this dialog's state and go with it.
 */
import { useEffect, useId, useRef, useState } from "react";

import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import {
  fetchBackendChoices,
  MAX_TITLE_LENGTH,
  startBackendSession,
  StartUncertain,
  type BackendChoices,
  type Choice,
  type SessionBackend,
  type StartChoices,
} from "@/lib/session-backends";
import { useAppStore } from "@/stores/app-store";

const groupLabel: React.CSSProperties = {
  fontSize: 11.5, fontWeight: 500, color: "var(--c-med)", margin: "14px 0 6px",
};

const wrap: React.CSSProperties = {
  display: "flex", flexWrap: "wrap", gap: 2, padding: 3,
  borderRadius: 9, background: "var(--c-srf2)", border: "1px solid var(--c-brd)",
};

const segment: React.CSSProperties = {
  fontSize: 12, fontWeight: 600, padding: "5px 10px", borderRadius: 6,
  border: "none", background: "transparent", color: "var(--c-low)",
  cursor: "pointer", fontFamily: "inherit", whiteSpace: "nowrap",
  maxWidth: "100%", overflow: "hidden", textOverflow: "ellipsis",
};

// As the app's other segmented pickers show their pick.
const segmentOn: React.CSSProperties = {
  ...segment,
  background: "#ffffff", color: "#0d0d0d",
  boxShadow: "0 1px 2px rgba(0,0,0,0.15)", cursor: "default",
};

const quiet: React.CSSProperties = { fontSize: 12, lineHeight: "16px", color: "var(--c-dim)" };

/** Out of sight, and still there for the keyboard and screen readers. */
const visuallyHidden: React.CSSProperties = {
  position: "absolute", width: 1, height: 1, margin: -1, padding: 0, border: 0,
  overflow: "hidden", clip: "rect(0 0 0 0)", whiteSpace: "nowrap",
};

/** Whether `el` has focus the keyboard gave it, which shows a ring. */
function keyboardFocus(el: Element): boolean {
  try {
    return el.matches(":focus-visible");
  } catch {
    return true;
  }
}

/** One group of choices, as segments; the picked one is lit. Each is a
 *  native radio, so the group works as any radio group does: Tab reaches it
 *  at its pick, and the arrow keys move the pick. */
function Choices({ label, choices, picked, onPick, disabled = false }: {
  label: string;
  choices: Choice[];
  picked: string | null;
  onPick: (id: string) => void;
  /** The pick can't change: a start with it is on its way, or waits to be
   *  tried again. */
  disabled?: boolean;
}) {
  const name = useId();
  const [ringed, setRinged] = useState<string | null>(null);
  return (
    <div role="radiogroup" aria-label={label}>
      <div style={groupLabel}>{label}</div>
      {choices.length === 0 ? (
        <div style={quiet}>None available</div>
      ) : (
        <div style={wrap}>
          {choices.map((c) => {
            const on = c.id === picked;
            return (
              <label
                key={c.id}
                title={c.label}
                style={{
                  ...(on ? segmentOn : segment),
                  position: "relative",
                  ...(ringed === c.id ? { outline: "2px solid var(--c-med)", outlineOffset: 1 } : {}),
                  ...(disabled ? { cursor: "default", opacity: on ? 1 : 0.5 } : {}),
                }}
              >
                <input
                  type="radio"
                  name={name}
                  value={c.id}
                  checked={on}
                  disabled={disabled}
                  onChange={() => onPick(c.id)}
                  onFocus={(e) => setRinged(keyboardFocus(e.currentTarget) ? c.id : null)}
                  onBlur={() => setRinged(null)}
                  style={visuallyHidden}
                />
                {c.label}
              </label>
            );
          })}
        </div>
      )}
    </div>
  );
}

/** The only choice of a list of one, already picked; else none. */
function onlyOne(choices: Choice[]): string | null {
  return choices.length === 1 ? choices[0]!.id : null;
}

/** The first of an agent's modes or models, which is its default; none when
 *  it offers none. */
function defaultOf(choices: Choice[] | undefined): string | null {
  return choices?.[0]?.id ?? null;
}

export function NewBackendSessionDialog({ backend, onClose }: {
  backend: SessionBackend;
  onClose: () => void;
}) {
  const [choices, setChoices] = useState<BackendChoices | null>(null);
  const [loadFailed, setLoadFailed] = useState(false);
  const [repository, setRepository] = useState<string | null>(null);
  const [agent, setAgent] = useState<string | null>(null);
  const [mode, setMode] = useState<string | null>(null);
  const [model, setModel] = useState<string | null>(null);
  const [title, setTitle] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The start sent last, while its outcome isn't known: "Try again" sends
  // it as it was, under the same session ID.
  const [uncertain, setUncertain] = useState<{ sessionId: string; picked: StartChoices } | null>(null);
  // Whether the dialog is still open: a start that ends after the person
  // dismissed it doesn't open its session (it shows in the sidebar).
  const open = useRef(true);
  useEffect(() => {
    open.current = true;
    return () => { open.current = false; };
  }, []);
  const dismiss = () => {
    open.current = false;
    onClose();
  };

  useEffect(() => {
    let cancelled = false;
    fetchBackendChoices(backend.id)
      .then((offered) => {
        if (cancelled) return;
        setChoices(offered);
        setRepository(onlyOne(offered.repositories));
        const only = offered.agents.length === 1 ? offered.agents[0] : undefined;
        setAgent(only?.id ?? null);
        setMode(defaultOf(only?.modes));
        setModel(defaultOf(only?.models));
      })
      .catch(() => { if (!cancelled) setLoadFailed(true); });
    return () => { cancelled = true; };
  }, [backend.id]);

  const agentChoice = choices?.agents.find((a) => a.id === agent) ?? null;
  const picks = repository !== null && agent !== null && mode !== null
    ? { repository, agent, mode, title, ...(model ? { model } : {}) }
    : null;
  const ready = (uncertain !== null || picks !== null) && !busy;

  const start = async () => {
    if (busy) return;
    const attempt = uncertain ?? (picks ? { sessionId: crypto.randomUUID(), picked: picks } : null);
    if (!attempt) return;
    setBusy(true);
    setError(null);
    try {
      const session = await startBackendSession(backend.id, attempt.picked, attempt.sessionId);
      if (!open.current) return;
      onClose();
      const app = useAppStore.getState();
      // Opens where the sidebar's rows open a session: on the Fleet screen.
      if (app.mainView !== "fleet") app.setMainView("fleet");
      app.setActiveSession(session.id);
    } catch (err) {
      if (!open.current) return;
      // A start that may have landed is tried again as it was; one the
      // backend refused started nothing, so the next is a new start.
      setUncertain(err instanceof StartUncertain ? attempt : null);
      setError(err instanceof Error ? err.message : "Couldn't start the session. Try again.");
      setBusy(false);
    }
  };

  const capacity = choices?.capacity;
  // The picks can't change while a start is on its way or waits to be
  // tried again.
  const fixed = busy || uncertain !== null;
  return (
    <ConfirmDialog
      title={`New session on ${backend.label}`}
      confirmLabel={busy ? "Starting…" : uncertain ? "Try again" : "Start"}
      confirmDisabled={!ready}
      onConfirm={() => { void start(); }}
      onCancel={dismiss}
    >
      {!choices ? (
        <div style={{ ...quiet, marginTop: 10 }}>
          {loadFailed ? "Couldn't load the choices." : "Loading choices…"}
        </div>
      ) : (
        <>
          {capacity && (
            <div style={{ ...quiet, marginTop: 6 }}>
              {capacity.running} of {capacity.slots} running{capacity.queued > 0 ? ` · ${capacity.queued} waiting` : ""}
            </div>
          )}
          <Choices label="Repository" choices={choices.repositories} picked={repository} onPick={setRepository} disabled={fixed} />
          <Choices
            label="Agent"
            choices={choices.agents}
            picked={agent}
            disabled={fixed}
            onPick={(id) => {
              setAgent(id);
              const picked = choices.agents.find((a) => a.id === id);
              setMode(defaultOf(picked?.modes));
              setModel(defaultOf(picked?.models));
            }}
          />
          {agentChoice && (
            <Choices label="Mode" choices={agentChoice.modes} picked={mode} onPick={setMode} disabled={fixed} />
          )}
          {agentChoice && agentChoice.models.length > 0 && (
            <Choices label="Model" choices={agentChoice.models} picked={model} onPick={setModel} disabled={fixed} />
          )}
          <div style={groupLabel}>Title</div>
          <input
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            disabled={fixed}
            maxLength={MAX_TITLE_LENGTH}
            placeholder="Optional"
            aria-label="Title"
            style={{
              width: "100%", boxSizing: "border-box", height: 30, padding: "0 10px",
              borderRadius: 7, border: "1px solid var(--sidebar-border)", outline: "none",
              background: "var(--c-srf)", color: "var(--c-high)",
              fontSize: 12.5, fontFamily: "inherit",
              opacity: fixed ? 0.6 : 1,
            }}
          />
          {error && <div style={{ ...quiet, marginTop: 10 }}>{error}</div>}
        </>
      )}
    </ConfirmDialog>
  );
}
