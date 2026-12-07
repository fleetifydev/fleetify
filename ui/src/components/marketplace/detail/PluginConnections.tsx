/**
 * Connections of an installed plugin's remote MCP servers.
 *
 * Adding a plugin adds its servers; a server that needs a sign-in (its
 * vendor's own, or a built-in provider's such as Google's for Gmail) then
 * shows Connect, and once connected, Disconnect. The backend runs the
 * sign-in in the browser and keeps the tokens, which never reach the
 * renderer; this polls the server's status until it connects. GitHub's
 * server uses the app's own GitHub sign-in instead: its Connect opens the
 * GitHub dialog (OAuth or the GitHub CLI).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { ConnectionStatusPill } from "@/components/settings/shared/connection-status-pill";
import {
  listServers,
  probeServer,
  signOut,
  startAuth,
  type MCPProbe,
  type MCPServerRow,
} from "@/lib/mcp-api";
import { openExternalUrl } from "@/lib/links";
import { syncGithubMethod } from "@/lib/github-connection";
import { GitHubConnectDialog } from "@/components/settings/integrations/github-connect-dialog";

const POLL_MS = 2000;
const POLL_LIMIT_MS = 5 * 60 * 1000;

/** Whether the server uses the app's GitHub sign-in. */
function usesGithub(row: MCPServerRow): boolean {
  return row.config.type !== "stdio" && row.config.auth?.provider === "github";
}

/** Whether the server signs in at all: through a built-in provider, or
 *  with its own OAuth. */
function signsIn(row: MCPServerRow): boolean {
  if (row.config.type === "stdio") return false;
  return Boolean(row.config.auth?.provider || row.config.oauth);
}

interface Connections {
  /** The plugin's remote servers, each with its latest status. */
  rows: { row: MCPServerRow; probe: MCPProbe }[];
  /** The server whose sign-in is open in the browser. */
  waiting: string | null;
  busy: string | null;
  error: string | null;
  /** Why the plugin's servers couldn't be listed. */
  loadError: string | null;
  retry: () => void;
  connect: (name: string) => Promise<void>;
  disconnect: (name: string) => Promise<void>;
  cancel: () => void;
  /** Check a GitHub server again once the GitHub dialog closes. */
  afterGithub: (name: string) => Promise<void>;
}

/** `servers`' connections. `probeOnMount`: check every server now, or only
 *  those not checked since the backend started. */
function useConnections(servers: string[], probeOnMount: "all" | "unchecked"): Connections {
  const [rows, setRows] = useState<MCPServerRow[]>([]);
  const [probes, setProbes] = useState<Record<string, MCPProbe>>({});
  const [waiting, setWaiting] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const pollRef = useRef<ReturnType<typeof setInterval> | null>(null);
  // Whether the component is still mounted: a sign-in started just before
  // it goes opens no browser and starts no polling.
  const aliveRef = useRef(true);
  // The latest listing: an older one finishing later is ignored.
  const listingRef = useRef(0);
  const key = servers.join("\n");

  useEffect(() => {
    aliveRef.current = true;
    return () => {
      aliveRef.current = false;
    };
  }, []);

  const stopPolling = useCallback(() => {
    if (pollRef.current) clearInterval(pollRef.current);
    pollRef.current = null;
    setWaiting(null);
  }, []);

  const probe = useCallback(
    (name: string): Promise<MCPProbe | null> =>
      probeServer(name).then(
        (p) => {
          setProbes((cur) => ({ ...cur, [name]: p }));
          return p;
        },
        () => null,
      ),
    [],
  );

  /** The plugin's remote servers with their current settings (a sign-in
   *  can add an `oauth` block), or null when they couldn't be listed. */
  const loadRows = useCallback((): Promise<MCPServerRow[] | null> => {
    const names = key ? key.split("\n") : [];
    const listing = ++listingRef.current;
    return listServers().then(
      (all) => {
        if (listing !== listingRef.current) return null;
        const mine = all.filter((r) => names.includes(r.name) && r.config.type !== "stdio");
        setRows(mine);
        setLoadError(null);
        return mine;
      },
      (e: unknown) => {
        if (listing === listingRef.current) {
          setLoadError(e instanceof Error ? e.message : String(e));
        }
        return null;
      },
    );
  }, [key]);

  // State is set in the promise's resolvers, not the effect body
  // (react-hooks/set-state-in-effect).
  useEffect(() => {
    let live = true;
    void loadRows().then((mine) => {
      if (!live || !mine) return;
      setProbes(Object.fromEntries(mine.map((r) => [r.name, r.status])));
      for (const r of mine) {
        const unchecked = r.status.status === "unknown" || r.status.status === "checking";
        if (probeOnMount === "all" || unchecked) void probe(r.name);
      }
    });
    return () => {
      live = false;
      stopPolling();
    };
  }, [loadRows, probeOnMount, probe, stopPolling, attempt]);

  const connect = async (name: string) => {
    setError(null);
    setBusy(name);
    try {
      const url = await startAuth(name);
      if (!aliveRef.current) return;
      openExternalUrl(url);
      stopPolling();
      setWaiting(name);
      const startedAt = Date.now();
      const handle = setInterval(() => {
        void probe(name).then((p) => {
          // A newer sign-in (or leaving the page) took the polling over.
          if (pollRef.current !== handle) return;
          if (p?.status === "connected") {
            stopPolling();
            // Its settings may have changed with the sign-in.
            void loadRows();
          } else if (Date.now() - startedAt > POLL_LIMIT_MS) {
            stopPolling();
          }
        });
      }, POLL_MS);
      pollRef.current = handle;
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const disconnect = async (name: string) => {
    setError(null);
    setBusy(name);
    stopPolling();
    try {
      await signOut(name);
      await probe(name);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const afterGithub = async (name: string) => {
    // The dialog's sign-in tells the backend too; wait for it before checking.
    await syncGithubMethod().catch(() => {});
    await probe(name);
  };

  return {
    rows: rows.map((row) => ({ row, probe: probes[row.name] ?? row.status })),
    waiting,
    busy,
    error,
    loadError,
    retry: () => setAttempt((n) => n + 1),
    connect,
    disconnect,
    cancel: stopPolling,
    afterGithub,
  };
}

/** The plugin page's connection controls, beside its Uninstall. */
export function PluginConnections({ servers }: { servers: string[] }) {
  const c = useConnections(servers, "all");
  const [githubFor, setGithubFor] = useState<string | null>(null);
  const shown = c.rows.filter(
    ({ row, probe }) => probe.status === "auth_needed" || signsIn(row) || usesGithub(row),
  );
  if (c.loadError) {
    return (
      <div style={line} title={c.loadError}>
        <ConnectionStatusPill status="error" label="Couldn't check its connections" />
        <button type="button" onClick={c.retry} style={ghostBtn}>Retry</button>
      </div>
    );
  }
  if (shown.length === 0) return null;
  const many = shown.length > 1;

  return (
    <>
      {shown.map(({ row, probe }) => {
        const name = row.name;
        if (usesGithub(row)) {
          const connected = probe.status === "connected";
          return (
            <div key={name} style={line}>
              {connected && <ConnectionStatusPill status="connected" label={many ? `${name} connected` : "Connected"} />}
              {probe.status === "failed" && (
                <ConnectionStatusPill status="error" label={many ? `${name}: unreachable` : "Unreachable"} />
              )}
              <button
                type="button"
                onClick={() => setGithubFor(name)}
                style={probe.status === "auth_needed" ? primaryBtn : ghostBtn}
              >
                {probe.status === "auth_needed" ? (many ? `Connect ${name}` : "Connect") : "Manage"}
              </button>
            </div>
          );
        }
        if (c.waiting === name) {
          return (
            <div key={name} style={line}>
              <ConnectionStatusPill status="testing" label="Waiting for the sign-in" busy />
              <button type="button" onClick={c.cancel} style={ghostBtn}>Cancel</button>
            </div>
          );
        }
        if (probe.status === "connected") {
          return (
            <div key={name} style={line}>
              <ConnectionStatusPill status="connected" label={many ? `${name} connected` : "Connected"} />
              <button
                type="button"
                disabled={c.busy === name}
                onClick={() => void c.disconnect(name)}
                style={ghostBtn}
              >
                Disconnect
              </button>
            </div>
          );
        }
        if (probe.status === "auth_needed") {
          return (
            <button
              key={name}
              type="button"
              disabled={c.busy === name}
              onClick={() => void c.connect(name)}
              style={{ ...primaryBtn, opacity: c.busy === name ? 0.5 : 1 }}
            >
              {many ? `Connect ${name}` : "Connect"}
            </button>
          );
        }
        if (probe.status === "failed") {
          return (
            <div key={name} style={line} title={probe.error ?? undefined}>
              <ConnectionStatusPill status="error" label={many ? `${name}: unreachable` : "Unreachable"} />
              <button
                type="button"
                disabled={c.busy === name}
                onClick={() => void c.disconnect(name)}
                style={ghostBtn}
              >
                Disconnect
              </button>
            </div>
          );
        }
        return <ConnectionStatusPill key={name} status="testing" label="Checking…" />;
      })}
      {c.error && (
        <div role="alert" style={{ maxWidth: 260, fontSize: 11.5, color: "#f87171", textAlign: "right" }}>
          {c.error}
        </div>
      )}
      {githubFor && (
        <GitHubConnectDialog
          onClose={() => {
            const name = githubFor;
            setGithubFor(null);
            void c.afterGithub(name);
          }}
        />
      )}
    </>
  );
}

/** An Installed-tab row's Connect, shown only while one of the plugin's
 *  servers needs a sign-in. */
export function PluginConnectButton({ servers }: { servers: string[] }) {
  const c = useConnections(servers, "unchecked");
  const [githubFor, setGithubFor] = useState<string | null>(null);
  const dialog = githubFor && (
    <GitHubConnectDialog
      onClose={() => {
        const name = githubFor;
        setGithubFor(null);
        void c.afterGithub(name);
      }}
    />
  );
  if (c.waiting) return <ConnectionStatusPill status="testing" label="Waiting…" busy />;
  if (c.loadError) {
    return (
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          c.retry();
        }}
        title={`Couldn't check its connections: ${c.loadError}`}
        style={rowBtn}
      >
        Retry
      </button>
    );
  }
  const first = c.rows.find(({ probe }) => probe.status === "auth_needed");
  if (!first) return dialog || null;
  const name = first.row.name;
  return (
    <>
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          if (usesGithub(first.row)) setGithubFor(name);
          else void c.connect(name);
        }}
        disabled={c.busy !== null}
        title={c.error ?? `Connect ${name}`}
        style={rowBtn}
      >
        Connect
      </button>
      {dialog}
    </>
  );
}

const line: React.CSSProperties = { display: "flex", alignItems: "center", gap: 8 };
const primaryBtn: React.CSSProperties = {
  padding: "6px 16px",
  background: "var(--c-high)",
  color: "var(--card)",
  border: "none", borderRadius: 7,
  fontSize: 12.5, fontWeight: 600,
  cursor: "pointer",
};
const ghostBtn: React.CSSProperties = {
  display: "inline-flex", alignItems: "center", gap: 5,
  padding: "6px 12px",
  background: "transparent",
  color: "var(--c-low)",
  border: "1px solid var(--c-brd)",
  borderRadius: 7,
  fontSize: 12, fontWeight: 500,
  cursor: "pointer",
};
const rowBtn: React.CSSProperties = {
  padding: "3px 9px", borderRadius: 5,
  background: "none",
  border: "1px solid var(--c-brd)",
  color: "var(--c-high)",
  fontSize: 11, fontWeight: 600,
  cursor: "pointer",
  flexShrink: 0,
};
