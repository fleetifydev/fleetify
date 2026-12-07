/**
 * Settings → MCP → install an MCP bundle (`.mcpb`, formerly `.dxt`): the
 * bundle the user picked, what it is, and the settings it asks for. The
 * backend unpacks it and adds it as a local server for every agent.
 */
import { useState } from "react";
import { X } from "lucide-react";
import { installBundle, type BundleSummary } from "@/lib/mcp-api";

interface Props {
  bundle: BundleSummary | null;
  onClose: () => void;
  onInstalled: (server: string) => void;
}

export function McpbInstallDialog({ bundle, onClose, onInstalled }: Props) {
  const [values, setValues] = useState<Record<string, unknown>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!bundle) return null;

  const settings = Object.entries(bundle.user_config ?? {});

  const install = async () => {
    setError(null);
    setBusy(true);
    try {
      const server = await installBundle(bundle.id, values);
      onInstalled(server);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={overlay} onClick={onClose}>
      <div style={panel} onClick={(e) => e.stopPropagation()}>
        <div style={{ display: "flex", justifyContent: "space-between", marginBottom: 6 }}>
          <div style={{ fontSize: 15, fontWeight: 600, color: "var(--c-high)" }}>
            {bundle.display_name || bundle.name}
            {bundle.version ? <span style={{ color: "var(--c-dim)", fontWeight: 400 }}> · {bundle.version}</span> : null}
          </div>
          <button onClick={onClose} style={{ background: "none", border: "none", cursor: "pointer", color: "var(--c-dim)" }}>
            <X size={16} />
          </button>
        </div>
        {bundle.description && (
          <div style={{ fontSize: 12.5, color: "var(--c-low)", lineHeight: 1.5, marginBottom: 12 }}>
            {bundle.description}
          </div>
        )}
        <div style={{ fontSize: 11.5, color: "var(--c-dim)", marginBottom: 14 }}>
          Runs on this computer as the server “{bundle.server_name}”
          {bundle.server_type ? ` (${bundle.server_type})` : ""}, for every agent.
          {bundle.tools?.length ? ` ${bundle.tools.length} tools.` : ""}
        </div>

        {settings.map(([key, s]) => (
          <div key={key} style={{ marginBottom: 12 }}>
            <div style={{ fontSize: 11.5, fontWeight: 500, color: "var(--c-med)", marginBottom: 5 }}>
              {s.title || key}{s.required ? " *" : ""}
            </div>
            {s.type === "boolean" ? (
              <div style={{ display: "flex", gap: 6 }}>
                {[true, false].map((v) => {
                  const current = values[key] ?? s.default ?? false;
                  return (
                    <button
                      key={String(v)}
                      onClick={() => setValues((cur) => ({ ...cur, [key]: v }))}
                      style={{ ...segment, ...(current === v ? segmentOn : null) }}
                    >
                      {v ? "Yes" : "No"}
                    </button>
                  );
                })}
              </div>
            ) : (
              <input
                type={s.sensitive ? "password" : s.type === "number" ? "number" : "text"}
                placeholder={
                  s.type === "directory" ? "A folder path" : s.type === "file" ? "A file path" : s.default != null ? String(s.default) : ""
                }
                value={String(values[key] ?? "")}
                onChange={(e) =>
                  setValues((cur) => ({
                    ...cur,
                    [key]: s.type === "number" && e.target.value !== "" ? Number(e.target.value) : e.target.value,
                  }))
                }
                style={input}
              />
            )}
            {s.description && (
              <div style={{ fontSize: 11, color: "var(--c-dim)", marginTop: 4, lineHeight: 1.45 }}>{s.description}</div>
            )}
          </div>
        ))}

        {error && <div style={{ fontSize: 12, color: "#ef4444", margin: "8px 0" }}>{error}</div>}
        <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 10 }}>
          <button onClick={onClose} style={outline}>Cancel</button>
          <button onClick={install} disabled={busy} style={primary}>
            {busy ? "Installing…" : "Install"}
          </button>
        </div>
      </div>
    </div>
  );
}

const overlay: React.CSSProperties = {
  position: "fixed", inset: 0, zIndex: 1000,
  background: "rgba(0,0,0,0.55)",
  display: "flex", alignItems: "center", justifyContent: "center",
};
const panel: React.CSSProperties = {
  width: 480, maxHeight: "85vh", overflow: "auto",
  background: "var(--card)", borderRadius: 12,
  border: "1px solid var(--c-brd)",
  boxShadow: "0 20px 60px rgba(0,0,0,0.4)",
  padding: 20,
};
const input: React.CSSProperties = {
  width: "100%", boxSizing: "border-box",
  background: "var(--c-srf)", border: "1px solid var(--c-brd)",
  borderRadius: 7, padding: "7px 10px",
  fontSize: 13, color: "var(--c-high)", fontFamily: "inherit", outline: "none",
};
const segment: React.CSSProperties = {
  padding: "5px 12px", borderRadius: 7,
  background: "var(--c-srf)", color: "var(--c-med)",
  border: "1px solid var(--c-brd)", cursor: "pointer", fontSize: 12, fontWeight: 500,
};
const segmentOn: React.CSSProperties = { background: "var(--c-high)", color: "var(--card)" };
const outline: React.CSSProperties = {
  background: "none", border: "1px solid var(--c-brd2)",
  color: "var(--c-med)", borderRadius: 7,
  fontSize: 12, padding: "5px 12px", cursor: "pointer",
};
const primary: React.CSSProperties = {
  background: "var(--c-high)", border: "none",
  color: "var(--card)", borderRadius: 7,
  fontSize: 12, padding: "5px 14px", cursor: "pointer", fontWeight: 600,
};
