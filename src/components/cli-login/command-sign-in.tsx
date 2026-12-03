/**
 * CommandSignIn — for an agent that signs in only inside its own full-screen
 * terminal UI (Qwen Code's `/auth`, `goose configure`, `openclaw onboard`,
 * Pi's and oh-my-pi's `/login`), which Fleetify can't drive out of sight: the
 * command to run in a terminal, with Copy, and a button to check again once
 * the user is back. Shown in place, like every other sign-in: the provider
 * card, the onboarding row, the chat card.
 */
import { useState } from "react";
import { Check, Copy, Loader2, RotateCw } from "lucide-react";
import { copyText } from "@/lib/clipboard";

/** The step inside the agent's own UI, after the command starts it. */
const FOLLOW_UPS: Record<string, string> = {
  "qwen-code": "/auth",
  "pi-agent": "/login",
};

interface Props {
  agentId: string;
  /** The agent's display name ("Qwen Code"). */
  name: string;
  /** The command that opens its sign-in (the catalog's login hint). */
  command: string;
  /** Check again (rescan, or resume the chat turn). */
  onCheck: () => void | Promise<void>;
  checkLabel?: string;
  /** Shown under the button after a check found it still signed out. */
  stillSignedOut?: boolean;
}

export function CommandSignIn({
  agentId,
  name,
  command,
  onCheck,
  checkLabel = "I’ve signed in — check again",
  stillSignedOut = false,
}: Props) {
  const [copied, setCopied] = useState(false);
  const [checking, setChecking] = useState(false);
  const followUp = FOLLOW_UPS[agentId];

  const copy = async () => {
    if (await copyText(command)) {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    }
  };
  const check = async () => {
    setChecking(true);
    try {
      await onCheck();
    } finally {
      setChecking(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 7, fontFamily: "var(--font-sans)" }}>
      <span style={dim}>
        {name} signs in inside its own terminal app. Run this in a terminal
        {followUp ? (
          <>
            , then type <code style={inlineCode}>{followUp}</code>
          </>
        ) : null}
        :
      </span>
      <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
        <code style={commandChip}>{command}</code>
        <button type="button" onClick={() => void copy()} style={plainBtn}>
          {copied ? <Check size={11} /> : <Copy size={11} />}
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
      <button type="button" onClick={() => void check()} disabled={checking} style={ghostBtn}>
        {checking ? <Loader2 size={11} className="spin" /> : <RotateCw size={11} />}
        {checkLabel}
      </button>
      {stillSignedOut && !checking && (
        <span role="alert" style={dim}>
          {name} still isn’t signed in. Finish in the terminal, then check again.
        </span>
      )}
    </div>
  );
}

const dim: React.CSSProperties = { fontSize: 11.5, color: "var(--c-dim)", lineHeight: 1.5 };
const inlineCode: React.CSSProperties = { fontFamily: "var(--font-mono)", color: "var(--c-med)" };
const commandChip: React.CSSProperties = {
  fontFamily: "var(--font-mono)",
  fontSize: 12,
  color: "var(--c-high)",
  background: "var(--c-srf2)",
  border: "1px solid var(--c-brd)",
  borderRadius: 6,
  padding: "3px 8px",
};
const plainBtn: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 5,
  background: "transparent",
  border: "none",
  padding: 0,
  cursor: "pointer",
  color: "var(--c-dim)",
  fontSize: 12,
  fontFamily: "var(--font-sans)",
};
const ghostBtn: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 6,
  width: "fit-content",
  background: "transparent",
  border: "1px solid var(--c-brd)",
  borderRadius: 6,
  padding: "4px 10px",
  cursor: "pointer",
  color: "var(--c-med)",
  fontSize: 12,
  fontWeight: 500,
  fontFamily: "var(--font-sans)",
};
