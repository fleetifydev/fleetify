/**
 * InventoryReview — what a plugin really installs, when its files hold more
 * than its listing declares. The backend reads the inventory from the
 * plugin's files and installs it only once the user has confirmed that
 * exact inventory. Used inline by InstallDialog, and by UpdateReviewDialog
 * for a manual update. Visual recipe matches the other marketplace dialogs.
 */
import { useEffect, useRef, useState } from "react";
import { AlertTriangle } from "lucide-react";
import { usePluginStore } from "@/stores/plugin-store";
import type { InventoryReview as Review } from "@/lib/plugin-update";

const KIND_LABELS: Record<string, string> = {
  mcp_servers: "MCP servers",
  hooks: "hooks",
  commands: "commands",
  skills: "skills",
  subagents: "sub-agents",
  templates: "agent templates and sub-agents",
  workflows: "workflows",
};

/** The warning, what exceeds the listing, and the full real inventory. */
export function InventoryList({ review }: { review: Review }) {
  const inv = review.inventory;
  const lists: [string, string[]][] = [
    ["Hooks", inv.hooks],
    ["Commands", inv.commands],
    ["Skills", inv.skills],
    ["Sub-agents", inv.subagents],
    ["Agent templates", inv.templates],
    ["Workflows", inv.workflows],
  ];
  return (
    <div
      style={{
        padding: "10px 12px",
        background: "rgba(250,204,21,0.08)",
        border: "1px solid rgba(250,204,21,0.35)",
        borderRadius: 7, fontSize: 12, color: "var(--c-high)",
        display: "flex", flexDirection: "column", gap: 8,
      }}
    >
      <div role="alert" style={{ display: "flex", gap: 6, alignItems: "center", color: "#facc15", fontWeight: 600 }}>
        <AlertTriangle size={13} />
        It ships more than its listing shows
      </div>
      <ul style={{ margin: 0, paddingLeft: 18, color: "var(--c-med)", lineHeight: 1.6 }}>
        {review.excess.map(e => (
          <li key={e.kind}>
            {e.found} {KIND_LABELS[e.kind] ?? e.kind} ({e.declared} listed)
          </li>
        ))}
      </ul>
      <div style={{ color: "var(--c-dim)" }}>It installs exactly this:</div>
      {inv.mcp_servers.length > 0 && (
        <InventorySection title="MCP servers">
          {inv.mcp_servers.map(s => (
            <li key={s.name}>
              <code>{s.name}</code>{" "}
              <span style={{ color: "var(--c-dim)", fontFamily: "var(--font-mono)", wordBreak: "break-all" }}>
                {s.url ?? [s.command, ...(s.args ?? [])].filter(Boolean).join(" ")}
              </span>
              {settingNames(s).map(line => (
                <div key={line} style={{ color: "var(--c-dim)", fontSize: 11 }}>{line}</div>
              ))}
            </li>
          ))}
        </InventorySection>
      )}
      {lists.filter(([, items]) => items.length > 0).map(([title, items]) => (
        <InventorySection key={title} title={title}>
          {items.map(n => <li key={n}><code>{n}</code></li>)}
        </InventorySection>
      ))}
    </div>
  );
}

/** What a server is given: the names only of its env vars, headers and
 *  sign-in settings; and, as the plugin's author wrote them, the commands
 *  its settings tell an agent to run. */
function settingNames(s: Review["inventory"]["mcp_servers"][number]): string[] {
  const out: string[] = [];
  if (s.env?.length) out.push(`env: ${s.env.join(", ")}`);
  if (s.headers?.length) out.push(`headers: ${s.headers.join(", ")}`);
  if (s.oauth?.length) out.push(`oauth: ${s.oauth.join(", ")} (not used: sign-in runs through discovery)`);
  for (const run of s.runs ?? []) out.push(`runs ${run}`);
  return out;
}

function InventorySection({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div>
      <div style={{
        fontSize: 10, fontWeight: 600, color: "var(--c-ghost)",
        textTransform: "uppercase", letterSpacing: "0.10em", marginBottom: 4,
      }}>{title}</div>
      <ul style={{ margin: 0, paddingLeft: 18, lineHeight: 1.6 }}>{children}</ul>
    </div>
  );
}

/** A manual update that ships more than its listing shows: list what it
 *  installs, and apply it only when the user says so. Several waiting
 *  (from "Update all") are shown one after another. */
export function UpdateReviewDialog() {
  const pending = usePluginStore(s => s.updateReviews[0]);
  if (!pending) return null;
  // Keyed by install, so each review in the queue starts with fresh state.
  return <ReviewDialog key={pending.id} pending={pending} />;
}

function ReviewDialog({ pending }: { pending: { id: string; review: Review } }) {
  const applyUpdate = usePluginStore(s => s.applyUpdate);
  const dismiss = usePluginStore(s => s.dismissUpdateReview);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const dialogRef = useRef<HTMLDivElement | null>(null);

  // Take focus when the review opens, give it back when it closes.
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    dialogRef.current?.focus();
    return () => before?.focus?.();
  }, []);

  // Close on Escape, and keep Tab inside the dialog.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy) {
        dismiss();
        return;
      }
      if (e.key !== "Tab" || !dialogRef.current) return;
      const focusable = Array.from(
        dialogRef.current.querySelectorAll<HTMLElement>("button:not([disabled]), a[href], [tabindex]:not([tabindex='-1'])"),
      );
      if (focusable.length === 0) {
        // Busy: its buttons are disabled. Keep focus on the dialog itself.
        e.preventDefault();
        dialogRef.current.focus();
        return;
      }
      const first = focusable[0]!;
      const last = focusable[focusable.length - 1]!;
      const active = document.activeElement;
      if (e.shiftKey && (active === first || active === dialogRef.current)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && (active === last || active === dialogRef.current)) {
        e.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [busy, dismiss]);

  const onConfirm = async () => {
    setBusy(true);
    setError(null);
    try {
      await applyUpdate(pending.id, { confirm_inventory: pending.review.fingerprint });
    } catch (e: unknown) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      onClick={busy ? undefined : dismiss}
      style={{
        position: "fixed", inset: 0, zIndex: 100,
        background: "rgba(0,0,0,0.55)",
        display: "flex", alignItems: "center", justifyContent: "center",
        padding: 20,
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="update-review-title"
        tabIndex={-1}
        onClick={e => e.stopPropagation()}
        style={{
          background: "var(--sidebar)",
          border: "1px solid var(--sidebar-border)",
          borderRadius: 12,
          padding: 22, width: "100%", maxWidth: 480,
          display: "flex", flexDirection: "column", gap: 14,
          maxHeight: "85vh", overflowY: "auto",
          boxShadow: "0 20px 50px rgba(0,0,0,0.45), 0 4px 12px rgba(0,0,0,0.25)",
          color: "var(--c-high)",
          outline: "none",
        }}
      >
        <h2 id="update-review-title" style={{ margin: 0, fontSize: 16, fontWeight: 600 }}>
          Review update to {pending.id}
        </h2>
        <InventoryList review={pending.review} />
        {error && <div style={{ fontSize: 12, color: "#f87171" }}>{error}</div>}
        <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
          <button
            type="button"
            onClick={dismiss}
            disabled={busy}
            style={{
              padding: "7px 14px", background: "transparent",
              border: "1px solid var(--sidebar-border)", borderRadius: 7,
              color: "var(--c-med)", cursor: busy ? "not-allowed" : "pointer",
              fontSize: 12, fontWeight: 500,
            }}
          >Cancel</button>
          <button
            type="button"
            onClick={() => void onConfirm()}
            disabled={busy}
            style={{
              padding: "7px 18px", background: "var(--c-high)", border: "none",
              borderRadius: 7, color: "var(--card)", cursor: busy ? "wait" : "pointer",
              fontSize: 12, fontWeight: 600,
            }}
          >{busy ? "Updating…" : "Update anyway"}</button>
        </div>
      </div>
    </div>
  );
}

/** Where an update, an uninstall or turning a plugin off moved the user's
 *  changes to a plugin's files. */
export function BackupNotices() {
  const notices = usePluginStore(s => s.backupNotices);
  const dismiss = usePluginStore(s => s.dismissBackupNotice);
  if (notices.length === 0) return null;
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6, marginBottom: 10 }}>
      {notices.map(n => (
        <div
          key={n.id}
          role="status"
          style={{
            display: "flex", alignItems: "center", gap: 8,
            padding: "8px 12px", borderRadius: 7,
            background: "rgba(250,204,21,0.08)", border: "1px solid rgba(250,204,21,0.35)",
            fontSize: 12, color: "var(--c-high)",
          }}
        >
          <span style={{ flex: 1, wordBreak: "break-all" }}>
            {`Your changes to ${n.id} were moved to ${n.path}`}
          </span>
          <button
            type="button"
            aria-label="Dismiss"
            onClick={() => dismiss(n.id)}
            style={{ background: "none", border: "none", cursor: "pointer", color: "var(--c-dim)" }}
          >×</button>
        </div>
      ))}
    </div>
  );
}

/** The backups of the last 30 days (how long they're kept), from the
 *  backend, so they're listed after a restart and after the launch sweep. */
export function RecentBackups() {
  const recent = usePluginStore(s => s.backups);
  if (recent.length === 0) return null;
  return (
    <div style={{ marginBottom: 10, fontSize: 12, color: "var(--c-med)" }}>
      <div style={{
        fontSize: 10, fontWeight: 600, color: "var(--c-ghost)",
        textTransform: "uppercase", letterSpacing: "0.10em", marginBottom: 4,
      }}>Backups of your changes (kept 30 days)</div>
      <ul style={{ margin: 0, paddingLeft: 18, lineHeight: 1.6 }}>
        {recent.map(b => (
          <li key={b.path} style={{ wordBreak: "break-all" }}>
            {`${b.plugin} · ${new Date(b.time).toLocaleString()} · ${b.path}`}
          </li>
        ))}
      </ul>
    </div>
  );
}
