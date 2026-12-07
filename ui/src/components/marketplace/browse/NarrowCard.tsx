/**
 * NarrowCard — vertical layout for horizontal scroll rows.
 *
 *   ┌────────────────────────┐
 *   │ [logo] name      [Get] │
 *   │        by source       │
 *   │                        │
 *   │ description, 2 lines.  │
 *   │                        │
 *   │ version · tag          │
 *   └────────────────────────┘
 *
 * Outer surface is a div role=button so the inner Get button (which
 * calls install via stopPropagation) doesn't violate button-nesting.
 */
import { useState } from "react";
import { Package } from "lucide-react";
import type { CatalogPlugin } from "@/types/plugin";
import { PER_PROJECT_SCOPES_ENFORCED, pluginLabel, isBuiltInPlugin } from "@/types/plugin";
import { installFor, usePluginStore } from "@/stores/plugin-store";
import { inlinePluginIcon } from "@/lib/plugin-icon";

export function NarrowCard({
  plugin, onClick, onInstall,
}: {
  plugin: CatalogPlugin;
  onClick: () => void;
  onInstall?: () => void;
}) {
  const [hover, setHover] = useState(false);
  // Installed from this very source and path; and while per-project scopes
  // aren't enforced there's no scope to add, so the button opens the detail.
  const installed = usePluginStore(s => !!installFor(s.installs, plugin));
  // A built-in plugin (GitHub) is never added by hand: its button connects.
  const builtIn = isBuiltInPlugin(plugin.manifest.name, plugin.source_is_official);
  const opensDetail = builtIn || (installed && !PER_PROJECT_SCOPES_ENFORCED);
  const sources = usePluginStore(s => s.sources);
  const source = sources.find(s => s.id === plugin.source_id);

  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onClick}
      onKeyDown={e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onClick(); } }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      style={{
        display: "flex", flexDirection: "column",
        textAlign: "left",
        padding: "12px",
        background: hover ? "var(--c-srf)" : "var(--sidebar)",
        border: "1px solid",
        borderColor: hover ? "var(--c-brd)" : "var(--sidebar-border)",
        borderRadius: 10,
        cursor: "pointer",
        transition: "background 0.10s, border-color 0.10s",
        minHeight: 132,
      }}
    >
      {/* Header row: logo + name + Get */}
      <div style={{
        display: "flex", alignItems: "center", gap: 8,
        marginBottom: 8,
      }}>
        <div style={{
          width: 28, height: 28, flexShrink: 0,
          borderRadius: 6,
          background: "#ffffff",
          border: "1px solid var(--sidebar-border)",
          display: "flex", alignItems: "center", justifyContent: "center",
        }}>
          {inlinePluginIcon(plugin.manifest.icon) ? (
            <img
              src={inlinePluginIcon(plugin.manifest.icon)}
              alt=""
              referrerPolicy="no-referrer"
              style={{ width: 17, height: 17, objectFit: "contain" }}
              onError={(e) => { (e.currentTarget as HTMLImageElement).style.display = "none"; }}
            />
          ) : (
            <Package size={13} style={{ color: "#333" }} />
          )}
        </div>
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{
            fontSize: 12.5, fontWeight: 500, color: "var(--c-high)",
            lineHeight: 1.2,
            overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
          }}>{pluginLabel(plugin.manifest)}</div>
          {source && (
            <div style={{
              fontSize: 10.5, color: "var(--c-ghost)",
              lineHeight: 1.3, marginTop: 1,
              overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
            }}>by {source.name}</div>
          )}
        </div>
        <button
          onClick={e => {
            e.stopPropagation();
            if (opensDetail || !onInstall) { onClick(); return; }
            onInstall();
          }}
          style={{
            flexShrink: 0,
            padding: installed ? "3px 9px" : "3px 11px",
            fontSize: 11, fontWeight: 600,
            background: "var(--c-high)",
            color: "var(--card)",
            border: "none",
            borderRadius: 5,
            cursor: "pointer",
          }}
        >
          {builtIn ? "Connect" : installed ? (PER_PROJECT_SCOPES_ENFORCED ? "Add scope" : "Installed") : "Get"}
        </button>
      </div>

      {/* Description */}
      <p style={{
        flex: 1,
        margin: 0,
        fontSize: 11.5, color: "var(--c-dim)",
        lineHeight: 1.45,
        display: "-webkit-box",
        WebkitLineClamp: 2,
        WebkitBoxOrient: "vertical",
        overflow: "hidden",
      }}>
        {plugin.manifest.description}
      </p>

      {/* Footer: component count meta */}
      <div style={{
        marginTop: 10,
        display: "flex", alignItems: "center", gap: 10,
        fontSize: 10.5, color: "var(--c-ghost)",
        fontVariantNumeric: "tabular-nums",
      }}>
        <span>v{plugin.manifest.version}</span>
        {plugin.manifest.tags?.[0] && (
          <>
            <span style={{ opacity: 0.5 }}>·</span>
            <span>{plugin.manifest.tags[0]}</span>
          </>
        )}
      </div>
    </div>
  );
}
