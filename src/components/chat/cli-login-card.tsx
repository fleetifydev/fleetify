/**
 * CliLoginCard — signs a session's CLI agent in when its turn stopped because
 * it isn't signed in (a `cli_login` block, pushed on the backend's
 * `login_required` event).
 *
 * It starts on its own: the user asked the agent something and it needs a
 * sign-in first. No terminal: the agent's own login runs out of sight
 * (`cli-login-store`, shared with the provider cards in Settings and
 * onboarding), and the card shows what the user needs — the sign-in page in
 * case the browser didn't open, a device code, and a field for a code the
 * browser hands back, once the agent asks for one. Hermes takes a provider
 * key instead, the Antigravity SDK a Gemini key.
 *
 * Once the agent is signed in — here or anywhere else — the WS manager
 * resumes the prompt and marks the block signed in; the card then shows a
 * one-line result.
 */
import { useEffect, useState } from "react";
import { Check, Copy, ExternalLink, KeyRound, LogIn } from "lucide-react";
import type { CliLoginBlock } from "@/types/chat";
import { copyText } from "@/lib/clipboard";
import { openExternalUrl } from "@/lib/links";
import { providers as providersApi } from "@/lib/providers-api";
import { useAgentScanStore } from "@/stores/agent-scan-store";
import { loginKey, useCliLoginStore } from "@/stores/cli-login-store";
import { ProviderLogo } from "@/components/ui/provider-logo";
import { CliLoginPanel } from "@/components/cli-login/cli-login-panel";
import { ProviderKeyForm } from "@/components/cli-login/provider-key-form";

const AI_STUDIO_KEY_URL = "https://aistudio.google.com/apikey";

/** Catalog display names, for when the scan hasn't loaded. */
const AGENT_NAMES: Record<string, string> = {
  "claude-code": "Claude Code",
  "codex-cli": "Codex CLI",
  "kimi-code": "Kimi Code",
  opencode: "OpenCode",
  "github-copilot": "GitHub Copilot CLI",
  "cursor-cli": "Cursor CLI",
  "grok-build": "Grok Build",
  "hermes-agent": "Hermes Agent",
  "antigravity-cli": "Antigravity CLI",
  "antigravity-sdk": "Antigravity SDK",
};

/** How the card signs the agent in: the backend's `login_kind`, or `hint`
 *  (its own command, run in the user's terminal) when Fleetify can't. */
type CardKind = NonNullable<CliLoginBlock["login_kind"]> | "hint";

/** For a block that didn't say how. */
const FALLBACK_KIND: Record<string, CardKind> = {
  opencode: "hint",
  "hermes-agent": "provider_key",
  "antigravity-sdk": "api_key",
};

// Cards that already started their sign-in: React StrictMode mounts twice,
// and a cancelled sign-in must not restart when the card remounts.
const startedLogins = new Set<string>();

interface Props {
  block: CliLoginBlock;
  /** The transcript message holding the block: one automatic start per card. */
  messageId: string;
}

export function CliLoginCard({ block, messageId }: Props) {
  const { provider, account_id: accountId } = block;
  const kind: CardKind = block.login_kind ?? FALLBACK_KIND[provider] ?? "browser";
  const scanEntry = useAgentScanStore((s) => s.scan[provider]);
  const name = scanEntry?.display_name || AGENT_NAMES[provider] || provider;
  const scanStatus = useAgentScanStore((s) => s.status);
  const login = useCliLoginStore((s) => s.logins[loginKey(provider, accountId)]);
  const start = useCliLoginStore((s) => s.start);

  // The agent's name and Hermes' providers come from the scan: load it if
  // nothing has yet.
  useEffect(() => {
    if (scanStatus === "idle") void useAgentScanStore.getState().refresh();
  }, [scanStatus]);

  // Start the agent's sign-in by itself, once per card. Deferred a tick:
  // starting updates the store, which an effect body shouldn't do.
  useEffect(() => {
    if (block.signed_in || kind !== "browser" || startedLogins.has(messageId)) return;
    startedLogins.add(messageId);
    void Promise.resolve().then(() => start(provider, accountId));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [messageId]);

  if (block.signed_in) {
    return (
      <div role="status" style={successWrap}>
        <Check size={13} style={{ color: "var(--c-low)", flexShrink: 0 }} />
        <span>
          Signed in to {name}
          {block.resumed === false ? ". Send your message again." : " — resuming your message…"}
        </span>
      </div>
    );
  }

  const title =
    kind === "api_key"
      ? `${name} needs a Gemini API key`
      : kind === "provider_key"
        ? `Connect a model provider for ${name}`
        : `Sign in to ${name}`;

  return (
    <div role="status" style={cardWrap}>
      <div style={headerRow}>
        <ProviderLogo tool={provider} size={15} />
        <span style={{ fontSize: 13, fontWeight: 600, color: "var(--c-high)" }}>{title}</span>
      </div>
      {block.detail && (kind === "browser" || kind === "hint") && login?.phase !== "error" && (
        <div style={detailLine}>
          {name} said: “{agentWords(block.detail)}”
        </div>
      )}

      {kind === "provider_key" ? (
        <ProviderKeyForm
          agentId={provider}
          name={name}
          providers={scanEntry?.key_providers ?? []}
          accountId={accountId}
        />
      ) : kind === "api_key" ? (
        <GeminiKeyForm name={name} />
      ) : kind === "hint" ? (
        <TerminalHint
          command={scanEntry?.login_hint || `${provider} auth login`}
          onDone={() => useCliLoginStore.getState().markSignedIn(provider, accountId)}
        />
      ) : login ? (
        <>
          <CliLoginPanel login={login} name={name} onRetry={() => void start(provider, accountId)} />
          {login.phase === "error" && (
            <div style={detailLine}>You can also sign in from Settings → Providers.</div>
          )}
        </>
      ) : (
        <button type="button" onClick={() => void start(provider, accountId)} style={primaryBtn}>
          <LogIn size={11} /> Sign in to {name}
        </button>
      )}
    </div>
  );
}

/** The Antigravity SDK's sign-in: a Gemini API key, saved where Settings
 *  saves it. */
function GeminiKeyForm({ name }: { name: string }) {
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const save = async () => {
    if (!key.trim() || busy) return;
    setBusy(true);
    setError(null);
    const res = await providersApi.setKey("antigravity-sdk", key.trim());
    setBusy(false);
    if (!res.ok) {
      setError(res.error || "Couldn't save the key.");
      return;
    }
    setKey("");
    useCliLoginStore.getState().markSignedIn("antigravity-sdk");
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
      <div style={{ display: "flex", gap: 8 }}>
        <input
          type="password"
          autoComplete="off"
          aria-label="Gemini API key"
          placeholder="AIza…"
          value={key}
          onChange={(e) => setKey(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void save();
          }}
          style={textInput}
        />
        <button
          type="button"
          onClick={() => void save()}
          disabled={busy || !key.trim()}
          style={{ ...primaryBtn, opacity: busy || !key.trim() ? 0.55 : 1 }}
        >
          <KeyRound size={11} /> Save and continue
        </button>
      </div>
      <a
        href={AI_STUDIO_KEY_URL}
        onClick={(e) => {
          e.preventDefault();
          openExternalUrl(AI_STUDIO_KEY_URL);
        }}
        style={actionLink}
      >
        Get a key from Google AI Studio <ExternalLink size={11} />
      </a>
      {error && (
        <div role="alert" style={detailLine}>
          {error} {name} needs a valid key.
        </div>
      )}
    </div>
  );
}

/** An agent Fleetify can't sign in in place: its own command to run in a
 *  terminal, then send the message again. */
function TerminalHint({ command, onDone }: { command: string; onDone: () => void }) {
  const [copied, setCopied] = useState(false);
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 7 }}>
      <span style={detailLine}>Run this in your terminal to sign in:</span>
      <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
        <code style={commandChip}>{command}</code>
        <button
          type="button"
          onClick={() =>
            void copyText(command).then((ok) => {
              if (!ok) return;
              setCopied(true);
              setTimeout(() => setCopied(false), 1500);
            })
          }
          style={plainBtn}
        >
          {copied ? <Check size={11} /> : <Copy size={11} />}
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
      <button type="button" onClick={onDone} style={ghostBtn}>
        I’ve signed in — send it again
      </button>
    </div>
  );
}

/** What the agent said, without the plumbing Fleetify wraps around an ACP
 *  error ("session/new failed: ACP error -32000: Authentication required —
 *  …" reads "Authentication required — …"). */
function agentWords(detail: string): string {
  return detail
    .replace(/^(?:[\w/ -]+ failed: )+/i, "")
    .replace(/^ACP error -?\d+: /i, "")
    .trim();
}

const cardWrap: React.CSSProperties = {
  margin: "6px 0",
  display: "flex",
  flexDirection: "column",
  gap: 9,
  maxWidth: 520,
  padding: "11px 13px",
  borderRadius: 10,
  border: "1px solid var(--c-brd)",
  background: "var(--c-srf)",
  fontFamily: "var(--font-sans)",
};
const successWrap: React.CSSProperties = {
  margin: "6px 0",
  display: "inline-flex",
  alignItems: "center",
  gap: 7,
  fontFamily: "var(--font-sans)",
  fontSize: 13,
  fontWeight: 500,
  color: "var(--c-low)",
};
const headerRow: React.CSSProperties = { display: "flex", alignItems: "center", gap: 8 };
const detailLine: React.CSSProperties = { fontSize: 11.5, color: "var(--c-dim)", lineHeight: 1.5 };
const actionLink: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 6,
  color: "var(--c-med)",
  fontSize: 12,
  textDecoration: "none",
  cursor: "pointer",
  width: "fit-content",
};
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
const primaryBtn: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 6,
  width: "fit-content",
  background: "var(--c-high)",
  color: "var(--card)",
  border: "none",
  borderRadius: 6,
  padding: "5px 11px",
  cursor: "pointer",
  fontSize: 12,
  fontWeight: 600,
  fontFamily: "var(--font-sans)",
};
const textInput: React.CSSProperties = {
  flex: 1,
  padding: "6px 9px",
  borderRadius: 6,
  background: "var(--card)",
  border: "1px solid var(--c-brd)",
  color: "var(--c-high)",
  fontFamily: "var(--font-mono)",
  fontSize: 12,
  outline: "none",
};
