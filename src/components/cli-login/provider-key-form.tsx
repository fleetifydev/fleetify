/**
 * ProviderKeyForm — signs in an agent that runs on its own choice of model
 * provider (Hermes): pick a provider, paste its key, and Fleetify runs the
 * agent's own non-interactive command (`hermes auth add <provider>
 * --api-key`), then checks the agent is signed in. Shown in place, like
 * every other sign-in: the provider card, an account's row, the chat.
 */
import { useState } from "react";
import { AlertCircle, ChevronDown, KeyRound, Loader2 } from "lucide-react";
import { providers as providersApi } from "@/lib/providers-api";
import { useCliLoginStore } from "@/stores/cli-login-store";

interface Props {
  /** The agent ("hermes-agent"). */
  agentId: string;
  /** The agent's display name ("Hermes Agent"). */
  name: string;
  /** The providers it can add a key for (from the scan). */
  providers: { id: string; label: string }[];
  /** The account to sign in; absent = System. */
  accountId?: string;
  onSignedIn?: () => void;
}

export function ProviderKeyForm({ agentId, name, providers, accountId, onSignedIn }: Props) {
  const [picked, setPicked] = useState<string | null>(null);
  // The first provider until one is picked (the list can arrive after mount).
  const provider = picked ?? providers[0]?.id ?? "";
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const save = async () => {
    if (!provider || !key.trim() || busy) return;
    setBusy(true);
    setError(null);
    const res = await providersApi.addProviderKey(agentId, provider, key.trim(), accountId);
    if (!res.ok) {
      setBusy(false);
      setError(res.error || `${name} didn't accept the key.`);
      return;
    }
    const status = await providersApi.agentAuthStatus(agentId, accountId);
    setBusy(false);
    if (status && !status.authenticated) {
      setError(`The key was saved, but ${name} still has no provider. Try another key.`);
      return;
    }
    setKey("");
    // Refreshes the scan, and resumes a chat turn that waited on it.
    useCliLoginStore.getState().markSignedIn(agentId, accountId);
    onSignedIn?.();
  };

  if (!providers.length) {
    return (
      <span style={{ fontSize: 11.5, color: "var(--c-dim)", fontFamily: "var(--font-sans)" }}>
        Loading {name}’s providers…
      </span>
    );
  }

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6, fontFamily: "var(--font-sans)" }}>
      <span style={{ fontSize: 11.5, color: "var(--c-dim)" }}>
        Pick the model provider {name} should use and paste its API key.
      </span>
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <span style={{ position: "relative", display: "inline-flex" }}>
          <select
            aria-label="Model provider"
            value={provider}
            onChange={(e) => setPicked(e.target.value)}
            style={{ ...field, paddingRight: 26 }}
          >
            {providers.map((p) => (
              <option key={p.id} value={p.id} style={{ color: "var(--c-high)", background: "var(--card)" }}>
                {p.label}
              </option>
            ))}
          </select>
          <ChevronDown
            size={12}
            aria-hidden
            style={{ position: "absolute", right: 8, top: "50%", transform: "translateY(-50%)", pointerEvents: "none", color: "var(--c-dim)" }}
          />
        </span>
        <input
          type="password"
          autoComplete="off"
          aria-label={`${name} provider API key`}
          placeholder="API key"
          value={key}
          onChange={(e) => {
            setKey(e.target.value);
            setError(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") void save();
          }}
          style={{ ...field, flex: 1, minWidth: 180, fontFamily: "var(--font-mono)" }}
        />
        <button
          type="button"
          onClick={() => void save()}
          disabled={busy || !key.trim()}
          style={{ ...btn, opacity: busy || !key.trim() ? 0.55 : 1 }}
        >
          {busy ? <Loader2 size={11} className="spin" /> : <KeyRound size={11} />} Save
        </button>
      </div>
      {error && (
        <div role="alert" style={{ display: "flex", gap: 6, fontSize: 11.5, color: "var(--c-dim)" }}>
          <AlertCircle size={12} style={{ flexShrink: 0, marginTop: 1 }} />
          {error}
        </div>
      )}
    </div>
  );
}

const field: React.CSSProperties = {
  padding: "6px 9px",
  borderRadius: 6,
  background: "var(--card)",
  border: "1px solid var(--c-brd)",
  color: "var(--c-high)",
  fontSize: 12,
  outline: "none",
  // A native <select> keeps WebKitGTK's own (unreadable in dark mode)
  // value colour unless its appearance is reset.
  appearance: "none",
  WebkitAppearance: "none",
};
const btn: React.CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 5,
  background: "var(--c-high)",
  color: "var(--card)",
  border: "none",
  borderRadius: 6,
  padding: "6px 12px",
  fontSize: 12,
  fontWeight: 600,
  cursor: "pointer",
  fontFamily: "var(--font-sans)",
};
