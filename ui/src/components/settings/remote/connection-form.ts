/**
 * The add/edit dialog's form and the requests it makes: a blank optional
 * field is sent as `null`, never `""`, and a change sends only the fields
 * that differ from the saved server (`null` for one the user cleared).
 */
import type {
  ConnectionInput,
  ConnectionPatch,
  DefaultMode,
  Policy,
  RemoteConnection,
} from "@/lib/remote-api";

/** Where the server's address comes from: a `Host` in `~/.ssh/config`,
 *  or the details typed in. */
export type Source = "config" | "manual";

export interface ConnectionForm {
  name: string;
  source: Source;
  alias: string;
  host: string;
  user: string;
  port: string;
  identityFile: string;
  defaultPath: string;
  mode: DefaultMode;
  policy: Policy;
  forwardKeys: boolean;
}

/** The backend's own message for a port that isn't one. */
export const PORT_MESSAGE = "Ports run from 1 to 65535.";

/** The form for `initial`, or for a new server (picked from the ssh config
 *  as `alias`, when given). */
export function formFor(initial?: RemoteConnection, alias?: string): ConnectionForm {
  if (initial) {
    return {
      name: initial.name,
      source: initial.ssh_alias ? "config" : "manual",
      alias: initial.ssh_alias ?? "",
      host: initial.host ?? "",
      user: initial.user ?? "",
      port: initial.port === null ? "" : String(initial.port),
      identityFile: initial.identity_file ?? "",
      defaultPath: initial.default_path ?? "",
      mode: initial.default_mode,
      policy: initial.policy,
      forwardKeys: initial.forward_api_keys,
    };
  }
  return {
    name: alias ?? "",
    source: alias ? "config" : "manual",
    alias: alias ?? "",
    host: "",
    user: "",
    port: "",
    identityFile: "",
    defaultPath: "",
    mode: "run",
    policy: "ask",
    forwardKeys: false,
  };
}

const orNull = (text: string) => text.trim() || null;

/** The server the form describes, or the message for a port out of range
 *  (which never goes to the backend). An empty port means ssh's default. */
export function inputFrom(form: ConnectionForm): { input: ConnectionInput } | { error: string } {
  const fromConfig = form.source === "config";
  let port: number | null = null;
  const portText = form.port.trim();
  if (!fromConfig && portText) {
    port = /^\d+$/.test(portText) ? Number(portText) : NaN;
    if (!(port >= 1 && port <= 65535)) return { error: PORT_MESSAGE };
  }
  // A host from the ssh config takes its user, port and key from there.
  return {
    input: {
      name: form.name.trim(),
      ssh_alias: fromConfig ? orNull(form.alias) : null,
      host: fromConfig ? null : orNull(form.host),
      user: fromConfig ? null : orNull(form.user),
      port,
      identity_file: fromConfig ? null : orNull(form.identityFile),
      default_path: orNull(form.defaultPath),
      default_mode: form.mode,
      policy: form.policy,
      forward_api_keys: form.forwardKeys,
    },
  };
}

/** The fields of `input` that differ from `saved`. */
export function patchFrom(input: ConnectionInput, saved: RemoteConnection): ConnectionPatch {
  const patch: Record<string, unknown> = {};
  for (const key of Object.keys(input) as (keyof ConnectionInput)[]) {
    if (input[key] !== saved[key]) patch[key] = input[key];
  }
  return patch as ConnectionPatch;
}

/** Whether `input` reaches the same server as `saved`, as ssh is told: the
 *  alias alone when there is one, else host, user, port and key. */
export function sameDestination(input: ConnectionInput, saved: RemoteConnection): boolean {
  const alias = input.ssh_alias ?? null;
  if (alias !== null || saved.ssh_alias !== null) return alias === saved.ssh_alias;
  return (input.host ?? null) === saved.host
    && (input.user ?? null) === saved.user
    && (input.port ?? null) === saved.port
    && (input.identity_file ?? null) === saved.identity_file;
}
