/**
 * Sidebar → one section per session backend: another place whose sessions
 * this app shows (`lib/session-backends.ts`). Each section has the
 * backend's label, its status (with the backend's reason when it can't be
 * reached), its sessions, and a "New session" action that starts one there
 * (`NewBackendSessionDialog`); a session opens in the chat view's backend
 * mode.
 *
 * A session that waits on the person's answer has a marker on its row and
 * on its backend's header, and while any does, the window's title starts
 * with "Approval needed · <backend label>". Neither says anything of the
 * session: no title, prompt or command. Nothing goes outside the app (no
 * system notification).
 *
 * The listing's polling and the window title live in `SessionBackendsWatch`,
 * which the app's shell mounts once, so they go on while the sidebar is
 * collapsed; the sections only show the listing.
 *
 * Shown only while the backend says it has session backends
 * (`useSessionBackendsFeature`); otherwise the sidebar is as it was. Nothing
 * of a backend's session is kept: the listing lives in memory, and a
 * section's open state too.
 */
import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";

import { ChevronDown, ChevronRight, Plus } from "lucide-react";

import { ProviderLogo, providerName } from "@/components/ui/provider-logo";
import { StateMark, type MarkKind } from "@/components/ui/state-mark";
import { useSessionBackendsFeature } from "@/lib/features/server-features";
import {
  backendIdOf,
  isAwaitingAnswer,
  isDisplayOnlySession,
  useSessionBackendsPolling,
  useSessionBackendsStore,
  type BackendSession,
  type BackendState,
  type SessionBackend,
} from "@/lib/session-backends";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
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

/** The marker's colour: amber, for what waits on the person. */
const APPROVAL_DOT = "rgb(250,204,21)";

/** A small dot that says a session waits on an answer, and nothing else. */
function ApprovalDot() {
  return (
    <span
      role="img"
      aria-label="Approval needed"
      title="Approval needed"
      style={{ width: 6, height: 6, borderRadius: 3, flexShrink: 0, background: APPROVAL_DOT }}
    />
  );
}

/** The backend sessions that wait on the person's answer: as their backend
 *  lists them, or with a prompt open in the chat that follows them. */
function useAwaitingIds(backends: SessionBackend[]): ReadonlySet<string> {
  // A string, so the store's every update doesn't make a new set.
  const prompted = useChatStore((s) => {
    const ids: string[] = [];
    for (const [id, chat] of Object.entries(s.sessions)) {
      if (!isDisplayOnlySession(id)) continue;
      if (chat.permissionRequest || chat.askQuestion) ids.push(id);
    }
    return ids.sort().join("\n");
  });
  return useMemo(() => {
    const listed = new Set(backends.flatMap((b) => b.sessions.map((s) => s.id)));
    const awaiting = new Set(prompted ? prompted.split("\n").filter((id) => listed.has(id)) : []);
    for (const b of backends) {
      for (const s of b.sessions) if (isAwaitingAnswer(s.state)) awaiting.add(s.id);
    }
    return awaiting;
  }, [prompted, backends]);
}

/** The title the document and the window had before a prefix was put on. */
let baseDocumentTitle: string | null = null;
let baseWindowTitle: Promise<string> | null = null;
/** The last window title asked for, once it is set: each waits for the one
 *  before, so the last asked is the one the window keeps. */
let titleWrite: Promise<void> = Promise.resolve();

interface TitledWindow {
  title: () => Promise<string>;
  setTitle: (title: string) => Promise<void>;
}

/** The app's own window, in the desktop app; null in a browser. */
function appWindow(): TitledWindow | null {
  const tauri = (window as unknown as {
    __TAURI__?: { window?: { getCurrentWindow?: () => TitledWindow } };
  }).__TAURI__;
  try {
    return tauri?.window?.getCurrentWindow?.() ?? null;
  } catch {
    return null;
  }
}

/** Puts `prefix` in front of the document's and the window's title, or,
 *  with null, gives them back the titles they had. */
function setTitlePrefix(prefix: string | null): void {
  baseDocumentTitle ??= document.title;
  document.title = prefix ? `${prefix} — ${baseDocumentTitle}` : baseDocumentTitle;
  const win = appWindow();
  if (!win) return;
  const base = (baseWindowTitle ??= win.title().catch(() => "Fleetify"));
  // After the write before it: the window's calls may finish out of order,
  // and a prefix set late must not outlast the approval it was for.
  titleWrite = titleWrite
    .then(() => base)
    .then((title) => win.setTitle(prefix ? `${prefix} — ${title}` : title))
    .catch(() => { /* the window keeps the title it has */ });
}

/** While any of `labels`' backends has a session waiting on an answer, the
 *  window's title starts with "Approval needed · <labels>". */
function useApprovalTitle(labels: string[]): void {
  const prefix = labels.length > 0 ? `Approval needed · ${labels.join(", ")}` : null;
  useEffect(() => {
    if (prefix === null) return;
    setTitlePrefix(prefix);
    return () => setTitlePrefix(null);
  }, [prefix]);
}

function matches(s: BackendSession, q: string): boolean {
  return [s.title, s.agent, providerName(s.agent)].some((v) => v.toLowerCase().includes(q));
}

function SessionRow({ session, active, awaiting, onOpen }: {
  session: BackendSession;
  active: boolean;
  /** It waits on the person's answer: its row has the marker. */
  awaiting: boolean;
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
      {awaiting && <ApprovalDot />}
      <span style={{ display: "flex", flexShrink: 0, opacity: 0.8 }}>
        <ProviderLogo tool={session.agent} size={12} />
      </span>
    </button>
  );
}

function BackendSection({ backend, search, awaiting }: {
  backend: SessionBackend;
  search: string;
  /** The backend sessions that wait on an answer. */
  awaiting: ReadonlySet<string>;
}) {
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
  const anyAwaiting = backend.sessions.some((s) => awaiting.has(s.id));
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
        {anyAwaiting && <ApprovalDot />}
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
      {/* On the page: the sidebar would cut it off (its backdrop-filter holds
          what is position:fixed). */}
      {starting && createPortal(<NewBackendSessionDialog backend={backend} onClose={() => setStarting(false)} />, document.body)}
      {open && unreachable && (
        // The backend's own reason when it gives one, which tells apart
        // why (the service is out of reach, or the host is offline).
        <div style={{ padding: "2px 10px 4px", fontSize: 12, lineHeight: "16px", color: "var(--c-dim)" }}>
          {backend.status.reason ?? `Can't reach ${backend.label} right now`}
        </div>
      )}
      {open && sessions.map((s) => (
        <SessionRow
          key={s.id}
          session={s}
          awaiting={awaiting.has(s.id)}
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

/** Keeps the session backends' listing fresh while the backend has any
 *  (`useSessionBackendsPolling`), and the window's title saying when one of
 *  their sessions waits on an answer. Renders nothing. Mounted once, by the
 *  app's shell, so neither stops while the sidebar is collapsed or shows
 *  something else. */
export function SessionBackendsWatch() {
  const enabled = useSessionBackendsFeature();
  useSessionBackendsPolling(enabled);
  const backends = useSessionBackendsStore((s) => s.backends);
  const awaiting = useAwaitingIds(backends);
  const awaitingLabels = useMemo(() => {
    const ids = new Set(Array.from(awaiting, (id) => backendIdOf(id)));
    return backends.filter((b) => ids.has(b.id)).map((b) => b.label);
  }, [awaiting, backends]);
  useApprovalTitle(enabled ? awaitingLabels : []);
  return null;
}

/** The sections of every session backend, while the backend has any, from
 *  the listing `SessionBackendsWatch` keeps fresh. */
export function SessionBackendsSections({ search }: { search: string }) {
  const enabled = useSessionBackendsFeature();
  const backends = useSessionBackendsStore((s) => s.backends);
  const awaiting = useAwaitingIds(backends);
  if (!enabled) return null;
  return (
    <>
      {backends.map((backend) => (
        <BackendSection key={backend.id} backend={backend} search={search} awaiting={awaiting} />
      ))}
    </>
  );
}
