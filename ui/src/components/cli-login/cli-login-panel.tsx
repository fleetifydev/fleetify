/**
 * CliLoginPanel — what a CLI agent's sign-in needs from the user, shown
 * where the agent is: its provider card in Settings or onboarding, an
 * account's row, the in-chat sign-in card. No terminal: the login runs out
 * of sight (`cli-login-store`), and this shows only the parts that matter —
 * the sign-in page in case the browser didn't open, a device code to
 * confirm, and a field for a code the browser hands back, which appears
 * only once the agent asks for one.
 */
import { useState } from "react";
import { AlertCircle, Check, Copy, ExternalLink, Loader2, RotateCw } from "lucide-react";
import { copyText } from "@/lib/clipboard";
import { openExternalUrl } from "@/lib/links";
import { useCliLoginStore, type CliLogin } from "@/stores/cli-login-store";

interface Props {
  login: CliLogin;
  /** The agent's display name ("Claude Code"). */
  name: string;
  /** Start it again after an error or a cancel. */
  onRetry: () => void;
  /** Leave out the "Signing in…" line (the card's status already says it). */
  hideStatus?: boolean;
}

export function CliLoginPanel({ login, name, onRetry, hideStatus = false }: Props) {
  const submitCode = useCliLoginStore((s) => s.submitCode);
  const cancel = useCliLoginStore((s) => s.cancel);
  const [copied, setCopied] = useState(false);
  const [pasted, setPasted] = useState("");

  if (login.phase === "success") {
    return (
      <div role="status" style={{ ...row, color: "var(--c-low)" }}>
        <Check size={12} style={{ flexShrink: 0 }} />
        Signed in to {name}
        {login.signedInAs ? ` as ${login.signedInAs}` : ""}
      </div>
    );
  }

  if (login.phase === "error" || login.phase === "cancelled") {
    return (
      <div style={wrap}>
        <div role="alert" style={{ ...row, alignItems: "flex-start" }}>
          <AlertCircle size={12} style={{ flexShrink: 0, marginTop: 2 }} />
          <span>{login.phase === "cancelled" ? "Sign-in cancelled." : login.error ?? "The sign-in failed."}</span>
        </div>
        <button type="button" onClick={onRetry} style={ghostBtn}>
          <RotateCw size={11} /> Try again
        </button>
      </div>
    );
  }

  const status =
    login.phase === "starting"
      ? "Starting sign-in…"
      : login.phase === "checking"
        ? "Checking the sign-in…"
        : "Finish signing in in your browser.";

  const onCopy = async () => {
    if (login.code && (await copyText(login.code))) {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    }
  };

  const onSubmit = () => {
    const code = pasted.trim();
    if (!code) return;
    void submitCode(login.key, code);
    setPasted("");
  };

  return (
    <div style={wrap}>
      {!hideStatus && (
        <div role="status" style={row}>
          <Loader2 size={12} className="spin" style={{ flexShrink: 0 }} />
          {status}
        </div>
      )}

      {login.url && login.phase === "waiting" && (
        <a
          href={login.url}
          onClick={(e) => {
            e.preventDefault();
            openExternalUrl(login.url!);
          }}
          style={link}
        >
          Browser didn’t open? Open the sign-in page <ExternalLink size={11} />
        </a>
      )}

      {login.code && login.phase === "waiting" && (
        <div style={{ ...row, gap: 10 }}>
          <span style={dim}>Confirm this code:</span>
          <code style={codeChip}>{login.code}</code>
          <button type="button" onClick={() => void onCopy()} style={plainBtn}>
            {copied ? <Check size={11} /> : <Copy size={11} />}
            {copied ? "Copied" : "Copy"}
          </button>
        </div>
      )}

      {login.asksForCode && login.phase === "waiting" &&
        (login.codeSent ? (
          <div style={dim}>Code sent — finishing…</div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
            <span style={dim}>If the page shows a code, paste it here:</span>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                aria-label="Sign-in code"
                value={pasted}
                onChange={(e) => setPasted(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") onSubmit();
                }}
                style={input}
              />
              <button
                type="button"
                onClick={onSubmit}
                disabled={!pasted.trim()}
                style={{ ...ghostBtn, opacity: pasted.trim() ? 1 : 0.5 }}
              >
                Submit
              </button>
            </div>
          </div>
        ))}

      {login.error && login.phase === "waiting" && (
        <div role="alert" style={{ ...dim, color: "rgb(248,113,113)" }}>
          {login.error}
        </div>
      )}

      {login.phase !== "checking" && (
        <button type="button" onClick={() => cancel(login.key)} style={plainBtn}>
          Cancel
        </button>
      )}
    </div>
  );
}

const wrap: React.CSSProperties = {
  display: "flex",
  flexDirection: "column",
  alignItems: "flex-start",
  gap: 7,
  fontFamily: "var(--font-sans)",
};
const row: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 7,
  fontSize: 12,
  color: "var(--c-med)",
  lineHeight: 1.45,
};
const dim: React.CSSProperties = { fontSize: 11.5, color: "var(--c-dim)" };
const link: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 5,
  fontSize: 12,
  color: "var(--c-med)",
  textDecoration: "underline",
  textUnderlineOffset: 2,
  cursor: "pointer",
};
const codeChip: React.CSSProperties = {
  fontFamily: "var(--font-mono)",
  fontSize: 13,
  fontWeight: 600,
  letterSpacing: "0.08em",
  color: "var(--c-high)",
  background: "var(--c-srf2)",
  border: "1px solid var(--c-brd)",
  borderRadius: 6,
  padding: "2px 8px",
};
const input: React.CSSProperties = {
  width: 240,
  padding: "5px 8px",
  borderRadius: 6,
  background: "var(--card)",
  border: "1px solid var(--c-brd)",
  color: "var(--c-high)",
  fontFamily: "var(--font-mono)",
  fontSize: 12,
  outline: "none",
};
const ghostBtn: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 5,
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
