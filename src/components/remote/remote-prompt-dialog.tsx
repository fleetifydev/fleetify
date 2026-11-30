/**
 * The app-level dialog for ssh's questions while it connects to a server:
 * whether to trust a new server's host key, a password or key passphrase,
 * or anything else ssh asks (a 2FA code), shown verbatim. It shows the
 * prompt the user opened ("Open" on a server that needs them), else the
 * oldest one from a connect the user started; a background reconnect's
 * prompt never opens on its own. The answer lives only in the field until
 * it is sent. Only Cancel or Escape cancels: a stray click outside must not
 * throw away a typed password.
 */
import { useRef, type CSSProperties } from "react";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import type { PromptRequest } from "@/lib/remote-api";
import { useRemoteStore, type RemoteStore } from "@/stores/remote-store";

/** Over Settings' dialogs (zIndex 1000): Test connection can ask too. */
const PROMPT_LAYER = 1100;

/** The prompt the user opened, else the oldest interactive one. */
function shownPrompt(s: RemoteStore): PromptRequest | null {
  const focused = s.focusedPromptId === null ? undefined : s.prompts.find((p) => p.id === s.focusedPromptId);
  return focused ?? s.prompts.find((p) => p.interactive) ?? null;
}

export function RemotePromptDialog() {
  const prompt = useRemoteStore(shownPrompt);
  const connections = useRemoteStore((s) => s.connections);
  const answerPrompt = useRemoteStore((s) => s.answerPrompt);
  if (!prompt) return null;

  const answer = (value: string | null) => answerPrompt(prompt.id, value);
  if (prompt.kind.kind === "host_key") {
    return <HostKeyPrompt key={prompt.id} text={prompt.text} fingerprint={prompt.kind.fingerprint} onAnswer={answer} />;
  }
  // A server being tested isn't saved yet, so it has no name here.
  const name = connections.find((c) => c.id === prompt.connection_id)?.name ?? "the server";
  return (
    <SignInPrompt
      key={prompt.id}
      name={name}
      question={prompt.text.trim()}
      masked={prompt.kind.kind !== "other"}
      onAnswer={answer}
    />
  );
}

/** ssh's host key question: the host (its first line) and the key's
 *  fingerprint, else the rest of what ssh said. Trusting takes a click on
 *  the button: Enter doesn't trust, and Cancel has the focus. */
function HostKeyPrompt({ text, fingerprint, onAnswer }: {
  text: string;
  fingerprint: string | null;
  onAnswer: (answer: string | null) => void;
}) {
  const lines = text.split("\n").map((line) => line.trim()).filter(Boolean);
  const keyType = /^(\S+) key fingerprint is/m.exec(text)?.[1];
  const rest = lines.slice(1).join("\n");
  return (
    <ConfirmDialog
      title="Trust this server?"
      message={lines[0]}
      confirmLabel="Trust and connect"
      onConfirm={() => onAnswer("yes")}
      onCancel={() => onAnswer(null)}
      zIndex={PROMPT_LAYER}
      cancelOnScrimClick={false}
      confirmOnEnter={false}
    >
      {fingerprint ? (
        <div style={detailStyle}>
          <div style={labelStyle}>{keyType ? `${keyType} key fingerprint` : "Key fingerprint"}</div>
          <code style={monoStyle}>{fingerprint}</code>
        </div>
      ) : rest && (
        <pre style={{ ...detailStyle, ...monoStyle }}>{rest}</pre>
      )}
    </ConfirmDialog>
  );
}

/** A password, a key passphrase (both masked) or another question, in one
 *  field; Enter sends it. */
function SignInPrompt({ name, question, masked, onAnswer }: {
  name: string;
  question: string;
  masked: boolean;
  onAnswer: (answer: string | null) => void;
}) {
  // Uncontrolled: the answer is read from the field once, when it is sent.
  const field = useRef<HTMLInputElement>(null);
  return (
    <ConfirmDialog
      title={`Sign in to ${name}`}
      message={question}
      confirmLabel="Connect"
      onConfirm={() => onAnswer(field.current?.value ?? "")}
      onCancel={() => onAnswer(null)}
      zIndex={PROMPT_LAYER}
      cancelOnScrimClick={false}
    >
      <input
        ref={field}
        type={masked ? "password" : "text"}
        aria-label={question}
        autoFocus
        autoComplete="off"
        spellCheck={false}
        style={inputStyle}
      />
    </ConfirmDialog>
  );
}

const detailStyle: CSSProperties = {
  marginTop: 12,
  padding: "8px 10px",
  borderRadius: 7,
  background: "var(--c-srf)",
  border: "1px solid var(--sidebar-border)",
};

const labelStyle: CSSProperties = {
  fontSize: 11,
  color: "var(--c-dim)",
  marginBottom: 4,
};

const monoStyle: CSSProperties = {
  display: "block",
  margin: 0,
  fontFamily: "var(--font-mono)",
  fontSize: 11.5,
  lineHeight: 1.5,
  color: "var(--c-high)",
  whiteSpace: "pre-wrap",
  wordBreak: "break-all",
};

const inputStyle: CSSProperties = {
  width: "100%",
  boxSizing: "border-box",
  marginTop: 12,
  padding: "7px 10px",
  borderRadius: 7,
  background: "var(--c-srf)",
  border: "1px solid var(--sidebar-border)",
  color: "var(--c-high)",
  fontSize: 12.5,
  fontFamily: "inherit",
  outline: "none",
};
