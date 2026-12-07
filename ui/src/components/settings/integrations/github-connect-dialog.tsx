/**
 * Connect GitHub: the OAuth or GitHub CLI choice, the connected account and
 * its organizations, and Disconnect, in a dialog. Opened by the GitHub
 * plugin's Connect (or Manage) and wherever a feature needs GitHub.
 */
import { X } from "lucide-react";
import { GitHubIntegrationTile } from "./github-integration-tile";

export function GitHubConnectDialog({ onClose }: { onClose: () => void }) {
  return (
    // Clicks stay in the dialog: it can open inside a clickable row.
    <div style={overlay} onClick={(e) => { e.stopPropagation(); onClose(); }}>
      <div style={panel} onClick={(e) => e.stopPropagation()} role="dialog" aria-label="Connect GitHub">
        <div style={{ display: "flex", alignItems: "center", marginBottom: 12 }}>
          <div style={{ flex: 1, fontSize: 14, fontWeight: 600, color: "var(--c-high)" }}>GitHub</div>
          <button type="button" onClick={onClose} aria-label="Close" style={closeBtn}>
            <X size={14} />
          </button>
        </div>
        <div style={{ fontSize: 12, color: "var(--c-low)", lineHeight: 1.5, marginBottom: 4 }}>
          Fleetify and your agents use this GitHub sign-in: pull requests, private repositories, and
          the GitHub plugin's tools.
        </div>
        <GitHubIntegrationTile />
        <div style={{ display: "flex", justifyContent: "flex-end", marginTop: 14 }}>
          <button type="button" onClick={onClose} style={doneBtn}>Done</button>
        </div>
      </div>
    </div>
  );
}

const overlay: React.CSSProperties = {
  position: "fixed", inset: 0, zIndex: 1000,
  background: "rgba(0,0,0,0.55)",
  display: "flex", alignItems: "center", justifyContent: "center",
  cursor: "default",
};
const panel: React.CSSProperties = {
  width: 520, maxHeight: "85vh", overflow: "auto",
  background: "var(--card)", borderRadius: 12,
  border: "1px solid var(--c-brd)",
  boxShadow: "0 20px 60px rgba(0,0,0,0.4)",
  padding: 20,
};
const closeBtn: React.CSSProperties = {
  display: "inline-flex", alignItems: "center", justifyContent: "center",
  width: 26, height: 26, borderRadius: 6,
  background: "transparent", border: "none",
  color: "var(--c-low)", cursor: "pointer",
};
const doneBtn: React.CSSProperties = {
  padding: "6px 16px",
  background: "var(--c-high)",
  color: "var(--card)",
  border: "none", borderRadius: 7,
  fontSize: 12.5, fontWeight: 600,
  cursor: "pointer",
};
