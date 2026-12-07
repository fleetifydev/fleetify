import { useEffect, useState, type CSSProperties } from "react";
import type { SpawnFormBlock, SpawnSpecDraft } from "@/types/chat";
import { pillFor } from "@/components/remote/status";
import { spawnSession } from "@/lib/api";
import type { RemoteConnectionView } from "@/lib/remote-api";
import { platformRefusal } from "@/lib/remote-run";
import { useAppStore } from "@/stores/app-store";
import { useRemoteStore } from "@/stores/remote-store";
import { PermissionDetail } from "./permission-detail";
import { AgentRow, useAgentTool } from "./message/agent-avatar";
import { RemoteSshPanel } from "./remote-ssh-panel";

const MONO = "'SF Mono','Menlo','Monaco','Consolas',monospace";

const SURFACE: CSSProperties = {
  borderRadius: 10,
  border: "1px solid rgba(var(--fg-rgb),0.10)",
  background: "var(--chat-input-bg)",
  boxShadow: "inset 0 1px 0 rgba(var(--fg-rgb),0.04)",
  overflow: "hidden",
  marginBottom: 6,
};

const FIELD: CSSProperties = {
  width: "100%",
  height: 30,
  padding: "0 8px",
  background: "#0e0e0e",
  color: "#ececec",
  border: "1px solid rgba(255,255,255,0.10)",
  borderRadius: 7,
  fontSize: 12.5,
  fontFamily: "inherit",
  outline: "none",
  boxSizing: "border-box",
};

/** A candidate chip: a project folder, or a saved server. */
const CHIP: CSSProperties = {
  fontSize: 11,
  padding: "3px 8px",
  borderRadius: 999,
  background: "var(--c-srf)",
  color: "var(--c-med)",
  border: "1px solid var(--c-brd)",
  cursor: "pointer",
};

const openRemoteSettings = () =>
  window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "Remote" } }));

/** The mode a spawn onto `c` takes when it names none: attach where run is
 *  off (a Windows client), else the server's default. */
function serverDefaultMode(c: RemoteConnectionView) {
  return platformRefusal() ? "attach" : c.default_mode;
}

/** Inline spawn card rendered in the staff transcript from a `spawn_form`
 *  block. Spawning is fully automatic — the backend auto-fills provider,
 *  model, permission mode, and the first task — so the pending states are
 *  what it couldn't pin: a saved server the spawn named (chips of the
 *  user's servers), or a folder. The folder is on the server for an agent
 *  that runs there (that server's folder browser), else on this machine.
 *  Once created, a compact result card. Create POSTs the completed spec to
 *  /api/sessions/spawn (the backend re-resolves human-ish edits). */
export function SpawnFormCard({ block }: { block: SpawnFormBlock }) {
  const setActiveSession = useAppStore((s) => s.setActiveSession);

  const [d, setD] = useState<SpawnSpecDraft>(block.draft ?? {});
  const [status, setStatus] = useState(block.status);
  const [createdId, setCreatedId] = useState(block.created_session_id);
  const [error, setError] = useState<string | undefined>(block.error);
  // The permission clamp refused the spawn: the agent would run with more
  // permissions than the agent that asked. Create then reads "Create anyway
  // in <mode>", and the user's click is the approval the server needs.
  const [refused, setRefused] = useState(!!block.clamp_refused);
  const mode = d.permission_mode || "default";
  // The new agent's provider: its session's once created, else the draft's.
  const tool = useAgentTool(createdId, d.tool);

  const set = (patch: Partial<SpawnSpecDraft>) => setD((prev) => ({ ...prev, ...patch }));
  const projectCandidates =
    block.gaps.find((g) => g.field === "project_path")?.candidates ?? [];

  // The saved server the spawn names: by id, else by name ignoring case.
  const connections = useRemoteStore((s) => s.connections);
  const states = useRemoteStore((s) => s.states);
  const serverGap = block.gaps.find((g) => g.field === "server");
  const byName = (name: string) =>
    connections.find((c) => c.name.toLowerCase() === name.toLowerCase());
  const wanted = d.server?.trim() || null;
  const conn = wanted ? connections.find((c) => c.id === wanted) ?? byName(wanted) : undefined;
  const needServer = !!serverGap && !conn;
  const serverName = conn?.name ?? wanted;
  const serverMode = d.mode ?? (conn ? serverDefaultMode(conn) : null);
  /** Where the agent goes: on the server (run), here with it (attach), or
   *  here alone (null). */
  const placement = serverName && !needServer ? serverMode : null;
  // The servers to pick from: the gap's, else the ones saved since.
  const serverChoices = serverGap?.candidates.length
    ? serverGap.candidates
    : connections.map((c) => c.name);

  // A card about a server reads the saved servers once, for their names,
  // modes and states.
  const wantsServers = !!block.draft?.server || !!serverGap;
  useEffect(() => {
    if (wantsServers) useRemoteStore.getState().refresh().catch(() => {});
  }, [wantsServers]);

  function pickServer(name: string) {
    const c = connections.find((x) => x.name === name) ?? byName(name);
    set({ server: c?.id ?? name, mode: d.mode ?? (c ? serverDefaultMode(c) : null) });
  }

  const canCreate = !!d.project_path?.trim() && !needServer && status !== "creating";

  async function pickFolder() {
    const w = window as unknown as {
      electronAPI?: { openFolderDialog?: () => Promise<string | null> };
    };
    const p = w.electronAPI?.openFolderDialog
      ? await w.electronAPI.openFolderDialog()
      : window.prompt("Project folder path");
    if (p) set({ project_path: p });
  }

  async function create() {
    setStatus("creating");
    setError(undefined);
    try {
      const s = await spawnSession({
        ...d,
        use_worktree: placement === "run" ? false : !!d.use_worktree,
        ...(placement ? { server: conn?.id ?? d.server, mode: placement } : {}),
        ...(refused ? { override_clamp: true } : {}),
      });
      setCreatedId(s.id as string);
      setStatus("created");
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setError(message);
      if (message.includes("permission clamp")) setRefused(true);
      setStatus("failed");
    }
  }

  if (status === "cancelled") return null;

  // ── Created — a plain inline line (NOT a boxed card), so the confirmation
  //    reads like a normal agent-dispatch note in the transcript. ──
  if (status === "created") {
    return (
      <div className="fade-in" style={{ margin: "2px 0 12px" }}>
      <AgentRow tool={tool}>
      <div
        style={{
          fontSize: 12.5,
          color: "var(--c-med)",
          lineHeight: 1.5,
          display: "flex",
          alignItems: "center",
          gap: 7,
          flexWrap: "wrap",
        }}
      >
        <span>
          Created agent{" "}
          <span style={{ color: "var(--c-high)", fontWeight: 500 }}>{d.title || "Agent"}</span>
          {placement === "run" ? <span style={{ color: "var(--c-dim)" }}> · on {serverName}</span> : null}
          {d.project_path ? <span style={{ color: "var(--c-dim)" }}> · {d.project_path}</span> : null}
          {placement === "attach" ? <span style={{ color: "var(--c-dim)" }}> · with {serverName}</span> : null}
        </span>
        {createdId && (
          <button
            onClick={() => setActiveSession(createdId)}
            onMouseEnter={(e) => { e.currentTarget.style.color = "var(--c-high)"; }}
            onMouseLeave={(e) => { e.currentTarget.style.color = "var(--c-med)"; }}
            style={{
              background: "none",
              border: "none",
              padding: 0,
              cursor: "pointer",
              color: "var(--c-med)",
              fontSize: 12.5,
              fontWeight: 500,
              textDecoration: "underline",
              textUnderlineOffset: 2,
            }}
          >
            Open
          </button>
        )}
      </div>
      </AgentRow>
      </div>
    );
  }

  // ── Pending: a server to pick, or a folder (on the server for run) ──
  const taskPreview = (d.first_task ?? "").trim();
  const header = needServer
    ? "Create agent — pick a server"
    : placement === "run"
      ? `Create agent — pick a folder on ${serverName}`
      : "Create agent — pick a folder";
  const projectChips = projectCandidates.length > 0 && !d.project_path && (
    <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
      {projectCandidates.map((c) => (
        <button key={c} onClick={() => set({ project_path: c })} style={CHIP}>
          {c.split(/[\\/]/).pop()}
        </button>
      ))}
    </div>
  );
  return (
    <div style={{ animation: "permCardIn 0.18s cubic-bezier(0.22,1,0.36,1) both" }}>
      <style>{`@keyframes permCardIn{from{opacity:0;transform:translateY(6px)}to{opacity:1;transform:translateY(0)}}`}</style>
      <AgentRow tool={tool} busy={status === "creating"}>
      <div style={SURFACE}>
        <div style={{ padding: "10px 12px", display: "flex", flexDirection: "column", gap: 8 }}>
          <div
            style={{
              fontFamily: MONO,
              fontSize: 10,
              letterSpacing: "0.12em",
              textTransform: "uppercase",
              color: "#a8a8a8",
              fontWeight: 600,
            }}
          >
            {header}
          </div>

          {/* Context line: which agent this folder is for. Everything else
              (provider/model/perm/task) is already resolved in the draft. */}
          <div style={{ fontSize: 12, color: "#c4c4c4", lineHeight: 1.5 }}>
            {d.title || "Agent"} · {d.tool || "auto provider"} · in{" "}
            <span style={{ fontFamily: MONO, color: refused ? "#e0706a" : "#c4c4c4" }}>{mode}</span> mode
            {placement === "run" ? ` · on ${serverName}` : placement === "attach" ? ` · with ${serverName}` : null}
            {taskPreview && !refused ? (
              <span style={{ color: "#6a6a6a" }}>
                {" — "}
                {taskPreview.length > 90 ? `${taskPreview.slice(0, 90)}…` : taskPreview}
              </span>
            ) : null}
          </div>

          {/* "Create anyway" overrides the clamp, so the card shows exactly
              what it approves: where, with what, in which mode, and the
              agent-written task in full. */}
          {refused && (
            <div data-testid="spawn-approval" style={{ display: "flex", flexDirection: "column", gap: 4 }}>
              <div style={{ fontSize: 11.5, color: "#a8a8a8", lineHeight: 1.6, fontFamily: MONO }}>
                <div>provider: {d.tool || "auto"}</div>
                <div>model: {d.model_name || "provider default"}</div>
                <div>template: {d.agent_template || "none"}</div>
                <div>mode: {mode}</div>
                {d.effort ? <div>effort: {d.effort}</div> : null}
                {placement ? (
                  <div>server: {serverName} · {placement === "run" ? "run on server" : "attached"}</div>
                ) : null}
                <div>folder: {d.project_path || "not picked yet"}</div>
              </div>
              <div style={{ fontSize: 11, color: "#a8a8a8", fontWeight: 600 }}>First task</div>
              <PermissionDetail command={d.first_task ?? ""} />
            </div>
          )}

          {needServer ? (
            serverChoices.length > 0 ? (
              <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                {serverChoices.map((name) => {
                  const c = byName(name);
                  return (
                    <button
                      key={name}
                      title={c ? pillFor(states[c.id] ?? c.state).label : undefined}
                      onClick={() => pickServer(name)}
                      style={CHIP}
                    >
                      {name}
                    </button>
                  );
                })}
              </div>
            ) : (
              <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: 8, fontSize: 12, color: "#c4c4c4" }}>
                You have no saved servers.
                <button onClick={openRemoteSettings} style={CHIP}>
                  Manage servers…
                </button>
              </div>
            )
          ) : placement === "run" ? (
            d.project_path ? (
              <button
                onClick={() => set({ project_path: null })}
                style={{ ...FIELD, textAlign: "left", cursor: "pointer", color: "#ececec" }}
              >
                {d.project_path}
              </button>
            ) : (
              <>
                <div style={{ border: "1px solid rgba(255,255,255,0.10)", borderRadius: 7, overflow: "hidden" }}>
                  <RemoteSshPanel
                    serverId={conn?.id ?? d.server}
                    only="run"
                    pickLabel="Use this folder"
                    onPick={({ path }) => set({ project_path: path, mode: "run" })}
                  />
                </div>
                {projectChips}
              </>
            )
          ) : (
            <>
              <button
                onClick={pickFolder}
                style={{
                  ...FIELD,
                  textAlign: "left",
                  cursor: "pointer",
                  color: d.project_path ? "#ececec" : "#7a7a7a",
                  borderColor: d.project_path ? "rgba(255,255,255,0.10)" : "#7C6AF7",
                }}
              >
                {d.project_path || "Pick a folder…"}
              </button>
              {projectChips}
            </>
          )}

          {error && <div style={{ fontSize: 11.5, color: "#e0706a" }}>{error}</div>}

          <div style={{ display: "flex", justifyContent: "flex-end", gap: 6 }}>
            <button
              onClick={() => setStatus("cancelled")}
              style={{
                height: 26,
                padding: "0 10px",
                background: "transparent",
                border: "none",
                borderRadius: 6,
                color: "#a8a8a8",
                fontSize: 12,
                fontWeight: 500,
                cursor: "pointer",
              }}
            >
              Cancel
            </button>
            <button
              onClick={create}
              disabled={!canCreate}
              style={{
                height: 26,
                padding: "0 11px",
                background: canCreate ? "#f5f5f5" : "rgba(255,255,255,0.15)",
                border: "1px solid #f5f5f5",
                borderRadius: 6,
                color: canCreate ? "#0a0a0a" : "#777",
                fontSize: 12,
                fontWeight: 600,
                cursor: canCreate ? "pointer" : "default",
              }}
            >
              {status === "creating" ? "Creating…" : refused ? `Create anyway in ${mode}` : "Create"}
            </button>
          </div>
        </div>
      </div>
      </AgentRow>
    </div>
  );
}
