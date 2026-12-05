import { Check, AlertTriangle, FileEdit, Lightbulb, Webhook, Command, BarChart3, Plug, FileText, Gauge } from "lucide-react";
import { ChatError } from "./chat-error";
import { formatUsd } from "@/lib/format";

/* ── Resource List Card ── */
/**
 * Generic staff-message card for grouped resource lists. Used by the new
 * /skills, /hooks, /commands, /usage and /mcp slash-command handlers
 * (Sprint 2): each renders zero-or-more sections, each section a tier
 * label (User / Project / Plugin / Bundled) plus its rows. Rows are
 * read-only by default; pass `onAction` on a row to surface an inline
 * button (Sprint 2 uses this for "Open file" / "Refresh probe" etc.).
 */
export type ResourceRow = {
  name: string;
  description?: string;
  enabled?: boolean;
  badge?: string;
  onAction?: () => void;
  actionLabel?: string;
};

export type ResourceSection = {
  title: string;
  rows: ResourceRow[];
  empty?: string;
};

export function ResourceListCard({ title, icon, sections, footer }: {
  title: string;
  icon?: React.ReactNode;
  sections: ResourceSection[];
  footer?: React.ReactNode;
}) {
  const totalRows = sections.reduce((n, s) => n + s.rows.length, 0);
  return (
    <div style={{ borderRadius: 10, border: "1px solid var(--border)", padding: "14px 16px", marginBottom: 12, background: "var(--card)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 6, marginBottom: 10 }}>
        {icon}
        <span style={{ fontSize: 13, fontWeight: 600, color: "var(--foreground)" }}>{title}</span>
        <span style={{ fontSize: 11, color: "var(--muted-foreground)", marginLeft: "auto" }}>{totalRows}</span>
      </div>
      {sections.map((s, si) => (
        <div key={si} style={{ marginBottom: si < sections.length - 1 ? 10 : 0 }}>
          <div style={{ fontSize: 10, fontWeight: 600, color: "var(--muted-foreground)", textTransform: "uppercase", letterSpacing: 0.4, marginBottom: 4 }}>
            {s.title}
          </div>
          {s.rows.length === 0 ? (
            <div style={{ fontSize: 12, color: "var(--muted-foreground)", padding: "4px 0", fontStyle: "italic" }}>{s.empty ?? "—"}</div>
          ) : (
            s.rows.map((r, ri) => (
              <div key={ri} style={{
                display: "flex", alignItems: "center", gap: 8,
                padding: "6px 0",
                borderBottom: ri < s.rows.length - 1 ? "1px solid var(--border)" : "none",
                opacity: r.enabled === false ? 0.5 : 1,
              }}>
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ fontSize: 12, fontWeight: 500, color: "var(--foreground)", display: "flex", alignItems: "center", gap: 6 }}>
                    <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{r.name}</span>
                    {r.badge && (
                      <span style={{ fontSize: 10, color: "var(--muted-foreground)", fontWeight: 400, flexShrink: 0 }}>
                        {r.badge}
                      </span>
                    )}
                  </div>
                  {r.description && (
                    <div style={{ fontSize: 11, color: "var(--muted-foreground)", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
                      {r.description}
                    </div>
                  )}
                </div>
                {r.onAction && <CardBtn label={r.actionLabel ?? "Open"} onClick={r.onAction} />}
              </div>
            ))
          )}
        </div>
      ))}
      {footer && (
        <div style={{ marginTop: 10, paddingTop: 8, borderTop: "1px solid var(--border)", fontSize: 11, color: "var(--muted-foreground)" }}>
          {footer}
        </div>
      )}
    </div>
  );
}

/* ── Resource cards (slash-command results) ──
 *
 * These wrap ResourceListCard with provider-specific shapes for the
 * /skills, /hooks, /commands (or /prompts), /usage and /mcp staff
 * messages produced by the chat-input dispatcher. Each renderer takes
 * the raw backend payload (`data.items` for inspector endpoints, the
 * stats overview shape for usage, the MCP store row for mcp) and
 * groups it into ResourceSection[].
 */

type ProviderItemDict = {
  kind: string;
  provider: string;
  name: string;
  source_tier: "system" | "user" | "project" | "plugin" | "bundled";
  path: string;
  namespace?: string | null;
  description?: string | null;
  enabled?: boolean;
};

const TIER_ORDER: Array<ProviderItemDict["source_tier"]> = ["bundled", "user", "project", "plugin", "system"];
const TIER_LABEL: Record<ProviderItemDict["source_tier"], string> = {
  bundled: "Bundled",
  user: "Global (~/)",
  project: "Project",
  plugin: "Plugin",
  system: "System",
};

function groupByTier(items: ProviderItemDict[], emptyHint: string): ResourceSection[] {
  if (items.length === 0) {
    return [{ title: "No items found", rows: [], empty: emptyHint }];
  }
  const byTier = new Map<ProviderItemDict["source_tier"], ProviderItemDict[]>();
  for (const it of items) {
    const arr = byTier.get(it.source_tier) ?? [];
    arr.push(it);
    byTier.set(it.source_tier, arr);
  }
  return TIER_ORDER.flatMap((tier) => {
    const list = byTier.get(tier);
    if (!list || list.length === 0) return [];
    return [{
      title: TIER_LABEL[tier],
      rows: list.map((it) => ({
        name: it.namespace ? `${it.namespace}:${it.name}` : it.name,
        description: it.description ?? it.path,
        enabled: it.enabled !== false,
      })),
    }];
  });
}

export function SkillsCard({ items, provider }: { items: ProviderItemDict[]; provider: string }) {
  return (
    <ResourceListCard
      title={`Skills — ${provider}`}
      icon={<Lightbulb size={14} style={{ color: "#a78bfa" }} />}
      sections={groupByTier(items, `No skills installed for ${provider}.`)}
      footer={items.length > 0 ? `${items.length} skill${items.length === 1 ? "" : "s"} discovered. Read-only — edit via the provider's settings file.` : undefined}
    />
  );
}

export function HooksCard({ items, provider }: { items: ProviderItemDict[]; provider: string }) {
  return (
    <ResourceListCard
      title={`Hooks — ${provider}`}
      icon={<Webhook size={14} style={{ color: "#f97316" }} />}
      sections={groupByTier(items, `No lifecycle hooks configured for ${provider}.`)}
      footer={items.length > 0 ? `${items.length} hook handler${items.length === 1 ? "" : "s"}. Read-only — edit via the provider's settings.json / config.toml.` : undefined}
    />
  );
}

export function CommandsCard({ items, provider, kind }: { items: ProviderItemDict[]; provider: string; kind: "commands" | "prompts" }) {
  const titleNoun = kind === "prompts" ? "Prompts" : "Commands";
  return (
    <ResourceListCard
      title={`${titleNoun} — ${provider}`}
      icon={kind === "prompts" ? <FileText size={14} style={{ color: "#22c55e" }} /> : <Command size={14} style={{ color: "#22c55e" }} />}
      sections={groupByTier(items, `No custom ${kind} found for ${provider}.`)}
    />
  );
}

/* ── Usage card ── */
type UsageData = {
  session_cost_usd?: number;
  session_input_tokens?: number;
  session_output_tokens?: number;
  account_cost_usd?: number;
  account_messages?: number;
  account_sessions?: number;
  model?: string;
};

export function UsageCard({ data }: { data: UsageData }) {
  const fmtUsd = (n: number | undefined) => n == null ? "—" : formatUsd(n, 4);
  const fmtNum = (n: number | undefined) => n == null ? "—" : n.toLocaleString();
  const sections: ResourceSection[] = [
    {
      title: "This session",
      rows: [
        { name: "Cost", description: fmtUsd(data.session_cost_usd) },
        { name: "Input tokens", description: fmtNum(data.session_input_tokens) },
        { name: "Output tokens", description: fmtNum(data.session_output_tokens) },
        ...(data.model ? [{ name: "Model", description: data.model }] : []),
      ],
    },
    {
      title: "Account total",
      rows: [
        { name: "Cost", description: fmtUsd(data.account_cost_usd) },
        { name: "Messages", description: fmtNum(data.account_messages) },
        { name: "Sessions", description: fmtNum(data.account_sessions) },
      ],
    },
  ];
  return (
    <ResourceListCard
      title="Usage"
      icon={<BarChart3 size={14} style={{ color: "#06b6d4" }} />}
      sections={sections}
    />
  );
}

/* ── Context window card ──
   Rendered by the `/context` slash command. Shows the latest turn's context
   fill (used vs. the model's cap) as a thin bar — mirrors the model picker's
   context-window footer so the two surfaces read the same. */
export function ContextCard({ usedTokens, maxTokens, percent }: { usedTokens: number; maxTokens: number; percent: number }) {
  const fmt = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(n >= 10000 ? 0 : 1)}k` : String(n));
  const pct = Math.max(0, Math.min(100, Math.round(percent)));
  const barColor = pct > 90 ? "#ef4444" : pct > 70 ? "#eab308" : "#22c55e";
  return (
    <div style={{ borderRadius: 10, border: "1px solid var(--border)", padding: "12px 14px", marginBottom: 12, background: "var(--card)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 6, marginBottom: 9 }}>
        <Gauge size={14} style={{ color: "#06b6d4" }} />
        <span style={{ fontSize: 13, fontWeight: 600, color: "var(--foreground)" }}>Context window</span>
        <span style={{ marginLeft: "auto", fontSize: 12, color: "var(--muted-foreground)", fontFamily: "var(--font-mono)" }}>
          {maxTokens > 0 ? `${fmt(usedTokens)} / ${fmt(maxTokens)}` : fmt(usedTokens)}
          <span style={{ marginLeft: 6 }}>{pct}%</span>
        </span>
      </div>
      <div style={{ height: 5, borderRadius: 3, background: "var(--accent)", overflow: "hidden" }}>
        <div style={{ width: `${pct}%`, height: "100%", background: barColor, borderRadius: 3, transition: "width 0.3s" }} />
      </div>
      {maxTokens > 0 && (
        <div style={{ marginTop: 8, fontSize: 11, color: "var(--muted-foreground)" }}>
          {fmt(Math.max(0, maxTokens - usedTokens))} tokens free for the next turn.
        </div>
      )}
    </div>
  );
}

/* ── MCP status card ── */
type McpServerRow = {
  name: string;
  status?: "connected" | "auth_needed" | "failed" | "checking";
  tool_count?: number;
  error?: string;
};

const STATUS_COLOR: Record<NonNullable<McpServerRow["status"]>, string> = {
  connected: "#22c55e",
  auth_needed: "#eab308",
  failed: "#ef4444",
  checking: "#3b82f6",
};

const STATUS_LABEL: Record<NonNullable<McpServerRow["status"]>, string> = {
  connected: "connected",
  auth_needed: "needs auth",
  failed: "failed",
  checking: "checking…",
};

export function MCPStatusCard({ servers }: { servers: McpServerRow[] }) {
  const sections: ResourceSection[] = servers.length === 0
    ? [{ title: "Servers", rows: [], empty: "No MCP servers configured." }]
    : [{
        title: "Servers",
        rows: servers.map((s) => {
          const status = s.status ?? "checking";
          return {
            name: s.name,
            description: s.error || (typeof s.tool_count === "number" ? `${s.tool_count} tool${s.tool_count === 1 ? "" : "s"}` : undefined),
            badge: STATUS_LABEL[status],
            enabled: status !== "failed",
          };
        }),
      }];
  return (
    <ResourceListCard
      title="MCP servers"
      icon={<Plug size={14} style={{ color: "#06b6d4" }} />}
      sections={sections}
      footer={servers.length > 0 ? (
        <span>
          {servers.filter(s => (s.status ?? "checking") === "connected").length}
          {" / "}
          {servers.length}
          {" connected. "}
          <span style={{ color: STATUS_COLOR.connected }}>●</span>{" connected "}
          <span style={{ color: STATUS_COLOR.auth_needed }}>●</span>{" needs auth "}
          <span style={{ color: STATUS_COLOR.failed }}>●</span>{" failed"}
        </span>
      ) : undefined}
    />
  );
}

/* ── Generic info card (for /effort, /permissions, errors) ── */
export function InfoCard({ title, message, tone = "info" }: { title: string; message: string; tone?: "info" | "warn" | "error" }) {
  // Errors render through the shared in-chat error surface so a failed
  // slash command looks like every other error (and is theme-aware).
  if (tone === "error") return <ChatError title={title} message={message} />;
  const color = tone === "warn" ? "#eab308" : "#3b82f6";
  return (
    <div style={{ borderRadius: 10, border: "1px solid var(--border)", padding: "10px 14px", marginBottom: 12, background: "var(--card)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 6, marginBottom: 4 }}>
        <AlertTriangle size={12} style={{ color }} />
        <span style={{ fontSize: 12, fontWeight: 600, color: "var(--foreground)" }}>{title}</span>
      </div>
      <div style={{ fontSize: 12, color: "var(--muted-foreground)" }}>{message}</div>
    </div>
  );
}

/* ── Mode-switch notice ──
   A `/plan` or `/yolo` confirmation, rendered as a PLAIN inline message (no card
   box) so it reads as a quiet status line, not an alert: a calm check + "Session
   mode switched to <b>Plan</b> mode." The bold word is the mode; the optional
   `note` carries the Codex/Gemini "applies on next spawn" hint. Theme-aware
   tokens, calm (non-green) success colour per the chat aesthetic. */
export function ModeNoticeCard({ mode, note }: { mode: string; note?: string }) {
  return (
    <div style={{
      display: "flex", alignItems: "flex-start", gap: 8,
      marginBottom: 18, fontSize: 13, lineHeight: 1.55,
    }}>
      <Check size={15} strokeWidth={2.25} style={{ flexShrink: 0, marginTop: 2, color: "var(--c-low)" }} />
      <span style={{ color: "var(--c-med)" }}>
        Session mode switched to{" "}
        <strong style={{ color: "var(--c-high)", fontWeight: 600 }}>{mode}</strong> mode.
        {note ? <span style={{ color: "var(--c-low)" }}>{note}</span> : null}
      </span>
    </div>
  );
}

/* ── Diff card (/diff) ──
   Working-tree git diff for the session's cwd, rendered read-only. Claude's
   native /diff is an interactive viewer (unavailable over `claude -p`), so
   Fleetify renders it from the GET /sessions/{id}/diff payload. */
export function DiffCard({ diff, files, isRepo }: { diff: string; files: number; isRepo: boolean }) {
  if (!isRepo) {
    return <InfoCard title="Not a git repository" message="This session's working directory isn't a git repository." tone="info" />;
  }
  if (!diff.trim()) {
    return <InfoCard title="No changes" message="The working tree is clean — nothing to diff." tone="info" />;
  }
  return (
    <div style={{ borderRadius: 10, border: "1px solid var(--border)", marginBottom: 12, background: "var(--card)", overflow: "hidden" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 6, padding: "10px 14px", borderBottom: "1px solid var(--border)" }}>
        <FileEdit size={14} style={{ color: "#06b6d4" }} />
        <span style={{ fontSize: 13, fontWeight: 600, color: "var(--foreground)" }}>Working-tree diff</span>
        <span style={{ marginLeft: "auto", fontSize: 11, color: "var(--muted-foreground)" }}>
          {`${files} file${files === 1 ? "" : "s"} changed`}
        </span>
      </div>
      <pre style={{ margin: 0, padding: "10px 14px", maxHeight: 360, overflow: "auto", fontSize: 11.5, lineHeight: 1.5, fontFamily: "var(--font-mono)", whiteSpace: "pre", color: "var(--foreground)" }}>
        {diff}
      </pre>
    </div>
  );
}

/* ── Memory files card (/memory) ──
   The CLAUDE.md memory files governing the session (project + user-global),
   from GET /sessions/{id}/memory-files. Distinct from Fleetify's session_memory
   notes — this is faithful to Claude Code's native /memory (CLAUDE.md). */
export function MemoryFilesCard({ files }: { files: Array<{ path: string; content: string; scope: string }> }) {
  if (!files || files.length === 0) {
    return <InfoCard title="No memory files" message="No CLAUDE.md found in the project or your home directory." tone="info" />;
  }
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10, marginBottom: 12 }}>
      {files.map((f) => (
        <div key={f.path} style={{ borderRadius: 10, border: "1px solid var(--border)", background: "var(--card)", overflow: "hidden" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8, padding: "10px 14px", borderBottom: "1px solid var(--border)" }}>
            <FileText size={14} style={{ color: "#a78bfa" }} />
            <span style={{ fontSize: 12, fontFamily: "var(--font-mono)", color: "var(--foreground)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{f.path}</span>
            <span style={{ marginLeft: "auto", fontSize: 10, fontWeight: 600, textTransform: "uppercase", letterSpacing: 0.4, color: "var(--muted-foreground)", flexShrink: 0 }}>{f.scope}</span>
          </div>
          <pre style={{ margin: 0, padding: "10px 14px", maxHeight: 280, overflow: "auto", fontSize: 11.5, lineHeight: 1.5, fontFamily: "var(--font-mono)", whiteSpace: "pre-wrap", color: "var(--foreground)" }}>
            {f.content}
          </pre>
        </div>
      ))}
    </div>
  );
}

/* ── Card Button ── */
function CardBtn({ label, icon, onClick, primary }: { label: string; icon?: React.ReactNode; onClick?: () => void; primary?: boolean }) {
  return (
    <button onClick={onClick} style={{
      display: "flex", alignItems: "center", gap: 4, padding: "5px 10px", borderRadius: 6,
      border: primary ? "none" : "1px solid var(--border)",
      background: primary ? "var(--foreground)" : "none",
      color: primary ? "var(--background)" : "var(--muted-foreground)",
      fontSize: 11, fontWeight: 500, cursor: "pointer", transition: "all 0.1s",
    }}
      onMouseEnter={e => { if (!primary) { e.currentTarget.style.borderColor = "var(--ring)"; e.currentTarget.style.color = "var(--foreground)"; } }}
      onMouseLeave={e => { if (!primary) { e.currentTarget.style.borderColor = "var(--border)"; e.currentTarget.style.color = "var(--muted-foreground)"; } }}
    >
      {icon}{label}
    </button>
  );
}
