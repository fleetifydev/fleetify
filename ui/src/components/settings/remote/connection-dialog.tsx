/**
 * Adds a server, or changes a saved one: a host from `~/.ssh/config` or
 * one entered by hand, its default folder, what new sessions do there, how
 * freely agents may run commands, and whether it gets the user's API keys.
 * "Test connection" tries the form as it stands, before anything is saved;
 * ssh's questions on the way (a host key, a password) come up in the
 * app-level prompt over this dialog. Saved after a test that got in, the
 * server shows what the test found until it is probed itself. The
 * backend's own messages show under the form.
 *
 * Escape closes it, unless the prompt above took the key: this listens on
 * window, after the prompt's document listener has had its turn. Only
 * Cancel, the close button or Escape closes it, and none does while a save
 * is in flight: a stray click outside keeps what was typed.
 */
import { useEffect, useId, useRef, useState } from "react";
import { Loader2, X } from "lucide-react";
import { CardShell, Row, Toggle } from "@/components/settings/general/_primitives";
import { claimEscape, escapeWasClaimed } from "@/hooks/use-escape-to-stop";
import {
  createConnection,
  sshConfigHosts,
  stopTests,
  testConnection,
  updateConnection,
  type ConfigHost,
  type ConnectionInput,
  type RemoteConnectionView,
  type TestResult,
} from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import "@/components/settings/settings-ui.css";
import { formFor, inputFrom, patchFrom, sameDestination, type ConnectionForm, type Source } from "./connection-form";
import { Choice, SelectField, TextField } from "./dialog-fields";
import { MODES, POLICIES } from "./labels";
import { TestOutcome } from "./test-outcome";

const SOURCES: { value: Source; label: string }[] = [
  { value: "config", label: "From SSH config" },
  { value: "manual", label: "Enter details" },
];

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** What the config says about a host: `user@host · port 22`, the parts it sets. */
function configHint(h: ConfigHost | undefined): string {
  if (!h || (!h.host && !h.user && !h.port)) return "";
  const where = `${h.user ? `${h.user}@` : ""}${h.host ?? h.alias}`;
  return h.port ? `${where} · port ${h.port}` : where;
}

export function ConnectionDialog({ initial, alias, onClose }: {
  initial?: RemoteConnectionView;
  /** A new server picked from the ssh config: the host and the name. */
  alias?: string;
  onClose(): void;
}) {
  const titleId = useId();
  const upsert = useRemoteStore((s) => s.upsert);
  const seedProbe = useRemoteStore((s) => s.seedProbe);
  const [form, setForm] = useState<ConnectionForm>(() => formFor(initial, alias));
  /** The name follows the picked host until the user types one. */
  const [nameTyped, setNameTyped] = useState(Boolean(initial));
  const [hosts, setHosts] = useState<ConfigHost[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  /** The last test's answer, and the form it tried. */
  const [tested, setTested] = useState<{ input: ConnectionInput; result: TestResult } | null>(null);
  // Counts form edits, so a test's answer shows only for the form it tried.
  const edits = useRef(0);
  // Gone (Settings closed, or the user signed out): a late answer changes nothing.
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      // Closed while a Test runs: it stops, and nobody is asked for it.
      stopTests();
    };
  }, []);

  useEffect(() => {
    sshConfigHosts().then(
      (list) => {
        if (mounted.current) setHosts(list);
      },
      () => { /* no config: the manual fields still work */ },
    );
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || escapeWasClaimed(e)) return;
      claimEscape(e);
      if (!saving) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, saving]);

  const update = (change: Partial<ConnectionForm>) => {
    edits.current += 1;
    setForm((f) => ({ ...f, ...change }));
    setTested(null);
  };

  const save = async () => {
    if (saving) return;
    const built = inputFrom(form);
    if ("error" in built) {
      setError(built.error);
      return;
    }
    setError(null);
    let request: Promise<RemoteConnectionView>;
    if (initial) {
      const patch = patchFrom(built.input, initial);
      if (Object.keys(patch).length === 0) {
        onClose();
        return;
      }
      request = updateConnection(initial.id, patch);
    } else {
      request = createConnection(built.input);
    }
    setSaving(true);
    try {
      const saved = await request;
      if (!mounted.current) return;
      upsert(saved);
      // Saving doesn't connect: until it does, show what the test found.
      if (tested?.result.ok && sameDestination(tested.input, saved)) seedProbe(saved.id, tested.result.probe);
      onClose();
    } catch (e) {
      if (mounted.current) setError(errorText(e));
    } finally {
      if (mounted.current) setSaving(false);
    }
  };

  const test = async () => {
    if (testing) return;
    const built = inputFrom(form);
    if ("error" in built) {
      setError(built.error);
      return;
    }
    setError(null);
    setTested(null);
    setTesting(true);
    const at = edits.current;
    try {
      // The backend checks the whole form, name included; ssh doesn't use it.
      const result = await testConnection({ ...built.input, name: built.input.name || "test" });
      if (mounted.current && at === edits.current) setTested({ input: built.input, result });
    } catch (e) {
      if (mounted.current) setError(errorText(e));
    } finally {
      if (mounted.current) setTesting(false);
    }
  };

  const aliases = [...new Set([initial?.ssh_alias, alias, ...hosts.map((h) => h.alias)])]
    .filter((a): a is string => Boolean(a));
  const field = { onEnter: () => void save() };

  return (
    <div
      style={{
        position: "fixed", inset: 0, zIndex: 1000,
        background: "rgba(0,0,0,0.55)",
        display: "flex", alignItems: "center", justifyContent: "center", padding: 20,
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        style={{
          width: 500, maxWidth: "100%", maxHeight: "85vh", overflow: "auto", boxSizing: "border-box",
          background: "var(--card)", borderRadius: 12, border: "1px solid var(--c-brd)",
          boxShadow: "0 20px 60px rgba(0,0,0,0.4)", padding: 20,
        }}
      >
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 16 }}>
          <h2 id={titleId} style={{ margin: 0, fontSize: 15, fontWeight: 600, color: "var(--c-high)" }}>
            {initial ? "Edit server" : "Add server"}
          </h2>
          <button type="button" className="s-btn" aria-label="Close" disabled={saving} onClick={onClose} style={{ padding: 5 }}>
            <X size={15} aria-hidden />
          </button>
        </div>

        <TextField
          label="Name"
          value={form.name}
          placeholder="staging"
          autoFocus
          onChange={(name) => {
            setNameTyped(true);
            update({ name });
          }}
          {...field}
        />
        <Choice label="Server" options={SOURCES} value={form.source} onChange={(source) => update({ source })} />
        {form.source === "config" ? (
          <SelectField
            label="Host"
            value={form.alias}
            options={aliases}
            placeholder="Pick a host"
            hint={aliases.length === 0 ? "No unsaved hosts in ~/.ssh/config." : configHint(hosts.find((h) => h.alias === form.alias))}
            onChange={(picked) => update(nameTyped ? { alias: picked } : { alias: picked, name: picked })}
          />
        ) : (
          <>
            <TextField label="Host" value={form.host} placeholder="staging.example.com" onChange={(host) => update({ host })} {...field} />
            <div style={{ display: "flex", gap: 10 }}>
              <TextField label="User" value={form.user} placeholder="ubuntu" grow={1} onChange={(user) => update({ user })} {...field} />
              <div style={{ width: 96, flexShrink: 0 }}>
                <TextField label="Port" value={form.port} placeholder="22" numeric onChange={(port) => update({ port })} {...field} />
              </div>
            </div>
            <TextField
              label="Key file"
              value={form.identityFile}
              placeholder="~/.ssh/id_ed25519"
              hint="Leave empty to use ssh-agent or your default key."
              onChange={(identityFile) => update({ identityFile })}
              {...field}
            />
          </>
        )}
        <TextField
          label="Default folder"
          value={form.defaultPath}
          placeholder="/home/ubuntu/app"
          hint="Where new sessions start. An absolute path on the server, such as /srv/app or C:\work\app."
          onChange={(defaultPath) => update({ defaultPath })}
          {...field}
        />
        <div style={{ display: "flex", flexWrap: "wrap", columnGap: 24 }}>
          <Choice label="New sessions" options={MODES} value={form.mode} onChange={(mode) => update({ mode })} />
          <Choice label="Commands" options={POLICIES} value={form.policy} onChange={(policy) => update({ policy })} />
        </div>
        <CardShell>
          <Row
            title="Send my API keys to this server"
            desc="Agents that aren't signed in on this server get your API key for them from this machine. The key exists on the server while the agent runs. Leave off for shared servers."
            last
          >
            <Toggle
              on={form.forwardKeys}
              label="Send my API keys to this server"
              onChange={() => update({ forwardKeys: !form.forwardKeys })}
            />
          </Row>
        </CardShell>

        {error && (
          <div
            role="alert"
            style={{
              margin: "-8px 0 14px", padding: "8px 10px", borderRadius: 7,
              background: "rgba(239,68,68,0.1)", color: "var(--c-err)", fontSize: 12, lineHeight: 1.5,
            }}
          >
            {error}
          </div>
        )}
        {tested && <TestOutcome result={tested.result} />}

        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          {/* As wide as "Test connection" while it reads "Testing…": no
              reflow, which WebKitGTK repaints with artifacts. */}
          <button type="button" className="s-btn s-btn-outline" disabled={testing} onClick={() => void test()} style={{ minWidth: 128 }}>
            {testing && <Loader2 size={13} className="spin" aria-hidden />}
            {testing ? "Testing…" : "Test connection"}
          </button>
          <div style={{ flex: 1 }} />
          <button type="button" className="s-btn" disabled={saving} onClick={onClose}>Cancel</button>
          <button type="button" className="s-btn s-btn-primary" disabled={saving} onClick={() => void save()}>
            {saving ? "Saving…" : "Save"}
          </button>
        </div>
      </div>
    </div>
  );
}
