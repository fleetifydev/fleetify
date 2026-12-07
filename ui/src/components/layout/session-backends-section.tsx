/**
 * Sidebar → one section per session backend: another place whose sessions
 * this app shows (`lib/session-backends.ts`). Each section has the
 * backend's label, its status, its sessions, and a "New session" action
 * that starts one there (`NewBackendSessionDialog`); a session opens in the
 * chat view's backend mode.
 *
 * Shown only while the backend says it has session backends
 * (`useSessionBackendsFeature`); otherwise the sidebar is as it was. Nothing
 * of a backend's session is kept: the listing lives in memory, and a
 * section's open state too.
 */
import { useMemo, useState } from "react";

import { ChevronDown, ChevronRight, Plus } from "lucide-react";

import { ProviderLogo, providerName } from "@/components/ui/provider-logo";
import { StateMark, type MarkKind } from "@/components/ui/state-mark";
import { useSessionBackendsFeature } from "@/lib/features/server-features";
import {
  useSessionBackendsPolling,
  useSessionBackendsStore,
  type BackendSession,
  type BackendState,
  type SessionBackend,
} from "@/lib/session-backends";
import { useAppStore } from "@/stores/app-store";
import { NewBackendSessionDialog } from "./new-backend-session-dialog";

const HEADER_TEXT: React.CSSProperties = {
  fontSize: 10.5,
  fontWeight: 500,
  letterSpacing: 0.5,
  textTransform: "uppercase",
  color: "var(--c-ghost)",
};

/** A runtime state (`fleetify_session_runtime::SessionState`) as a mark. */
function markFor(state: string): MarkKind {
  if (state === "running" || state === "preparing" || state === "queued") return "work";
  if (state === "waiting_approval" || state === "parked") return "need";
  if (state === "failed") return "fail";
  return "idle";
}

function stateLabel(state: string): string {
  const kind = markFor(state);
  if (kind === "work") return "running";
  if (kind === "need") return "waiting for an answer";
  if (kind === "fail") return "stopped with an error";
  return "idle";
}

const STATUS_DOT: Record<BackendState, string> = {
  connected: "rgb(74,222,128)",
  connecting: "rgb(250,204,21)",
  unreachable: "var(--c-ghost)",
};

function matches(s: BackendSession, q: string): boolean {
  return [s.title, s.agent, providerName(s.agent)].some((v) => v.toLowerCase().includes(q));
}

function SessionRow({ session, active, onOpen }: {
  session: BackendSession;
  active: boolean;
  onOpen: () => void;
}) {
  const [hovered, setHovered] = useState(false);
  const label = session.title || "Untitled session";
  const kind = markFor(session.state);
  return (
    <button
      type="button"
      onClick={onOpen}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      title={`${label}\n${providerName(session.agent)} · ${stateLabel(session.state)}`}
      style={{
        display: "flex", alignItems: "center", gap: 10, width: "100%",
        padding: "6px 10px", borderRadius: 7, border: "none",
        cursor: "pointer", textAlign: "left", fontFamily: "inherit",
        background: active ? "var(--c-srf2)" : hovered ? "var(--c-srf)" : "transparent",
      }}
    >
      <span style={{
        display: "inline-flex", alignItems: "center", justifyContent: "center",
        width: 13, height: 13, flexShrink: 0,
        color: kind === "work" ? "var(--c-med)" : undefined,
      }}>
        <StateMark kind={kind} size={11} />
      </span>
      <span style={{
        flex: 1, minWidth: 0,
        fontSize: 13, lineHeight: "18px", fontWeight: active ? 600 : 400,
        color: kind === "work" || active ? "var(--c-high)" : "var(--c-med)",
        whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis",
      }}>
        {label}
      </span>
      <span style={{ display: "flex", flexShrink: 0, opacity: 0.8 }}>
        <ProviderLogo tool={session.agent} size={12} />
      </span>
    </button>
  );
}

function BackendSection({ backend, search }: { backend: SessionBackend; search: string }) {
  const [open, setOpen] = useState(true);
  const [starting, setStarting] = useState(false);
  const activeSessionId = useAppStore((s) => s.activeSessionId);
  const splitPaneIds = useAppStore((s) => s.splitPaneIds);
  const setActiveSession = useAppStore((s) => s.setActiveSession);
  const setMainView = useAppStore((s) => s.setMainView);

  const q = search.trim().toLowerCase();
  const sessions = useMemo(
    () => (q ? backend.sessions.filter((s) => matches(s, q)) : backend.sessions),
    [backend.sessions, q],
  );
  // A search that finds none of its sessions hides the section, as it
  // hides empty groups elsewhere in the sidebar.
  if (q && sessions.length === 0) return null;

  const unreachable = backend.status.state === "unreachable";
  return (
    <div style={{ paddingBottom: 8 }}>
      <div style={{ display: "flex", alignItems: "center" }}>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        style={{
          display: "flex", alignItems: "center", gap: 6, flex: 1, minWidth: 0,
          padding: "12px 4px 4px 10px", background: "none", border: "none",
          cursor: "pointer", textAlign: "left", fontFamily: "inherit",
        }}
      >
        <span
          aria-label={backend.status.state}
          title={backend.status.reason ?? undefined}
          style={{
            width: 6, height: 6, borderRadius: 3, flexShrink: 0,
            background: STATUS_DOT[backend.status.state],
          }}
        />
        <span style={{
          ...HEADER_TEXT, flex: 1, minWidth: 0,
          overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
        }}>
          {backend.label}
        </span>
        <span style={{
          fontSize: 11, color: "var(--c-ghost)",
          fontVariantNumeric: "tabular-nums", lineHeight: 1,
        }}>
          {sessions.length}
        </span>
        {open
          ? <ChevronDown size={11} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />
          : <ChevronRight size={11} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />}
      </button>
      {!unreachable && (
        <button
          type="button"
          onClick={() => setStarting(true)}
          title="New session"
          aria-label={`New session on ${backend.label}`}
          style={{
            display: "flex", alignItems: "center", justifyContent: "center",
            width: 20, height: 20, margin: "8px 6px 0 2px", padding: 0, flexShrink: 0,
            borderRadius: 5, border: "none", background: "none",
            color: "var(--c-ghost)", cursor: "pointer",
          }}
        >
          <Plus size={12} />
        </button>
      )}
      </div>
      {starting && <NewBackendSessionDialog backend={backend} onClose={() => setStarting(false)} />}
      {open && unreachable && (
        <div
          title={backend.status.reason ?? undefined}
          style={{ padding: "2px 10px 4px", fontSize: 12, lineHeight: "16px", color: "var(--c-dim)" }}
        >
          Can't reach {backend.label} right now
        </div>
      )}
      {open && sessions.map((s) => (
        <SessionRow
          key={s.id}
          session={s}
          active={splitPaneIds.length > 1 ? splitPaneIds.includes(s.id) : s.id === activeSessionId}
          onOpen={() => {
            // On the Fleet screen already (a local session, say), the
            // session opens in place: passing through Fleet's own view
            // first would count a visit to it.
            if (useAppStore.getState().mainView !== "fleet") setMainView("fleet");
            setActiveSession(s.id);
          }}
        />
      ))}
    </div>
  );
}

/** The sections of every session backend, while the backend has any. */
export function SessionBackendsSections({ search }: { search: string }) {
  const enabled = useSessionBackendsFeature();
  useSessionBackendsPolling(enabled);
  const backends = useSessionBackendsStore((s) => s.backends);
  if (!enabled) return null;
  return (
    <>
      {backends.map((backend) => (
        <BackendSection key={backend.id} backend={backend} search={search} />
      ))}
    </>
  );
}
