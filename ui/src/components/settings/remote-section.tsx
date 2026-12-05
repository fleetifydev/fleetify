/**
 * Settings → Remote: the user's saved servers, each with its live state
 * (the remote store keeps it current from `/ws/remote`), the hosts in
 * `~/.ssh/config` not saved yet, offered as chips that open the add dialog
 * filled in, and "Add server". The list is read again when the section
 * opens, so a backend that can't list the servers says so here.
 */
import { useEffect, useState } from "react";
import { Plus } from "lucide-react";
import { sshConfigHosts } from "@/lib/remote-api";
import { useRemoteStore } from "@/stores/remote-store";
import "@/components/settings/settings-ui.css";
import { ConnectionCard } from "./remote/connection-card";
import { ConnectionDialog } from "./remote/connection-dialog";

/** The add dialog, empty or for a host from the ssh config. */
type Adding = { alias?: string } | null;

export function RemoteSection() {
  const connections = useRemoteStore((s) => s.connections);
  const loaded = useRemoteStore((s) => s.loaded);
  const refresh = useRemoteStore((s) => s.refresh);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [configAliases, setConfigAliases] = useState<string[]>([]);
  const [adding, setAdding] = useState<Adding>(null);

  useEffect(() => {
    let current = true;
    refresh().then(
      () => {
        if (current) setLoadError(null);
      },
      (e: unknown) => {
        if (current) setLoadError(e instanceof Error ? e.message : String(e));
      },
    );
    sshConfigHosts().then(
      (hosts) => {
        if (current) setConfigAliases(hosts.map((h) => h.alias));
      },
      () => { /* no ssh config to offer */ },
    );
    return () => {
      current = false;
    };
  }, [refresh]);

  // A host saved since the config was read is no longer offered.
  const saved = new Set(connections.map((c) => c.ssh_alias).filter(Boolean));
  const unsaved = configAliases.filter((a) => !saved.has(a));

  return (
    <div>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 12, marginBottom: 16 }}>
        <div style={{ fontSize: 13, color: "var(--c-low)", lineHeight: 1.55, paddingTop: 5 }}>
          Run agents on your servers, or let agents here work on them.
        </div>
        <button type="button" className="s-btn s-btn-primary" onClick={() => setAdding({})} style={{ flexShrink: 0 }}>
          <Plus size={14} aria-hidden />
          Add server
        </button>
      </div>

      {loadError && (
        <div
          role="alert"
          style={{
            marginBottom: 12, padding: "8px 12px", borderRadius: 7,
            background: "rgba(239,68,68,0.1)", color: "var(--c-err)", fontSize: 12, lineHeight: 1.5,
          }}
        >
          {`Couldn't load your servers: ${loadError}`}
        </div>
      )}

      {connections.length > 0 ? (
        <div style={{ border: "1px solid var(--c-brd)", borderRadius: 10, background: "var(--card)" }}>
          {connections.map((view, i) => (
            <div key={view.id} style={{ borderTop: i === 0 ? "none" : "1px solid var(--c-brd)" }}>
              <ConnectionCard view={view} />
            </div>
          ))}
        </div>
      ) : !loaded ? (
        !loadError && (
          <div style={{ padding: "32px 0", textAlign: "center", color: "var(--c-dim)", fontSize: 13 }}>
            Loading servers…
          </div>
        )
      ) : (
        <div
          style={{
            padding: "36px 20px", textAlign: "center",
            border: "1px dashed var(--c-brd2)", borderRadius: 10,
            color: "var(--c-dim)", fontSize: 13, lineHeight: 1.6,
          }}
        >
          <div style={{ color: "var(--c-med)", fontWeight: 500 }}>No servers yet.</div>
          <div>Add one over SSH to run agents on it, or to let agents here work on it.</div>
        </div>
      )}

      {unsaved.length > 0 && (
        <div style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: 6, marginTop: 14 }}>
          <span style={{ fontSize: 12, color: "var(--c-dim)", marginRight: 2 }}>Found in ~/.ssh/config:</span>
          {unsaved.map((alias) => (
            <button
              key={alias}
              type="button"
              className="s-btn s-btn-outline"
              title={`Add ${alias}`}
              onClick={() => setAdding({ alias })}
              style={{ padding: "3px 10px", borderRadius: 999, gap: 4 }}
            >
              <Plus size={12} aria-hidden />
              {alias}
            </button>
          ))}
        </div>
      )}

      {adding && <ConnectionDialog alias={adding.alias} onClose={() => setAdding(null)} />}
    </div>
  );
}
