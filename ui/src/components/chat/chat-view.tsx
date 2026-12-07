import { useEffect, useRef, useCallback, useState, useMemo, memo, type RefObject } from "react";
import { createPortal } from "react-dom";
import { ProviderLogo, providerName } from "@/components/ui/provider-logo";
import Lenis from "lenis";
import { useAppStore, COMPOSER_CHAT_KEY } from "@/stores/app-store";
import { useChatStore, selectSession, typeOutAssistantMessage, pushChatError, isRendererOnlyMessage } from "@/stores/chat-store";
import { wsManager, compactionOptimisticId, type FleetTurn, type SendOrigin } from "@/services/ws-manager";
import { ChatInput, type Attachment } from "./chat-input";
import { MessageContent, StreamingMessage } from "./message-content";
import { CompactionPill } from "./compaction-pill";
import { ContainerSetupPill } from "./container-setup-pill";
import { PermissionDialog } from "./permission-dialog";
import { PaneSessionProvider, paneOwnsInput } from "./pane-session-context";
import { CursorQuestionCard } from "./cursor-question-card";
import { CursorPlanCard } from "./cursor-plan-card";
import { SessionToolbar } from "./session-toolbar";
import { ExternalStatusLine } from "./external-status-line";
import { fetchMessages, fetchClaudeHistory, createSession, clearSessionMessages, updateSession as apiUpdateSession, stopSession, restartSession, analyzeFleetResponse, fetchAgentModels, planFleet, delegateFleet, type PlanDispatch } from "@/lib/api";
import { parseStoredMessage } from "@/lib/session-messages";
import { attachToolResults } from "@/lib/tool-results";
import { isFleetInputMessage } from "@/lib/agent-history";
import { registerConfigPatch } from "@/lib/session-config-sync";
import { usesInAppTitleBar, folderName } from "@/lib/utils";
import { neutralizeDirectives } from "@/lib/directives";
import { introNameFrom, renameSession } from "@/lib/session-titles";
import { runGoalOnFreshAgent } from "@/lib/fleet-hub";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { useProvidersConfig } from "@/hooks/use-providers-config";
import { useEscapeToStop, claimEscape } from "@/hooks/use-escape-to-stop";
import { useMarkViewed } from "@/hooks/use-mark-viewed";
import { isTerminalLinked, isRosterEligible } from "@/lib/cli-sessions";
import { resolveStartupDefault, hermesHealModel, HERMES_DEFAULT_SENTINEL, contextWindowForModel, buildPickerGroups, resolveDispatchTool } from "@/lib/picker-groups";
import { providers } from "@/lib/providers-api";
import { lineupUnverified, useDiscoveredModelsStore } from "@/stores/discovered-models-store";
import { resolveSessionModel, sendBlockMessage } from "@/lib/model-resolution";
import { isSessionEstablished, markSessionEstablished } from "@/lib/session-established";
import { FleetDecisionCard } from "./fleet-decision-card";
import { PlanPreviewCard } from "@/components/dashboard/fleet-panel/plan-preview-card";
import { BatchProgressCard } from "@/components/dashboard/fleet-panel/batch-progress-card";
import { useFleetStore, AUTO_CHAIN_CAP } from "@/stores/fleet-store";
import { OpenInMenu } from "@/components/layout/open-in-menu";
import { isLandingLayout } from "./landing-layout";
import { FleetRoots } from "@/components/fleet/fleet-roots";
import { FleetCockpit, FleetConversation } from "@/components/fleet/cockpit";
import { useFleetDive } from "@/components/fleet/dive-store";
import { PanelLeft, PanelRight, Trash2, X, Check, GitCompareArrows, ListTodo, Terminal as TerminalIcon, Play, FolderOpen, Layers, Copy, GitBranch, Sparkles, HelpCircle, Globe, Scissors, Loader2 } from "lucide-react";
import type { ContentBlock, ChatMessage } from "@/types/chat";
import type { Session } from "@/types/session";
import type { WorkspaceView } from "@/stores/app-store";
import { isViewSelectable } from "@/components/workspace/view-gate";
import { openExternalUrl } from "@/lib/links";
import { useFleetDemo } from "@/components/fleet/demo-fleet";
import { FleetUnavailable } from "@/components/fleet/fleet-unavailable";
import { FleetEarlyAccessNotice, FleetPlanBadge } from "@/components/fleet/fleet-plan";
import { useServerFeature } from "@/lib/features/server-features";
import { fleetAnswerText, fleetAskOf, isFleetAsk } from "@/lib/fleet-ask";
import { capture } from "@/lib/posthog";
import { messageSentProps } from "@/lib/product-facts";
import { useUsageStore } from "@/stores/usage-store";
import { isDisplayOnlySession, isLiveState, stopBackendSession, useBackendLinkStore, useBackendSession, useSessionCapabilities } from "@/lib/session-backends";
import { BackendComposer } from "./backend-composer";

/** Memoised message list — the filter + lastUserIdx + map() block
 *  was an inline IIFE inside ChatView, which re-renders on every
 *  streaming-token delta (it subscribes to streamingText to drive
 *  the live bubble below). 30 deltas/sec × full re-walk of every
 *  message (with content-block scan for the auto-intro marker)
 *  burns CPU producing JSX that React then has to diff against
 *  itself. Splitting into its own memo'd component means the work
 *  runs only when `messages` actually changes. MessageContent is
 *  React.memo'd downstream so the rows themselves bail out cheaply.
 *
 *  `latestUserMsgRef` is a ref object — stable across renders, so
 *  passing it as a prop doesn't invalidate memo. */
/** How many of the most-recent messages render at once. A long session
 *  with hundreds of messages otherwise puts every one in the DOM — each with
 *  markdown + Shiki code blocks — which bloats layout/paint and makes scroll
 *  + streaming janky. We cap the live window and let the user reveal older
 *  ones in chunks (the common case is reading the tail of a conversation). */
// Keep the initial render small so switching sessions stays smooth — each
// message runs a heavy markdown pipeline (react-markdown + KaTeX + Shiki) and
// the list remounts (keyed per session) on every switch, so rendering ~60
// synchronously stalled the main thread. The "Show earlier" button + scroll-up
// load older history on demand. No progressive expand (that prepended content
// and visibly shifted the scroll).
const MESSAGE_WINDOW = 12;
const MESSAGE_WINDOW_STEP = 80;

/** Stable empty list for the centered landing, where the scroll surface is
 *  collapsed to zero height and has nothing to show. A fresh `[]` per render
 *  would defeat MessageList's memo. */
const NO_MESSAGES: ChatMessage[] = [];

/** Model names for the welcome card's "Working in … with …" line. */
export const WELCOME_MODEL_LABELS: Record<string, string> = {
  "claude-opus-5-5": "Opus 5.5",
  // Earlier defaults, kept so sessions created before Opus 5.5 still get
  // the right label.
  "claude-opus-4-8": "Opus 4.8",
  "claude-opus-4-7": "Opus 4.7",
  "claude-sonnet-4-6": "Sonnet 4.6",
  "claude-haiku-4-5-20251001": "Haiku 4.5",
};

/** Keep the model chip honest: show an id the catalog still serves.
 *
 *  `resolveModelChip` only picks a LABEL, and it falls back to the embedded
 *  `CLI_MODEL_LABELS` map — so a model the catalog retired keeps rendering with
 *  a friendly name as if nothing happened. Selection validity is a different
 *  question, and the model system already has one gate for it
 *  (`resolveSessionModel`, used by startup, the composer and send). Routing the
 *  displayed id through the same gate makes the chip self-correcting on render:
 *  no event, no counter, no ordering to get wrong, and it covers every writer
 *  of that id (Settings' Fleet default, onboarding, a live catalog change).
 *
 *  Two deliberate pass-throughs: a null id stays null (the chip renders the
 *  session's own provider with a "Default" label — substituting a concrete
 *  model there is the bug that put a Codex face on a Gemini session), and an
 *  undiscovered provider is left alone, because "we could not reach the
 *  catalog" must never look like "your model is gone". */
export function resolveChipModel(
  tool: string,
  model: string | null | undefined,
  discovered: Record<string, { id: string; default?: boolean; active?: boolean }[]>,
): string | null {
  if (!model || tool === "auto") return model ?? null;
  const available = discovered[tool];
  if (!available || available.length === 0) return model;
  const r = resolveSessionModel(model, available);
  return r.status === "healed" ? r.model : model;
}

const MessageList = memo(function MessageList({
  messages,
  latestUserMsgRef,
}: {
  messages: ChatMessage[];
  latestUserMsgRef: React.RefObject<HTMLDivElement | null>;
}) {
  const [windowCount, setWindowCount] = useState(MESSAGE_WINDOW);

  // Filter out the silent auto-intro marker prompt even if a session
  // was created before the backend skip-persistence fix landed (those
  // rows still live in the DB). Belt-and-suspenders so the
  // [fleet:auto-intro] payload never shows in chat.
  //
  // Then each tool call gets the result that came in a later message, which
  // is how a conversation mirrored from the CLI is stored: without it, a
  // call the terminal user rejected reads like one that went through.
  const visible = useMemo(() => attachToolResults(messages.filter(m => {
    if (m.role !== "user") return true;
    const firstText = m.content.find(b => (b as { type: string }).type === "text") as { text?: string } | undefined;
    return !firstText?.text?.startsWith("[fleet:auto-intro]");
  })), [messages]);

  const hiddenCount = Math.max(0, visible.length - windowCount);
  const shown = hiddenCount > 0 ? visible.slice(-windowCount) : visible;
  // The agent histories Fleet read and the reports its agents handed back are
  // user rows too, each shown as a one-line note (`AgentHistoryNote`,
  // `AgentResultsNote`): the scroll anchor stays on what the user said.
  const lastUserIdx = shown.findLastIndex((m) => m.role === "user" && !isFleetInputMessage(m));

  return (
    <>
      {hiddenCount > 0 && (
        <button
          onClick={() => setWindowCount((c) => c + MESSAGE_WINDOW_STEP)}
          style={{
            display: "block", margin: "4px auto 16px",
            padding: "6px 14px", borderRadius: 7,
            background: "rgba(var(--fg-rgb),0.05)", border: "1px solid var(--c-brd)",
            color: "var(--c-med)", fontSize: 12, fontWeight: 500,
            cursor: "pointer", fontFamily: "inherit",
            transition: "background 0.12s, color 0.12s",
          }}
          onMouseEnter={(e) => { e.currentTarget.style.color = "var(--c-high)"; e.currentTarget.style.background = "rgba(var(--fg-rgb),0.09)"; }}
          onMouseLeave={(e) => { e.currentTarget.style.color = "var(--c-med)"; e.currentTarget.style.background = "rgba(var(--fg-rgb),0.05)"; }}
        >
          Show {Math.min(hiddenCount, MESSAGE_WINDOW_STEP)} earlier {hiddenCount === 1 ? "message" : "messages"}
          {hiddenCount > MESSAGE_WINDOW_STEP ? ` · ${hiddenCount} hidden` : ""}
        </button>
      )}
      {shown.map((m, i) => (
        // Native virtualization: off-screen messages skip layout + paint
        // entirely (content-visibility: auto), so scroll + initial layout cost
        // stay flat no matter how long the chat is. `contain-intrinsic-size`
        // reserves an estimated height for unrendered rows (the browser then
        // remembers each real size once measured), keeping the scrollbar stable.
        <div
          key={m.id}
          style={{
            contentVisibility: "auto",
            containIntrinsicSize: "auto 140px",
          } as React.CSSProperties}
        >
          <MessageContent
            message={m}
            msgRef={i === lastUserIdx ? latestUserMsgRef : undefined}
          />
        </div>
      ))}
    </>
  );
});

/** Escape aborts this chat's stream. Each chat view registers once.
 *
 *  A split view mounts one ChatView per pane, and every pane is on screen, so
 *  only the focused pane may own the key (`paneOwnsInput`, which also says why
 *  it keys on `focusedPaneIdx` and not `activeSessionId`). Window listeners
 *  fire in the order they were registered, which is the order the streams
 *  started. Without this gate, Escape stopped the pane that started streaming
 *  first, not the one the user was in.
 *
 *  The single (non-split) view has no `paneIdx`, so it always owns Escape.
 *  The permission cards follow the same rule: ChatView hands them `paneIdx`. */
export function usePaneEscapeToStop(
  surface: RefObject<Element | null>,
  paneIdx: number | undefined,
  streaming: boolean,
  onStop: () => void,
): void {
  const ownsEscape = useAppStore((s) => paneOwnsInput(paneIdx, s.focusedPaneIdx));
  useEscapeToStop(surface, streaming && ownsEscape, onStop);
}

interface ChatViewProps {
  /** When set, this ChatView instance is rendering inside a split-
   *  pane grid and is bound to THIS sessionId rather than the global
   *  activeSessionId. The store's activeSessionId still drives the
   *  sidebar's "selected" state and any Fleet-wide actions, but every
   *  internal session-scoped read inside this ChatView (messages,
   *  toolbar, input) routes through the override. */
  paneSessionId?: string | null;
  /** Pane's index in splitPaneIds — used to wire close/focus
   *  affordances back to the store. */
  paneIdx?: number;
  /** Click handler for the pane's close button — only rendered
   *  when this ChatView is inside the split grid. */
  onClosePane?: () => void;
  /** Rendered inside a surface that has its own header: this view's header steps aside. `true` hides its
   *  composer too (Fleet's own conversation, written in Fleet's composer); "header" keeps it (an agent dived
   *  into on Fleet's map keeps everything its own chat has: the branch strip, mode, model, attachments). */
  bare?: boolean | "header";
}

export function ChatView(props: ChatViewProps = {}) {
  const storeActiveSessionId = useAppStore((s) => s.activeSessionId);
  const composerOpen = useAppStore((s) => s.composer.open);
  const shown = props.paneSessionId !== undefined ? props.paneSessionId : storeActiveSessionId;
  // A session of another backend opens in a view of its own
  // (`lib/session-backends.ts`): none of the local view's loads, marks and
  // sends run for it. Keyed by session, so another one opens with a view of
  // its own, following its newest message.
  if (!composerOpen && shown && isDisplayOnlySession(shown)) {
    return <BackendChatView key={shown} sessionId={shown} paneIdx={props.paneIdx} onClosePane={props.onClosePane} />;
  }
  return <LocalChatView {...props} />;
}

function LocalChatView({ paneSessionId, paneIdx, onClosePane, bare }: ChatViewProps = {}) {
  // ── Granular app-store selectors ──
  // Was: a single destructure of useAppStore() — Zustand returns the
  // entire state, so every notification push, sidebar toggle, status
  // change, and session-list refresh re-rendered the chat surface.
  // With no React.memo on MessageContent (now fixed), each of those
  // re-renders cascaded through every message, every dispatch card,
  // and the input area. Per-field selectors return primitives or
  // function references (stable across renders) → re-render only
  // when the specific field actually changes.
  const storeActiveSessionId = useAppStore((s) => s.activeSessionId);
  // When mounted as a split-pane child, the prop wins; the global
  // activeSessionId is used as the fallback (i.e., legacy single
  // ChatView path remains unchanged).
  const activeSessionId    = paneSessionId !== undefined
    ? paneSessionId
    : storeActiveSessionId;
  const staffSessionId     = useAppStore((s) => s.staffSessionId);
  const sessions           = useAppStore((s) => s.sessions);
  const toggleSidebar      = useAppStore((s) => s.toggleSidebar);
  const setStaffSessionId  = useAppStore((s) => s.setStaffSessionId);
  const updateSession      = useAppStore((s) => s.updateSession);
  const addSession         = useAppStore((s) => s.addSession);
  const toggleRightPanel   = useAppStore((s) => s.toggleRightPanel);
  const addWorkspaceView   = useAppStore((s) => s.addWorkspaceView);
  const removeWorkspaceView = useAppStore((s) => s.removeWorkspaceView);
  const openWorkspaceViews = useAppStore((s) => s.openWorkspaceViews);
  // Pane-scoped right panel state — only used when this ChatView
  // is rendered inside a split-pane. The PanelViewMenu below
  // routes its toggle / view-pick through these instead of the
  // global ones in pane mode.
  const paneRightOpenById  = useAppStore((s) => s.paneRightOpen);
  const paneViewsById      = useAppStore((s) => s.paneWorkspaceViews);
  const togglePaneRight    = useAppStore((s) => s.togglePaneRightPanel);
  const paneAddView        = useAppStore((s) => s.paneAddWorkspaceView);
  const paneRemoveView     = useAppStore((s) => s.paneRemoveWorkspaceView);
  const transcriptFontScale = useAppStore((s) => s.transcriptFontScale);
  const rightPanelOpen     = useAppStore((s) => s.rightPanelOpen);
  // workspaceView (single-active legacy field) is no longer read here —
  // PanelViewMenu drives off the openWorkspaceViews multi-pick array.
  const sidebarCollapsed   = useAppStore((s) => s.sidebarCollapsed);
  // On Windows the dedicated title bar above the shell already owns
  // a sidebar toggle, so the chat-header toggle (and the macOS
  // traffic-light inset it lives in) is suppressed there.
  const inAppBar          = useMemo(() => usesInAppTitleBar(), []);
  const fleetAutoMode      = useAppStore((s) => s.fleetAutoMode);
  const toggleFleetAutoMode = useAppStore((s) => s.toggleFleetAutoMode);
  const beginDraft         = useAppStore((s) => s.beginDraft);
  const commitDraft        = useAppStore((s) => s.commitDraft);
  // Composer state — drives the "New session" compose surface. When
  // open AND no real session is active, chat-view renders the welcome
  // typewriter + folder picker + chat input bound to composer fields
  // instead of falling through to the Staff Agent. Replaces the old
  // local_only draft-session-in-sessions[] mechanism. See ComposerState
  // in app-store.ts for the rationale.
  const composer           = useAppStore((s) => s.composer);
  const composerOpen       = composer.open;
  const commitComposer     = useAppStore((s) => s.commitComposer);
  const setComposerField   = useAppStore((s) => s.setComposerField);

  // While composing we deliberately do NOT fall through to staffSessionId —
  // the compose surface owns the chat area and must not render the staff
  // chat behind it. effectiveSessionId is `null` in that case; render
  // paths gate on `isComposing` separately from `isControlCenter`.
  const effectiveSessionId = composerOpen
    ? null
    : (activeSessionId || staffSessionId);

  // Chat-store reads use the COMPOSER_CHAT_KEY sentinel while
  // composing — compose-time messages (welcome typewriter, folder
  // warnings) live there since the real session id doesn't exist yet.
  // closeComposer / commitComposer wipe the sentinel; nothing is
  // migrated to the new session.
  const chatStoreKey = composerOpen ? COMPOSER_CHAT_KEY : effectiveSessionId;
  const sessionState = useChatStore(selectSession(chatStoreKey));
  const { messages, streamingText, streamingThinking, isStreaming, permissionRequest, cursorQuestion, cursorPlan, askQuestion, compactionPill } = sessionState;
  // The Fleet card the user skipped (`lib/fleet-ask.ts`): it stays closed.
  const [skippedFleetAsk, setSkippedFleetAsk] = useState<string | null>(null);
  // True while the inline compaction status owns the feedback surface.
  // Lets us hide the streaming "Thinking…" UI for /compact since the
  // flow never runs an agent turn — it's app-owned summarisation.
  const compactionPillActive = compactionPill?.state === "running";

  const setMessages = useChatStore((s) => s.setMessages);
  const clearAllForSession = useChatStore((s) => s.clearAll);
  const ensureSession = useChatStore((s) => s.ensureSession);

  // Active session — direct lookup against the real sessions[]. The
  // legacy "draft session in sessions[]" mechanism is gone (see
  // ComposerState in app-store.ts); compose mode is signalled by
  // composer.open + a NULL activeSessionId. To avoid forking every
  // downstream consumer (SessionToolbar / ChatInput / handleAgentSend
  // …) we synthesise a virtual Session from composer fields for the
  // render layer ONLY — this object NEVER hits sessions[], the WS
  // layer, the sidebar, or any /detail poll. It exists for the next
  // ~10 lines of prop plumbing, full stop. `local_only: true` is set
  // on the virtual so the existing compose-mode UI gates (isDraft /
  // isLocalOnlyActive / SessionToolbar render gate) continue to work.
  const realActiveSession = useMemo<Session | undefined>(
    () => sessions.find((s) => s.id === activeSessionId),
    [sessions, activeSessionId],
  );
  const composerVirtualSession = useMemo<Session | undefined>(() => {
    if (!composerOpen) return undefined;
    // A complete-enough Session shape so SessionToolbar's
    // `useAppStore(s => s.sessions.find(...))` lookup miss is
    // tolerated. We don't push this into sessions[]; we just pass
    // it as `activeSession` to the render gates below.
    return {
      id: "__composer__",
      title: composer.title,
      project_path: composer.projectPath,
      group_path: "",
      tool: composer.tool,
      command: "",
      status: "idle",
      pinned: false,
      parent_id: null,
      worktree_path: null,
      worktree_branch: null,
      claude_session_id: composer.claudeSessionId,
      model_name: composer.modelName,
      permission_mode: composer.permissionMode,
      sandbox: composer.sandbox,
      effort: composer.effort,
      tool_overrides: composer.toolOverrides,
      session_mode: "interactive",
      order_idx: 0,
      created_at: new Date().toISOString(),
      last_accessed: null,
      notes: null,
      use_worktree: composer.useWorktree,
      local_only: true,
    };
  }, [
    composerOpen,
    composer.title,
    composer.projectPath,
    composer.tool,
    composer.modelName,
    composer.permissionMode,
    composer.sandbox,
    composer.effort,
    composer.toolOverrides,
    composer.useWorktree,
    composer.claudeSessionId,
  ]);
  const activeSession = realActiveSession ?? composerVirtualSession;
  // The bridge's own reading of the context window: the last model request's
  // tokens against the window the CLI reports. The fleet cards use the same
  // value, so the picker's bar and the cards agree.
  // Keyed on the session this view shows: in the Fleet hub that is the Staff
  // Agent (`effectiveSessionId`), which isn't the active session.
  const shownSession = useMemo<Session | undefined>(
    () => realActiveSession ?? sessions.find((s) => s.id === effectiveSessionId),
    [realActiveSession, sessions, effectiveSessionId],
  );
  const liveContext = useUsageStore((s) => (shownSession ? s.context[shownSession.id] : undefined));
  // Auto: the model its last message was routed to. Its window is the one
  // that counts, not the "auto" sentinel's.
  const routedTurn = useUsageStore((s) => (shownSession?.tool === "auto" ? s.routed[shownSession.id] : undefined));
  // Only while this view shows that row: the compose surface takes the view
  // over (`effectiveSessionId` is null then), and nothing was opened.
  useMarkViewed(realActiveSession?.id === effectiveSessionId ? realActiveSession : undefined);
  // The row this view shows mirrors a CLI conversation. Its messages can't
  // be cleared: the backend refuses, and the mirror would bring them back.
  const terminalLinked = !!realActiveSession
    && realActiveSession.id === effectiveSessionId
    && isTerminalLinked(realActiveSession);
  // Staff Agent row lookup — needed by the Fleet hub's ChatInput so
  // the model picker reflects the user's current Staff tool/model
  // pair instead of the hardcoded "claude-code" / undefined that ignored
  // any switch the user made.
  const staffSession = useMemo(
    () => sessions.find((s) => s.id === staffSessionId),
    [sessions, staffSessionId],
  );

  // Connected-provider default for the model chip's FALLBACK. On first open
  // (no staff session yet) — or any session/composer that hasn't set a tool —
  // show a provider + model the user can actually dispatch: the Fleet default
  // tile if it's connected, else the first connected tile + its first model,
  // instead of a hardcoded "claude-code" that may not be set up.
  const { tiles: providerTiles } = useProvidersConfig();
  // Persisted Fleet default model (fleet.config.json::defaultModel), written
  // by onboarding's fleet-model step. Loaded once on mount; the staff session
  // is created on the user's first send (well after this resolves), so the
  // seed below always sees it.
  const [persistedDefaultModel, setPersistedDefaultModel] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    void window.electronAPI?.getConfig?.().then((cfg) => {
      if (!cancelled) {
        setPersistedDefaultModel(
          ((cfg as { defaultModel?: string } | undefined)?.defaultModel) ?? null,
        );
      }
    });
    return () => {
      cancelled = true;
    };
  }, []);
  const startupDefault = useMemo(() => {
    const { tool, model } = resolveStartupDefault(providerTiles, persistedDefaultModel);
    return { tool: tool as import("@/types/session").AgentTool, model };
  }, [providerTiles, persistedDefaultModel]);
  const isLocalOnlyActive = activeSession?.local_only === true;
  // Live lineups, so the chip can check its id against what the catalog
  // actually serves right now (see resolveChipModel).
  const discoveredModels = useDiscoveredModelsStore((s) => s.models);

  const scrollRef = useRef<HTMLDivElement>(null);
  // Per-session scroll position memory — saved from actual DOM scrollTop.
  const sessionScrollPositions = useRef<Map<string, number>>(new Map());
  // Flag + value set on session switch, consumed by messages effect after
  // content renders — avoids the race where we scroll before DOM is ready.
  const shouldRestorePosition = useRef(false);
  const positionToRestore = useRef(0);
  // Set on session switch: the chat must open at the latest message, and the
  // pin must survive late-rendering content (markdown / images / code).
  const pinBottomOnLoad = useRef(true);
  const bottomRef = useRef<HTMLDivElement>(null);
  const latestUserMsgRef = useRef<HTMLDivElement>(null);
  const staffIdRef = useRef(staffSessionId);
  const creatingStaffRef = useRef(false);
  const loadedSessionsRef = useRef<Set<string>>(new Set());
  // Agents whose messages Fleet's home preloaded, so it doesn't fetch them
  // again. Kept apart from `loadedSessionsRef`, which means "the open
  // session's load has finished".
  const preloadedRef = useRef<Set<string>>(new Set());
  // Bumped whenever a session's initial message load settles. Refs don't
  // re-run effects, so the auto-intro gate below needs a state tick to
  // re-evaluate once `loadedSessionsRef` gains the active session.
  const [loadedTick, setLoadedTick] = useState(0);
  // ── Pagination state, per session ──
  // hasMoreRef[sid] = true means there's likely older history on the
  // server. Set to false once a fetch returns less than `limit`.
  // loadingMoreRef[sid] gates concurrent scroll-up fetches.
  // effectiveSessionIdRef carries the CURRENT session id for closures
  // (the scroll handler) that registered before the user navigated;
  // without it the closure reads the stale id from first mount and
  // paginates against the wrong session.
  const hasMoreRef = useRef<Map<string, boolean>>(new Map());
  const loadingMoreRef = useRef<Map<string, boolean>>(new Map());
  const effectiveSessionIdRef = useRef<string | null>(null);
  // Sessions that already had their auto-intro prompt fired. Without
  // this guard the effect below would re-fire every render the moment
  // its dependencies churned (e.g. activeSession reference changes
  // on store updates).
  const autoIntroFiredRef = useRef<Set<string>>(new Set());
  // Sessions whose auto-intro response has already been parsed for
  // a title. Without this guard the title-parse effect would fire on
  // every messages change forever.
  const autoIntroTitleParsedRef = useRef<Set<string>>(new Set());
  // Sessions that already got the post-analysis "ready when you are"
  // typewriter card appended. Same idea as the title-parsed guard —
  // we need a "fired-once" flag so a streaming-state churn doesn't
  // print the card a second time.
  const autoIntroReadyShownRef = useRef<Set<string>>(new Set());
  // Per-draft fired flag for the 10s welcome typewriter. Without it
  // the effect would re-fire every time the draft object reference
  // churned (every setDraftField call rebuilds the object), spamming
  // the chat with duplicate welcome messages.
  const draftWelcomeFiredRef = useRef<Set<string>>(new Set());

  const [scrollSpacer, setScrollSpacer] = useState(0);
  // Mirror of scrollSpacer for the rAF follow loop (avoids a stale closure).
  const scrollSpacerRef = useRef(0);
  useEffect(() => { scrollSpacerRef.current = scrollSpacer; }, [scrollSpacer]);
  const userScrolledUp = useRef(false);
  const scrollToUserMsg = useRef(false);
  const pinnedToExchange = useRef(false);
  const sendLock = useRef(false);
  // rAF handle for the smooth streaming auto-follow loop.
  const followRaf = useRef<number | null>(null);
  // Lenis smooth-wheel instance + its stable content element.
  const contentRef = useRef<HTMLDivElement>(null);
  const lenisRef = useRef<Lenis | null>(null);


  const [chatCtxMenu, setChatCtxMenu] = useState<{ x: number; y: number; text: string } | null>(null);
  // Stable, so the open menu's dismiss listeners are not re-added on every
  // streaming-token render of this view.
  const closeChatCtxMenu = useCallback(() => setChatCtxMenu(null), []);

  useEffect(() => { staffIdRef.current = staffSessionId; }, [staffSessionId]);

  // ── Prune the per-session ref Sets when sessions go away ──
  // Without this, autoIntroFiredRef / autoIntroTitleParsedRef /
  // autoIntroReadyShownRef / loadedSessionsRef accumulate every
  // session id this client has ever opened. Across weeks of use
  // (hundreds of session opens) the Sets become an unbounded leak.
  // Pruning is cheap: build a hash of currently-known ids, drop any
  // tracked id that isn't there. Runs only when the session-id list
  // actually changes (we hash to a string for the dep so a status
  // update doesn't churn this effect).
  const sessionIdSig = sessions.map(s => s.id).join(",");
  useEffect(() => {
    const live = new Set(sessions.map(s => s.id));
    const prune = (ref: React.MutableRefObject<Set<string>>) => {
      let dropped = false;
      for (const id of ref.current) {
        if (!live.has(id)) { ref.current.delete(id); dropped = true; }
      }
      return dropped;
    };
    prune(autoIntroFiredRef);
    prune(draftWelcomeFiredRef);
    prune(autoIntroTitleParsedRef);
    prune(autoIntroReadyShownRef);
    prune(loadedSessionsRef);
    prune(preloadedRef);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionIdSig]);

  // ── Traffic-light auto-align disabled ──
  // This effect used to measure the chat-header toggle's rendered
  // position and push the OS traffic lights to match its center.
  // The user wants the lights at the canonical top-left corner
  // (x:14, y:14) — set by Electron's BrowserWindow config — and
  // for them to STAY there. The renderer override silently moved
  // them back to (22, ~32) on every layout change, which is why
  // the main-process update kept "not taking effect". We leave
  // the IPC handler in main.cjs in case some future surface needs
  // it, but this hook no longer calls it.
  useEffect(() => { effectiveSessionIdRef.current = effectiveSessionId; }, [effectiveSessionId]);

  // Detect manual scroll so we can unpin and resume auto-scroll
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const onScroll = () => {
      if (sendLock.current) return;
      const distFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
      userScrolledUp.current = distFromBottom > 80;
      if (distFromBottom < 80) pinnedToExchange.current = false;

      // Continuously save actual DOM scrollTop per session so restore
      // is reliable regardless of animation state.
      const curSid = effectiveSessionIdRef.current;
      if (curSid && el.scrollTop > 0) {
        sessionScrollPositions.current.set(curSid, el.scrollTop);
      }

      // ── Infinite scroll: load older history when near top ──
      // Trigger when scrollTop drops below 200px AND we believe
      // there are more messages on the server AND no fetch is in
      // flight for this session. Preserves scroll position by
      // measuring scrollHeight before/after the prepend so the
      // user's reading anchor doesn't jump.
      const sid = effectiveSessionIdRef.current;
      // Local-only (compose-phase) sessions have no backend row;
      // fetching older history would 404. The welcome message's
      // timestamp would otherwise satisfy `oldest.timestamp` below
      // and fire one request. Look up via useAppStore.getState() so
      // the closure stays stable when activeSession identity churns.
      const sidIsLocalOnly = sid
        ? !!useAppStore.getState().sessions.find(s => s.id === sid)?.local_only
        : false;
      if (
        el.scrollTop < 200 &&
        sid &&
        !sidIsLocalOnly &&
        hasMoreRef.current.get(sid) !== false &&
        !loadingMoreRef.current.get(sid)
      ) {
        const cur = useChatStore.getState().sessions[sid]?.messages ?? [];
        if (cur.length === 0) return;
        const oldest = cur[0]!;
        if (!oldest.timestamp) return;
        loadingMoreRef.current.set(sid, true);
        const prevHeight = el.scrollHeight;
        const prevTop = el.scrollTop;
        fetchMessages(sid, { limit: 50, before: oldest.timestamp })
          .then((older) => {
            if (!Array.isArray(older) || older.length === 0) {
              hasMoreRef.current.set(sid, false);
              return;
            }
            const parsed = older.map(parseContent);
            const stillCur = useChatStore.getState().sessions[sid]?.messages ?? [];
            // Prepend; dedupe by id in case of overlap.
            const seen = new Set(stillCur.map((m) => m.id));
            const merged = [...parsed.filter((m) => !seen.has(m.id)), ...stillCur];
            useChatStore.getState().setMessages(sid, merged);
            if (older.length < 50) {
              hasMoreRef.current.set(sid, false);
            }
            // Restore scroll position so the user's reading anchor stays
            // put. Without this, prepending shoves their content down
            // the screen and the chat appears to "teleport".
            requestAnimationFrame(() => {
              const elNow = scrollRef.current;
              if (elNow) {
                const delta = elNow.scrollHeight - prevHeight;
                elNow.scrollTop = prevTop + delta;
              }
            });
          })
          .catch(() => { /* silent — next scroll-up will retry */ })
          .finally(() => { loadingMoreRef.current.set(sid, false); });
      }
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  // effectiveSessionId is read inside the handler — ESLint flags this
  // as a missing dep but we DON'T want to rebind the listener on every
  // session switch (it'd remount the scroll surface state). The closure
  // reads from store-fresh refs so always sees the current session.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // When messages change: decide what to do with scroll position.
  // Priority order:
  //  1. User just sent a message → pin to their message
  //  2. Session switch with saved position → restore it (after content renders)
  //  3. Not scrolled up, not pinned → auto-scroll to bottom (streaming / new msgs)
  //  4. User scrolled up → do nothing (respect their reading position)
  useEffect(() => {
    if (scrollToUserMsg.current) {
      // User just sent — jump to their message, resume auto-scroll
      scrollToUserMsg.current = false;
      userScrolledUp.current = false;
      shouldRestorePosition.current = false;
      requestAnimationFrame(() => {
        const el = latestUserMsgRef.current;
        const container = scrollRef.current;
        if (!el || !container) return;
        const elRect = el.getBoundingClientRect();
        const containerRect = container.getBoundingClientRect();
        const targetScrollTop = container.scrollTop + (elRect.top - containerRect.top) - 20;
        container.scrollTop = Math.max(0, targetScrollTop);
      });
    } else if (shouldRestorePosition.current && messages.length > 0) {
      // Returning to a visited session — restore exact DOM position.
      // One rAF ensures the new content has committed to DOM before we set scrollTop.
      shouldRestorePosition.current = false;
      const pos = positionToRestore.current;
      requestAnimationFrame(() => {
        const el = scrollRef.current;
        if (el) el.scrollTop = pos;
      });
    } else if (!userScrolledUp.current && !pinnedToExchange.current) {
      // New/unvisited session — pin to bottom (latest messages).
      const el = scrollRef.current;
      if (el) el.scrollTop = el.scrollHeight;
      if (pinBottomOnLoad.current) {
        // Just opened this chat: re-assert the bottom across a few frames so
        // late-rendering markdown / images / code highlighting (which grows the
        // content height AFTER this sync set) don't leave us above the last
        // message. Bails the moment the user scrolls up.
        pinBottomOnLoad.current = false;
        const pin = () => {
          const e = scrollRef.current;
          if (e && !userScrolledUp.current && !pinnedToExchange.current) {
            e.scrollTop = e.scrollHeight;
          }
        };
        requestAnimationFrame(pin);
        setTimeout(pin, 160);
      }
    }
  }, [messages]);

  useEffect(() => {
    if (isStreaming) return;
    if (scrollSpacer > 0) setScrollSpacer(0);
    pinnedToExchange.current = false;
    // Snap to the TRUE bottom once streaming ends. We re-snap a few times
    // because late work (syntax highlighting, table/markdown layout, images)
    // grows the content height AFTER the first jump — a single jump would
    // then rest a little above the real bottom. Bails if the user scrolled up.
    const snap = () => {
      const el = scrollRef.current;
      if (el && !userScrolledUp.current) el.scrollTop = el.scrollHeight;
    };
    const r = requestAnimationFrame(snap);
    const t1 = setTimeout(snap, 90);
    const t2 = setTimeout(snap, 240);
    return () => { cancelAnimationFrame(r); clearTimeout(t1); clearTimeout(t2); };
  }, [isStreaming, scrollSpacer]);

  // Smooth streaming auto-follow. Instead of hard-jumping scrollTop to the
  // bottom on every streamed token (which reads as a stuttery snap), run a
  // gentle rAF loop while streaming that EASES scrollTop toward the bottom —
  // ~16% of the remaining distance per frame, snapping the last few pixels.
  // New text glides into view. Stays subtle (no library); respects the pin
  // (user's message held at top after send) and the user scrolling up to
  // read — in both cases it simply doesn't follow.
  useEffect(() => {
    if (!isStreaming) {
      if (followRaf.current != null) { cancelAnimationFrame(followRaf.current); followRaf.current = null; }
      return;
    }
    const tick = () => {
      const el = scrollRef.current;
      if (el && !userScrolledUp.current) {
        // Tail the ACTUAL content bottom (excluding the bottom spacer that
        // pins the user's question at the top right after sending). Once the
        // streamed content grows past the fold we ease the viewport down so
        // the newest output stays visible — the page "follows" the agent.
        // The initial pin-at-top still holds while content is short (the
        // overflow check below is false), then hands off to the follow.
        const contentBottom = el.scrollHeight - scrollSpacerRef.current;
        const overflowsFold = contentBottom > el.scrollTop + el.clientHeight - 4;
        if (overflowsFold) {
          if (pinnedToExchange.current) pinnedToExchange.current = false;
          const target = Math.min(
            el.scrollHeight - el.clientHeight,
            contentBottom - el.clientHeight + 28,
          );
          const diff = target - el.scrollTop;
          if (diff > 0.5) el.scrollTop = diff < 8 ? target : el.scrollTop + diff * 0.16;
        }
      }
      followRaf.current = requestAnimationFrame(tick);
    };
    followRaf.current = requestAnimationFrame(tick);
    return () => {
      if (followRaf.current != null) { cancelAnimationFrame(followRaf.current); followRaf.current = null; }
    };
  }, [isStreaming]);

  // Smooth wheel/trackpad scrolling for the chat (subtle). Lenis eases the
  // wheel input on the messages container; it syncs from native scroll
  // events, so the existing pin / restore / infinite-up / streaming-follow
  // logic (which sets scrollTop directly) keeps working untouched. The
  // `prevent` heuristic lets nested scrollables (code blocks, diffs, tool
  // outputs) scroll natively instead of hijacking their wheel for the chat.
  useEffect(() => {
    const wrapper = scrollRef.current;
    const content = contentRef.current;
    if (!wrapper || !content) return;
    // Respect reduced-motion: skip the always-on 60fps Lenis RAF entirely and
    // fall back to native scroll (the manual scrollTop restore logic still
    // works with lenisRef.current === null). This is both an a11y requirement
    // AND the single biggest idle-power drain on the foreground window.
    const reduceMotion =
      typeof window !== "undefined" &&
      !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    if (reduceMotion) {
      lenisRef.current = null;
      return;
    }
    const lenis = new Lenis({
      wrapper,
      content,
      smoothWheel: true,
      lerp: 0.1,            // subtle — snappy, not floaty
      wheelMultiplier: 1,
      prevent: (node) => {
        // Walk up from the wheel target: if any element between it and the
        // chat wrapper is itself a scrollable that can move, let the browser
        // scroll THAT natively (don't smooth-scroll the whole chat).
        let el: HTMLElement | null = node as HTMLElement;
        while (el && el !== wrapper) {
          const oy = getComputedStyle(el).overflowY;
          if ((oy === "auto" || oy === "scroll") && el.scrollHeight > el.clientHeight + 1) {
            return true;
          }
          el = el.parentElement;
        }
        return false;
      },
    });
    lenisRef.current = lenis;
    // Drive the RAF loop ONLY while the document is visible. A hidden window
    // (minimized / background) has nothing to smooth-scroll, so the 60fps loop
    // is pure wasted wakeups/CPU/battery there — pause it on visibilitychange.
    let raf = 0;
    const loop = (time: number) => {
      lenis.raf(time);
      raf = requestAnimationFrame(loop);
    };
    const start = () => { if (!raf) raf = requestAnimationFrame(loop); };
    const stop = () => { if (raf) { cancelAnimationFrame(raf); raf = 0; } };
    const onVis = () => { if (document.hidden) stop(); else start(); };
    document.addEventListener("visibilitychange", onVis);
    if (!document.hidden) start();
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      stop();
      lenis.destroy();
      lenisRef.current = null;
    };
  }, []);

  // Reset scroll tracking on session switch.
  // Position is saved continuously in onScroll (DOM scrollTop — reliable).
  // We set shouldRestorePosition so the messages effect handles the actual
  // restore AFTER content has rendered, avoiding the race where we scroll
  // before Lenis knows the new content height.
  useEffect(() => {
    // Always open a chat at the LATEST message (standard chat UX). We used to
    // restore the mid-scroll position the user last left at, but that landed on
    // older messages and forced a manual scroll down every switch. Streaming /
    // new-message follow still works once the user is in the chat.
    shouldRestorePosition.current = false;
    userScrolledUp.current = false;
    pinBottomOnLoad.current = true;

    pinnedToExchange.current = false;
    scrollToUserMsg.current = false;
    sendLock.current = false;
  }, [effectiveSessionId]);

  // Shared message parser — lifted so both effects below can use it
  const parseContent = parseStoredMessage;

  // Load message history every time the user opens a session.
  //
  // Why this re-fetches every time (instead of caching per-session):
  // background dispatches land user messages in the target agent's DB
  // while that agent's chat isn't currently the active view (and so
  // its WebSocket isn't connected to receive `dispatch_incoming`).
  // If we trusted the in-memory cache, those messages would be
  // invisible to the user when they navigated back — a real bug,
  // observed in practice. Refetching on every session-open costs one
  // DB round-trip and keeps the chat truthful.
  //
  // Deps deliberately include only `effectiveSessionId` — previous
  // versions also depended on `sessions`, which changed on every SSE
  // status update (every ~5s) and caused refetch storms.
  useEffect(() => {
    if (!effectiveSessionId) return;
    ensureSession(effectiveSessionId);
    // "Loaded" has to mean this open's load, not an earlier one. A mark left
    // from before (Fleet's home preload once set it too, `preloadedRef` now)
    // made a session with no messages then look loaded with an empty chat
    // after messages had come in: the auto-intro fired before this fetch
    // landed, renamed the session to its folder (or a bold word of a reply)
    // and gave the agent a prompt nobody typed.
    loadedSessionsRef.current.delete(effectiveSessionId);

    // Local-only guard: a draft (compose-phase) session has no
    // backend row yet, so fetchMessages would 404 and flash a
    // per-session error state inside an otherwise-empty surface.
    const here = useAppStore.getState().sessions.find(s => s.id === effectiveSessionId);
    if (here?.local_only) {
      loadedSessionsRef.current.add(effectiveSessionId);
      return;
    }

    const state = useChatStore.getState().sessions[effectiveSessionId];
    // Skip refetch ONLY while a stream is in flight — overwriting the
    // store with stale DB state would clobber live message_delta tokens.
    if (state && state.isStreaming) {
      loadedSessionsRef.current.add(effectiveSessionId);
      return;
    }

    const ac = new AbortController();
    let cancelled = false;
    (async () => {
      try {
        // Initial load: latest 50 messages only. Older history is fetched
        // lazily when the user scrolls near the top (see the
        // scroll-up-to-load handler below). Cuts the chat-open render cost
        // on long conversations from "render 500 messages with markdown
        // re-parse" to "render 50".
        const msgs = await fetchMessages(effectiveSessionId, { limit: 50 });
        if (cancelled) return;
        if (Array.isArray(msgs) && msgs.length > 0) {
          setMessages(effectiveSessionId, msgs.map(parseContent));
          // Mark that there might be more to fetch when user scrolls up.
          // The exact "older messages exist" determination happens on the
          // first scroll-up fetch — if it returns < limit, we know we hit
          // the head and stop trying.
          hasMoreRef.current.set(effectiveSessionId, msgs.length >= 50);
        } else {
          // Read sessions via getState() so this effect doesn't depend
          // on the `sessions` array (avoids refetch storms on every
          // SSE status update).
          const allSessions = useAppStore.getState().sessions;
          const session = allSessions.find((s) => s.id === effectiveSessionId);
          // Preserve any locally-added messages (e.g. the AI welcome
          // injected by createDraftSession, or validation warnings)
          // when the server has nothing to return. Without this guard
          // the empty-array path would wipe the welcome the user just
          // saw flash on screen.
          const localMsgs = useChatStore.getState().sessions[effectiveSessionId]?.messages ?? [];
          // A terminal-linked row too. The backend mirrors its CLI
          // conversation into the stored messages, and this branch runs
          // only while there are none: a background row of an earlier
          // version that the mirror never reaches, or a row opened before
          // its first import. Without this it would open empty. Once the
          // mirror stores the conversation, under ids of its own, the page
          // it announces takes the place of what is read here
          // (ws-manager's `refreshMirror`), so nothing is on screen twice.
          if (session?.claude_session_id) {
            const history = await fetchClaudeHistory(effectiveSessionId).catch(() => []);
            if (cancelled) return;
            // Backend can return mixed shapes during a migration. Filter to
            // anything that at least looks like a ChatMessage so the UI
            // doesn't crash on malformed entries.
            const safe: ChatMessage[] = Array.isArray(history)
              ? (history as unknown[]).flatMap((h) =>
                  h && typeof h === "object" && "role" in (h as object)
                    ? [h as ChatMessage]
                    : [],
                )
              : [];
            if (safe.length > 0 || localMsgs.length === 0) {
              setMessages(effectiveSessionId, safe);
            }
          } else if (localMsgs.length === 0) {
            setMessages(effectiveSessionId, []);
          }
        }
      } catch {
        const localMsgs = useChatStore.getState().sessions[effectiveSessionId]?.messages ?? [];
        if (!cancelled && localMsgs.length === 0) setMessages(effectiveSessionId, []);
      } finally {
        if (!cancelled) {
          loadedSessionsRef.current.add(effectiveSessionId);
          setLoadedTick((t) => t + 1);
        }
      }
    })();
    return () => { cancelled = true; ac.abort(); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [effectiveSessionId]);

  // Pre-warm the WebSocket for the session the user is currently viewing so
  // there's no handshake delay when they press send. The manager keeps the
  // socket alive across navigation, which is the whole point of this refactor.
  //
  // Local-only guard: a compose-phase session lives only in renderer
  // state — the backend has never seen its id. Subscribing to
  // /ws/sessions for it makes the multiplex socket immediately reply
  // "Session not found", which the renderer surfaces as a system
  // "Task failed" message inside the empty draft. We skip the connect
  // entirely until commitDraft swaps in a real backend row.
  useEffect(() => {
    if (!effectiveSessionId) return;
    if (isLocalOnlyActive) return;
    wsManager.ensureConnected(effectiveSessionId).catch(() => {});
    // Race-recovery for Fleet → target dispatches. If this session is
    // currently the target of an in-flight dispatch (global
    // `dispatchPreviews[sid]` entry exists, set by the staff's
    // dispatch_ack handler in ws-manager), bootstrap `isStreaming` here
    // even if the per-target `dispatch_incoming` event was missed —
    // which used to happen when the target was unsubscribed at
    // dispatch time and the proactive ensureConnected from dispatch_ack
    // landed milliseconds after the bridge had already emitted its
    // `dispatch_incoming`. The defense-in-depth pair (proactive
    // subscribe + this mount-time bootstrap) closes the window.
    // Without this, the "Thinking…" indicator stayed invisible inside
    // the target's chat even though the agent was clearly working.
    const chat = useChatStore.getState();
    if (chat.dispatchPreviews[effectiveSessionId] && !chat.sessions[effectiveSessionId]?.isStreaming) {
      chat.setIsStreaming(effectiveSessionId, true);
    }
  }, [effectiveSessionId, isLocalOnlyActive]);

  const sendViaWs = useCallback(async (text: string, sessionId: string, attachments?: Attachment[], origin: SendOrigin = "user") => {
    scrollToUserMsg.current = true;
    pinnedToExchange.current = true;
    sendLock.current = true;
    setTimeout(() => { sendLock.current = false; }, 600);
    setScrollSpacer(typeof window !== "undefined" ? window.innerHeight : 900);

    // Pre-send model guard. The session's persisted model_name may be stale
    // (removed from the catalog). Heal it to the provider default silently +
    // persist (so the next send is clean) and proceed; only BLOCK when the
    // provider is known + connected yet has zero models to fall back to
    // (status "missing"). Mirrors openComposer's resolve idiom. This complements
    // the backend dispatch guard (B2, HTTP providers) by covering CLI/ACP agents
    // and giving instant in-chat feedback.
    //
    // FAIL-OPEN: any error resolving the catalog/groups must never block a
    // legitimate send — the whole block is best-effort and falls through to the
    // send on throw. "auto" is Fleet's cross-provider router (no pinned model),
    // so it's exempt entirely.
    try {
      const session = useAppStore.getState().sessions.find((s) => s.id === sessionId);
      if (session && session.tool !== "auto") {
        const tiles = (await providers.listCatalog()).tiles ?? [];
        const discovered = useDiscoveredModelsStore.getState().models;
        const groups = buildPickerGroups(
          tiles,
          tiles.filter((t) => t.spec.kind === "cli" && t.connected).map((t) => t.spec.id),
          discovered,
        );
        const dispatchTool = resolveDispatchTool(session.tool);
        // An agent whose live lineup isn't known yet (no picker opened since
        // launch) has only its static fallback to heal against: proceed with
        // the session's own pick ("unverified") rather than undo it.
        const unverified = lineupUnverified(dispatchTool, discovered);
        const provModels = unverified ? [] : (groups.find((g) => g.id === dispatchTool)?.models ?? []);
        // providerKnownEmpty: only assert when the provider tile EXISTS and is
        // connected but the resolved group has no models — i.e. we genuinely
        // know the provider yet have nothing to heal to. Otherwise leave false
        // so resolveSessionModel reports "unverified" (fail-open) on an empty
        // list (cold-start race / transient discovery miss) and we never block.
        const tile = tiles.find((t) => t.spec.id === dispatchTool);
        const providerKnownEmpty = !unverified && !!tile && tile.connected && provModels.length === 0;
        const r = resolveSessionModel(session.model_name ?? null, provModels, { providerKnownEmpty });
        if (r.status === "healed") {
          // Persist the corrected model the same way the toolbar picker does
          // (handleModelChange): optimistic store update + a tracked PATCH the
          // WS send waits on, so the message dispatches with the healed model.
          updateSession(sessionId, { model_name: r.model });
          registerConfigPatch(sessionId, apiUpdateSession(sessionId, { model_name: r.model }));
        }
        const block = sendBlockMessage(r);
        if (block) { pushChatError(sessionId, block); sendLock.current = false; return; }
      }
    } catch (err) {
      // Never block on a guard failure — log and proceed to send.
      console.error("pre-send model guard failed (proceeding):", err);
    }

    try {
      await wsManager.send(sessionId, text, attachments, origin);
    } catch (err) {
      console.error("send failed:", err);
    }
  }, [updateSession]);

  const handleStop = useCallback(() => {
    if (effectiveSessionId) wsManager.abort(effectiveSessionId);
  }, [effectiveSessionId]);

  // Global ESC to abort streaming. In a split view, only the focused pane's.
  const surfaceRef = useRef<HTMLDivElement>(null);
  usePaneEscapeToStop(surfaceRef, paneIdx, isStreaming, handleStop);

  const handleModelChange = useCallback((sessionId: string, modelId: string) => {
    updateSession(sessionId, { model_name: modelId });
    // Track the PATCH so the next WS send waits for it to commit — otherwise
    // the message dispatches with the previous model (cross-channel race).
    registerConfigPatch(sessionId, apiUpdateSession(sessionId, { model_name: modelId }));
  }, [updateSession]);

  // Heal Hermes sessions persisted with the "default" placeholder. Hermes seeds
  // "default" (a sentinel meaning "use whatever `hermes model` is configured")
  // as a session's model_name when the session is created before discovery; the
  // chip then reads the unhelpful "Hermes (configured model)" forever — even
  // across restarts (resolveModelChip maps "default" to that static label). Once
  // discovery reports Hermes' real configured model, rewrite model_name to it so
  // the actual model shows AND survives the next launch. `hermesHealModel` only
  // fires on "default", so an explicit pick is never overwritten.
  const healTarget = sessions.find((s) => s.id === effectiveSessionId);
  // AgentTool intentionally omits some agent ids (e.g. "hermes-agent") — the backend
  // keys off the bare string — so compare as a plain string.
  const healTool: string | undefined = healTarget?.tool;
  const healModel = healTarget?.model_name;
  useEffect(() => {
    const sid = effectiveSessionId;
    if (!sid || healTool !== "hermes-agent" || healModel !== HERMES_DEFAULT_SENTINEL) return;
    let cancelled = false;
    void fetchAgentModels("hermes-agent", "").then(({ current }) => {
      if (cancelled) return;
      const healed = hermesHealModel("hermes-agent", HERMES_DEFAULT_SENTINEL, current);
      if (!healed) return;
      updateSession(sid, { model_name: healed });
      registerConfigPatch(sid, apiUpdateSession(sid, { model_name: healed }));
    });
    return () => {
      cancelled = true;
    };
  }, [effectiveSessionId, healTool, healModel, updateSession]);

  const handleClearChat = useCallback(async () => {
    // Compose mode has no session row to clear on the backend —
    // `effectiveSessionId` is null there, so this used to bail immediately and
    // the header button was a dead control (it shows once a folderless send
    // has stacked up warnings). Clearing the sentinel key drops exactly the
    // transient compose-time messages and returns the surface to its pristine
    // centered state, which is what "Clear chat" means here.
    if (composerOpen && !activeSessionId) {
      useChatStore.getState().clearSession(COMPOSER_CHAT_KEY);
      return;
    }
    if (!effectiveSessionId) return;
    // Emptying the chat must NOT hand the session back to the setup phase.
    // Without this latch the wiped message list read as "brand new": the
    // folder/worktree setup row returned on a session that was long past it,
    // the branch strip disappeared, and the auto-intro re-fired — starting the
    // agent on a prompt nobody typed the next time the session was opened.
    markSessionEstablished(effectiveSessionId);
    try {
      await clearSessionMessages(effectiveSessionId);
      // The cleared chat starts a fresh CLI conversation: drop the last
      // context reading too, or the bar keeps showing the old fill until the
      // next turn. Only once the backend cleared it: a failed clear leaves
      // the conversation, and its context, as they were.
      useUsageStore.getState().clearContext(effectiveSessionId);
    } catch { /* best effort */ }
    clearAllForSession(effectiveSessionId);
    loadedSessionsRef.current.delete(effectiveSessionId);
  }, [composerOpen, activeSessionId, effectiveSessionId, clearAllForSession]);

  // ── Home delegation (the composer as a "delegate a goal" input) ──
  // On the hub, when the Fleet mode is copilot/auto, the typed message is a
  // GOAL: it gets planned across the fleet and previewed inline above the
  // composer (copilot) or dispatched immediately (auto), instead of opening the
  // staff chat. Manual / refine-only keep the normal staff chat untouched.
  const fleetGlobalMode = useFleetStore(s => s.globalMode);
  const setActiveBatch = useFleetStore(s => s.setActiveBatch);
  const clearActiveBatch = useFleetStore(s => s.clearActiveBatch);
  const delegateBatchId = useFleetStore(s => s.activeBatchId);
  const [delegatePhase, setDelegatePhase] = useState<"idle" | "planning" | "preview" | "tracking">("idle");
  const [delegatePlan, setDelegatePlan] = useState<{ dispatches: PlanDispatch[]; summary: string } | null>(null);
  // Retained so the "no agents → create one" fallback can re-send the goal to a
  // freshly-spawned agent.
  const [delegateGoal, setDelegateGoal] = useState("");

  // Staff agent send — creates the session lazily if it doesn't exist yet.
  const handleStaffSend = useCallback(async (text: string, attachments?: Attachment[]) => {
    if (text.trim() === "/new") { void beginDraft(); return; }

    // Home-delegation intercept (hub only — handleStaffSend is wired solely when
    // isControlCenter). copilot/auto → the message is a fleet goal: plan it, and
    // in auto dispatch it immediately. Skip slash commands (/status, /compact, …)
    // and compaction payloads — those keep their own handlers below. Manual /
    // refine-only fall through to the normal staff send.
    if (text.trim() && !text.trim().startsWith("/") && !text.startsWith("[fleet:compaction]")) {
      const gMode = useFleetStore.getState().globalMode;
      if (gMode === "copilot" || gMode === "auto") {
        const goal = text.trim();
        const auto = gMode === "auto";
        // The goal is a prompt the user wrote to Fleet, though the planner
        // takes it instead of the send below: counted here, once.
        // Fleet's own session is a local one; the check keeps it so.
        const staffId = staffIdRef.current ?? useAppStore.getState().staffSessionId ?? "";
        if (!isDisplayOnlySession(staffId)) capture("message_sent", messageSentProps(
          staffId,
          text,
          attachments?.length ?? 0,
          { surface: "fleet" },
        ));
        setDelegateGoal(goal);
        setDelegatePlan(null);
        setDelegatePhase("planning");
        planFleet(goal)
          .then(p => {
            setDelegatePlan(p);
            // Auto: fire the plan immediately, no approval. Co-pilot (and auto
            // with an empty plan, so the user sees *why* nothing ran): preview
            // and wait for "Dispatch all".
            if (auto && p.dispatches.length > 0) {
              setDelegatePhase("tracking");
              // Fired unseen, so unapproved: the backend clamps it against
              // the Staff Agent's mode.
              delegateFleet(p.dispatches, { goal })
                .then(r => setActiveBatch(r.batch_id))
                .catch(() => setDelegatePhase("preview"));
            } else {
              setDelegatePhase("preview");
            }
          })
          .catch(() => {
            setDelegatePlan({ dispatches: [], summary: "Couldn't reach the planner — try again." });
            setDelegatePhase("preview");
          });
        return;
      }
    }

    // Compaction takes priority over any of the fleet send wrapping
    // below. The chat-input has already tagged the payload with
    // [fleet:compaction]; we must send it through verbatim — adding
    // FLEET STATUS / AUTO MODE prefixes would push the marker off the
    // start of the string and break the backend's startswith() detect.
    const isCompactionPayload = text.startsWith("[fleet:compaction]");

    const _nowStr = () => new Date().toISOString();
    const _addReply = (sid: string | null, msg: string) => {
      // The previous version wrote under a fake sessionId of "fleet"
      // when staffSessionId was null — those messages went into a
      // store key no view ever read, so /status etc. silently
      // disappeared. If the staff session doesn't exist yet, surface
      // the reply as a transient toast instead and trigger the lazy
      // create flow upstream.
      if (!sid) {
        // Last-ditch surface: log to console; the slash-command response
        // would have been a notification toast, but the notification
        // system has been removed.
        console.warn("[staff slash] no staff session yet — reply suppressed:", msg);
        return;
      }
      useChatStore.getState().addMessage(sid, {
        id: crypto.randomUUID(), role: "assistant",
        content: [{ type: "text", text: msg }], timestamp: _nowStr(),
      });
    };

    // ── Slash command: /status ───────────────────────────────────────────────
    if (text.trim() === "/status") {
      const { sessions: ss, staffSessionId: sid } = useAppStore.getState();
      const agents = ss.filter(s => s.id !== sid && !(s as Session & { archived_at?: string | null }).archived_at && (s.title || "").trim() !== "New chat");
      const lines = agents.length === 0
        ? ["No agents running."]
        : agents.map(s => `${s.status === "running" ? "●" : "○"} ${s.title} — ${s.status}`);
      _addReply(sid, `Fleet Status\n\n${lines.join("\n")}`);
      return;
    }

    // ── Slash command: /stop ─────────────────────────────────────────────────
    const stopMatch = text.trim().match(/^\/stop\s*(all|@\S+)?$/i);
    if (stopMatch) {
      const { sessions: ss, staffSessionId: sid } = useAppStore.getState();
      const agents = ss.filter(s => s.id !== sid && !(s as Session & { archived_at?: string | null }).archived_at && (s.title || "").trim() !== "New chat");
      const target = stopMatch[1]?.toLowerCase();
      const toStop = target === "all" || !target
        ? agents.filter(s => s.status === "running" || s.status === "starting" || s.status === "waiting")
        : agents.filter(s => s.title.toLowerCase() === target?.replace("@", ""));
      if (toStop.length === 0) {
        _addReply(sid, "No matching running agents found.");
      } else {
        await Promise.all(toStop.map(s => { wsManager.abort(s.id); return stopSession(s.id).catch(() => {}); }));
        _addReply(sid, `Stopped: ${toStop.map(s => s.title).join(", ")}`);
      }
      return;
    }

    // ── Slash command: /restart ──────────────────────────────────────────────
    const restartMatch = text.trim().match(/^\/restart\s*(@\S+)?$/i);
    if (restartMatch) {
      const { sessions: ss, staffSessionId: sid } = useAppStore.getState();
      const agents = ss.filter(s => s.id !== sid && !(s as Session & { archived_at?: string | null }).archived_at && (s.title || "").trim() !== "New chat");
      const target = restartMatch[1]?.toLowerCase().replace("@", "");
      const toRestart = target ? agents.filter(s => s.title.toLowerCase() === target) : [];
      if (toRestart.length === 0) {
        _addReply(sid, target ? `No agent named "${target}" found.` : "Usage: /restart @agentName");
      } else {
        await Promise.all(toRestart.map(s => restartSession(s.id).catch(() => {})));
        _addReply(sid, `Restarted: ${toRestart.map(s => s.title).join(", ")}`);
      }
      return;
    }

    const { fleetAutoMode, sessions: currentSessions, staffSessionId: currentStaffId } = useAppStore.getState();
    const currentAgentSessions = currentSessions.filter(
      s => s.id !== currentStaffId && !(s as Session & { archived_at?: string | null }).archived_at
    );

    // ── Lazy staff-session create + optimistic user-message append ─────────
    // Originally the user message wasn't pushed to the chat store until
    // wsManager.send() ran at the very END of this callback — AFTER the
    // 5–6s autoPlan() round-trip. From the user's view the input went
    // empty but no bubble appeared for 5 seconds. Now we:
    //   1. Make sure the staff session exists (create lazily on first send)
    //   2. Push the raw user text to the store IMMEDIATELY
    //   3. Run the planner / mention-context / dispatch wiring in the
    //      background — finalText is sent via sendInternal at the end so
    //      the ws-manager doesn't add a duplicate user bubble.
    let sid: string | null = staffIdRef.current;
    if (!sid) {
      // Reuse any pre-existing Staff Agent row before falling through
      // to createSession. Without this, a fresh-cold-start that races
      // the `fleet:staffSessionId` localStorage hydration would create
      // a duplicate staff row on every first message — which then
      // leaked into the regular session list as "Staff Agent" copies.
      const existing = useAppStore
        .getState()
        .sessions.find(s => (s.title || "").trim() === "Staff Agent");
      if (existing) {
        setStaffSessionId(existing.id);
        staffIdRef.current = existing.id;
        sid = existing.id;
      }
    }
    if (!sid) {
      if (creatingStaffRef.current) return;
      creatingStaffRef.current = true;
      try {
        // Seed the staff session with the user's hub model pick when they made
        // one before the staff session existed: onPickModel writes Control-
        // Center picks into the composer while `effectiveSessionId` is null, and
        // `composer.modelName` stays null until an explicit pick — so a non-null
        // value distinguishes a real hub pick from the connected default.
        // Without this the pick reflected in the chip but the agent still
        // spun up on `startupDefault`. Falls back to the connected default
        // (then claude-sonnet) so emit_session_start always carries a real value.
        const picked = useAppStore.getState().composer;
        const seedTool = picked.modelName != null ? picked.tool : startupDefault.tool;
        const seedModel =
          (picked.modelName != null ? picked.modelName : startupDefault.model) ??
          "claude-sonnet-4-6";
        const session = await createSession({
          title: "Staff Agent", project_path: "",
          tool: seedTool,
          permission_mode: "bypassPermissions",
          model_name: seedModel,
        });
        addSession(session);
        setStaffSessionId(session.id);
        staffIdRef.current = session.id;
        sid = session.id;
      } catch (e) {
        console.error("Failed to create staff session:", e);
        creatingStaffRef.current = false;
        return;
      } finally {
        creatingStaffRef.current = false;
      }
    }
    // Sanity guard: every branch above either assigned sid or returned.
    if (!sid) return;
    const sessionId: string = sid;

    // Optimistic append — happens BEFORE any await. Renders in <16ms.
    {
      const imageBlocks = (attachments ?? []).map(a => ({
        type: "image" as const,
        media_type: a.mimeType,
        data: a.data,
        preview: a.preview,
        name: a.name,
      }));
      const content: ContentBlock[] = [
        ...imageBlocks,
        ...(text ? [{ type: "text" as const, text }] : []),
      ];
      // Compaction submits get a stable ID so the compaction_done
      // handler can target-remove this exact row when the canonical
      // synthetic /compact lands. See COMPACTION_MARKER / compactionOptimisticId
      // in ws-manager for the contract — duplicating the literal here
      // would let the two surfaces drift.
      const messageId = isCompactionPayload
        ? compactionOptimisticId(sessionId)
        : crypto.randomUUID();
      if (isCompactionPayload) {
        // Idempotent: drop a stale optimistic from a prior compaction
        // that never received compaction_done before we add this one.
        useChatStore.getState().removeMessage(sessionId, messageId);
      }
      useChatStore.getState().addMessage(sessionId, {
        id: messageId,
        role: "user",
        content,
        timestamp: new Date().toISOString(),
      });
      // Trigger the same scroll/lock behaviour sendViaWs would have.
      scrollToUserMsg.current = true;
      pinnedToExchange.current = true;
      sendLock.current = true;
      setTimeout(() => { sendLock.current = false; }, 600);
      setScrollSpacer(typeof window !== "undefined" ? window.innerHeight : 900);
    }

    // ── Build the message we send to the staff agent ──────────────────────
    // Architecture note (the simplification):
    //
    // The OLD pipeline ran all of this on the FRONTEND before sending to
    // the staff:
    //   • regex extraction of @mentions
    //   • fuzzy resolution of name → agent.id (resolveMention)
    //   • injection of [[DIRECT_DISPATCH:id|task]] tokens
    //   • a separate Claude call (autoPlan) to decompose multi-intent
    //   • per-mention "context injection" (fetchMessages from each)
    //   • back-fill heuristics for "@a @b @c shared-task" patterns
    //   • "looksLikeSeparateRequest" gating
    //
    // The user's complaint, verbatim: "ai'in bunu anlaması lazım çok
    // saçma bir mantık var burada" — the AI should figure this out, not
    // a regex maze on the client. They were right.
    //
    // The staff agent ALREADY has:
    //   • the dispatch_to_agent MCP tool (fuzzy match, ambiguity handling,
    //     cycle detection, rate limit) — see backend/app/services/dispatch_mcp.py
    //   • parallel tool-call support (so it can dispatch to N agents at once)
    //   • visibility into the fleet via the FLEET STATUS block we still
    //     append below — that's all the AI needs to map "@maestro" to the
    //     agent whose project folder is named maestro.
    //
    // So: we send the user's RAW text plus a status snapshot and let the
    // staff Claude do its job. No more frontend regex, no more autoPlan
    // round-trip, no more hallucinated dispatch confirmations.
    //
    // The snapshot lists the roster the backend gives Fleet
    // (`isRosterEligible`), not every agent session: nothing of a session
    // that is open in a terminal right now, and nothing of one that was only
    // surfaced from a terminal, which the user has not brought into Fleetify.
    // Fleet picks the agents it gives work to from this block, by id.
    // The message goes as typed, with the mode and the roster as data: the
    // backend writes them into the text Fleet gets, and the block stays in
    // the stored message, which the chat leaves out when it shows it.
    // Titles and folder names are agent-chosen text (a spawned agent names
    // itself): they go as they are, and the backend neutralises their double
    // brackets, so no directive can ride in the block for Fleet to repeat.
    const rosterSessions = currentAgentSessions.filter(isRosterEligible);
    const fleetTurn: FleetTurn = {
      auto_mode: fleetAutoMode,
      roster: rosterSessions.map(s => ({
        title: s.title,
        id: s.id,
        project: s.project_path ? (folderName(s.project_path) || s.project_path) : "none",
        status: s.status ?? "idle",
      })),
    };

    // ── Broadcast shortcut (kept — pure UI feature, not dispatch logic) ──
    // "All agents" are the ones Fleet may use, as above: a broadcast from
    // Fleet's chat never writes into a terminal conversation the user has
    // not brought into Fleetify.
    const broadcastPhrases = /\ball agents\b|tüm agentlar|hepsi\b|everyone\b|herkese\b/i;
    const isBroadcast = broadcastPhrases.test(text) || text.trim().startsWith("/broadcast");
    if (isBroadcast && rosterSessions.length > 0) {
      const broadcastText = text.trim().startsWith("/broadcast")
        ? text.trim().replace(/^\/broadcast\s*/, "").trim()
        : text;
      rosterSessions.forEach(agent => {
        wsManager.sendInternal(agent.id, broadcastText).catch(err =>
          console.error(`Broadcast to ${agent.title} failed:`, err)
        );
      });
    }

    // ── Send to staff agent ───────────────────────────────────────────────
    // One `message_sent` for the prompt the user wrote to Fleet (with how
    // many agents a broadcast reached). sendInternal itself stays silent: it
    // also carries Fleet's own synthesis and the resume after a sign-in.
    if (!isDisplayOnlySession(sessionId)) capture("message_sent", messageSentProps(
      sessionId,
      text,
      attachments?.length ?? 0,
      isBroadcast && rosterSessions.length > 0 ? { broadcast_to: rosterSessions.length } : undefined,
    ));
    // Optimistic user bubble was already pushed at the top, so we use
    // sendInternal here — ws-manager would otherwise add a duplicate.
    try {
      // A compaction goes verbatim: anything around it would push its marker
      // off the start of the text.
      await wsManager.sendInternal(
        sessionId,
        text,
        attachments,
        isCompactionPayload ? undefined : { fleetTurn },
      );
    } catch (err) {
      console.error("Fleet send failed:", err);
    }
  }, [addSession, setStaffSessionId, startupDefault]);

  const handleAgentSend = useCallback(async (text: string, attachments?: Attachment[], origin: SendOrigin = "user") => {
    if (text.trim() === "/new") { void beginDraft(); return; }

    // Fire the "pick a folder" warning EVERY time the user tries to
    // send without one — each attempt echoes the typed text + a fresh
    // assistant warning bubble. No dedupe: the user explicitly asked
    // for repeated warnings instead of a single pinned one, so
    // attempt-folder-* and warn-folder-* both carry a unique timestamp
    // suffix and live as independent message rows. (Both prefixes are
    // already in `hasRealMessage`'s skip list so the strip / Create PR
    // gate stays correctly hidden no matter how many warnings stack
    // up.) Hoisted above the compose branch so it can be called with
    // the COMPOSER_CHAT_KEY sentinel — compose mode has no real
    // session id to echo under.
    const surfaceFolderWarning = (sid: string, attemptText: string) => {
      const cs = useChatStore.getState();
      const stamp = Date.now();
      if (attemptText.trim()) {
        cs.addMessage(sid, {
          id: `attempt-folder-${stamp}`,
          role: "user",
          content: [{ type: "text", text: attemptText }],
          timestamp: new Date().toISOString(),
        });
      }
      const warnId = `warn-folder-${stamp}`;
      const warnText =
        "I can't start without a folder.\n\n" +
        "Please **click the folder chip above** and pick the project I should work in. " +
        "Once it's set, send your task again and I'll get to it.";
      cs.addMessage(sid, {
        id: warnId,
        role: "assistant",
        content: [{ type: "text", text: "" }],
        timestamp: new Date().toISOString(),
      });
      typeOutAssistantMessage(sid, warnId, warnText);
    };

    // Compose mode: no activeSessionId yet — the user is firing the
    // first message of a not-yet-persisted session. If the folder isn't
    // picked, echo the typed text + a "pick a folder" warning into the
    // sentinel chat-store key (chat-view reads from it while composing).
    // Otherwise commit the composer to get a real session id and
    // continue the dispatch with that id.
    let composedSessionId: string | null = null;
    if (composerOpen && !activeSessionId) {
      // Read the composer FRESH from the store, not the closure — the user may
      // have just picked a repo / folder, and the captured `composer` can be a
      // render behind. A picked-but-not-yet-cloned git repo sets
      // `pendingCloneUrl` (the clone runs in commitComposer and becomes the
      // project_path), so treat that as "folder is coming" and don't trip the
      // "pick a folder" warning.
      const liveComposer = useAppStore.getState().composer;
      if (!liveComposer.projectPath && !liveComposer.pendingCloneUrl) {
        surfaceFolderWarning(COMPOSER_CHAT_KEY, text);
        return;
      }
      composedSessionId = await commitComposer();
      if (!composedSessionId) return;
    }

    const effectiveActiveId = composedSessionId ?? activeSessionId;
    if (!effectiveActiveId) return;

    let targetSessionId = effectiveActiveId;
    let targetSession: Session | undefined = composedSessionId
      ? useAppStore.getState().sessions.find(s => s.id === composedSessionId)
      : activeSession;

    // Legacy draft bridge — fires for the (now-unused) "local_only
    // session in sessions[]" pattern. The compose-mode branch above
    // already handled the Phase-7 composer flow, so guard with
    // `!composedSessionId` to avoid double-commit. Kept around until
    // every caller is migrated off the old draft mechanism.
    if (!composedSessionId && isLocalOnlyActive && activeSession && activeSessionId) {
      if (!activeSession.project_path) {
        surfaceFolderWarning(activeSessionId, text);
        return;
      }
      const committedId = await commitDraft();
      if (!committedId) return;
      targetSessionId = committedId;
      // Re-read targetSession from the store; commitDraft just
      // swapped the local-only entry for the backend row so our
      // closure-captured `activeSession` is now stale.
      targetSession = useAppStore.getState().sessions.find(s => s.id === committedId);
    } else if (!composedSessionId && !activeSession?.project_path && activeSessionId) {
      // Non-draft sessions missing a project_path hit the same path.
      // composedSessionId guard: a freshly-committed composer session
      // always has project_path set (commitComposer requires it), so
      // we skip the warning when we just committed.
      surfaceFolderWarning(activeSessionId, text);
      return;
    }

    if (
      (targetSession?.title === "New agent" || targetSession?.title === "New chat")
      && !text.startsWith("[fleet:compaction]")
      // Never rename the Staff Agent session — it's the Fleet hub's
      // backing chat, not a regular agent row. A rename here orphans
      // it from the title-based lookup the backend / handleStaffSend
      // use to find an existing staff row, which then creates a new
      // duplicate on the next Fleet open and leaks the renamed
      // session into the sidebar as a normal agent.
      && targetSessionId !== staffSessionId
    ) {
      const title = text.slice(0, 50) + (text.length > 50 ? "..." : "");
      updateSession(targetSessionId, { title });
      apiUpdateSession(targetSessionId, { title }).catch(() => {});
    }

    // ── Invalidate stale Fleet decisions on user-initiated send ──
    // If Fleet had pushed a pending "continue / ask" card for this
    // session and the user typed something themselves instead of
    // clicking the card, that suggestion is dead — their new prompt
    // supersedes it. Drop the pending decision so the "Pending
    // decisions" badge doesn't keep an ever-growing count of stale
    // cards. Auto-fired decisions (auto: true) clean themselves up
    // via the analyze effect's own setTimeout AND need to keep the
    // auto chain depth bump intact — skip both housekeeping steps
    // in that case.
    const fleetStore = useFleetStore.getState();
    const pending = fleetStore.pendingForSession(targetSessionId);
    const isAutoFiredSend = !!pending?.auto;
    if (pending && !isAutoFiredSend) {
      fleetStore.resolveDecision(pending.id);
    }
    if (!isAutoFiredSend) {
      // A manual send breaks the auto-continue chain — the user
      // took the wheel, so the next Fleet auto-iteration should
      // start counting from zero, not stack on top of the previous
      // run.
      fleetStore.resetAutoChain(targetSessionId);
    }

    sendViaWs(text, targetSessionId, attachments, origin);
  }, [activeSessionId, activeSession, isLocalOnlyActive, commitDraft, updateSession, sendViaWs, beginDraft, composerOpen, composer.projectPath, commitComposer]);

  // Pre-compute "has the user actually sent something" — used by the
  // auto-intro guard below AND the toolbar / BranchStrip swap further
  // down. Welcome and validation-warning messages are assistant-role
  // and don't count.
  // `attempt-folder-*` is the echoed text the user typed before
  // picking a folder. It's chat-only (the bridge never received it),
  // so it must not count as a real user message — otherwise the
  // chip strip would swap to BranchStrip the moment the user types
  // anything in a folderless draft.
  const hasUserMessageEarly = messages.some(m =>
    m.role === "user" && !m.id.startsWith("attempt-")
  );
  // "Is there any real (non-synthetic) message in the chat yet?" —
  // the auto-intro response is assistant-role so hasUserMessage stays
  // false; we still want the toolbar to swap out for BranchStrip the
  // moment the agent's first real reply lands. Synthetic IDs use the
  // welcome- / warn- / attempt- / error- prefix and are filtered here.
  // (error- covers stale-session WS failures so a fresh draft doesn't
  // flip into "Create PR" mode just because the multiplex socket sent
  // a "Forbidden or not found" before commitDraft finished.)
  const hasRealMessage = messages.some(m =>
    !m.id.startsWith("welcome-")
    && !m.id.startsWith("warn-")
    && !m.id.startsWith("attempt-")
    && !m.id.startsWith("error-")
  );
  // "Past the setup phase" — the question the toolbar / branch strip / auto-intro
  // actually want answered. It CANNOT be `hasRealMessage` alone: that reads a
  // wipeable client-side array, so Clear chat made an established session look
  // brand new and all three misfired together (setup row back on a session with
  // a worktree, branch strip gone, and the auto-intro re-armed so returning to
  // the session ran the agent on a prompt nobody typed). The latch is durable
  // and one-way; see session-established.ts.
  const established = hasRealMessage || isSessionEstablished(activeSessionId);
  useEffect(() => {
    if (hasRealMessage) markSessionEstablished(activeSessionId);
  }, [hasRealMessage, activeSessionId]);

  // ── Auto-intro on folder pick ──
  // The moment a draft session gets its project_path filled in (via
  // the folder chip), automatically send a small bootstrap prompt so
  // the agent gets the first word — examines the project, summarises
  // what it finds, and waits for the user's actual task. Without this
  // the user has to manually type "what's in this project" or
  // similar; with it the chat opens with real agent output.
  //
  // Guards:
  //   - draft session only (no user-role messages yet)
  //   - not currently streaming
  //   - per-session "fired" flag so this effect can't double-trigger
  //     when the surrounding state churns
  useEffect(() => {
    if (!activeSessionId || !activeSession) return;
    if (!activeSession.project_path) return;
    // Never on a terminal-linked row. It is a conversation the user has in
    // a terminal, not a session being set up here, and it can be empty in
    // Fleetify only because nothing was mirrored yet. The hidden prompt
    // would become a turn in that conversation, or be refused while the
    // terminal has it open.
    if (isTerminalLinked(activeSession)) return;
    // Wait for the session's initial message load to settle before
    // deciding "no user messages yet". Opening a freshly-SPAWNED session
    // (kickoff task seeded server-side) used to race the fetch: the store
    // was still empty, so this effect fired — renaming the title to the
    // folder basename and sending a phantom intro prompt on a session
    // that already had its first task.
    if (!loadedSessionsRef.current.has(activeSessionId)) return;
    if (hasUserMessageEarly) return;
    if (isStreaming) return;
    // Durable latch too: the ref only lives as long as this mount, so leaving
    // the session and coming back used to re-arm the intro.
    if (autoIntroFiredRef.current.has(activeSessionId)) return;
    if (isSessionEstablished(activeSessionId)) return;
    // Local-only skip — the session isn't in the DB yet (no real
    // id, no claude_session_id, no bridge to talk to). The local
    // welcome-typewriter effect below handles this case with a
    // local-only assistant message.
    if (isLocalOnlyActive) return;

    autoIntroFiredRef.current.add(activeSessionId);
    markSessionEstablished(activeSessionId);
    // Tight, structured prompt. Asks the agent for a 2–4 word
    // project name on the first line (we parse it for the session
    // title) and a single-sentence summary right after. NO deep
    // exploration — README + maybe a glance at package.json /
    // pyproject. Speed matters more than thoroughness here.
    //
    // The [fleet:auto-intro] prefix is a hidden marker the backend
    // recognises (chat.py): it strips the marker before the prompt
    // hits the bridge AND skips persisting this user message to
    // the DB, so the prompt never appears in chat history.
    const prompt =
      "[fleet:auto-intro]\n" +
      "Quickly identify this project. Don't explore deeply — " +
      "look at README / package.json / pyproject.toml only.\n\n" +
      "Reply EXACTLY in this format:\n\n" +
      "**<2–4 word project name>**\n" +
      "<one short sentence describing what it is>";

    // Pre-set a placeholder title from folder basename so the
    // session appears in the sidebar immediately. The auto-intro-
    // response watcher below replaces it with the agent's parsed
    // name once the response lands.
    // A title Fleetify makes goes in neutralised: the backend refuses one
    // with double brackets, and titles go into Fleet's prompts.
    const folderTitle = neutralizeDirectives(folderName(activeSession.project_path) || "Session");
    updateSession(activeSessionId, { title: folderTitle });
    apiUpdateSession(activeSessionId, { title: folderTitle }).catch(() => {});

    // Drop the local welcome placeholder before the real response
    // streams — otherwise the chat would start with an obsolete
    // "pick a folder" hint sitting above the agent's intro.
    useChatStore.getState().removeMessage(activeSessionId, `welcome-${activeSessionId}`);

    // ── Pre-flight typewriter cards ──
    // Two short assistant-role cards land BEFORE the agent's actual
    // analysis so the user sees a smooth "I see what you picked,
    // I'm taking a look" beat instead of staring at an empty thread
    // for a few seconds while the auto-intro round-trips.
    //   1. Context summary  — folder + model + permission, single
    //      compact line typed out fast.
    //   2. "Quick look"     — the human-y "let me peek at what's
    //      here" beat that bridges into the agent's real reply.
    //
    // Both messages get welcome- prefix IDs so the existing real-
    // message gate (hasRealMessage) and the title-parser ignore
    // them. They use the typewriter helper → land char-by-char.
    const sid = activeSessionId;
    const provider = activeSession.tool || "claude-code";
    const modelId = activeSession.model_name;
    const modelLabel = modelId ? (WELCOME_MODEL_LABELS[modelId] || modelId) : "default model";
    const permLabelMap: Record<string, string> = {
      default: "Ask permission",
      acceptEdits: "Auto-accept edits",
      bypassPermissions: "Full auto",
      plan: "Plan only",
    };
    const permLabel = permLabelMap[activeSession.permission_mode] || activeSession.permission_mode;
    const known = providerName(provider);
    const providerCap = known !== "Custom" ? known : provider.charAt(0).toUpperCase() + provider.slice(1);
    // `default` is the picker's "whatever the agent is set up with", not an id.
    const agentLabel =
      modelId === "default"
        ? `**${providerCap}** on its configured model`
        : `**${providerCap} ${modelLabel}**`;

    const ctxId = `welcome-ctx-${sid}`;
    const peekId = `welcome-peek-${sid}`;

    useChatStore.getState().addMessage(sid, {
      id: ctxId, role: "assistant",
      content: [{ type: "text", text: "" }],
      timestamp: new Date().toISOString(),
    });
    typeOutAssistantMessage(
      sid, ctxId,
      `Working in **${folderTitle}** with ${agentLabel} · ${permLabel}.`,
      14,
    );

    // The "quick look" card lands a beat after the context card so
    // both messages don't race the same setInterval ticks. 700ms is
    // enough for the context line (~70 chars × 14ms ≈ 1s) to be
    // mostly done before the second one starts typing.
    const peekT = setTimeout(() => {
      useChatStore.getState().addMessage(sid, {
        id: peekId, role: "assistant",
        content: [{ type: "text", text: "" }],
        timestamp: new Date().toISOString(),
      });
      typeOutAssistantMessage(
        sid, peekId,
        "Taking a quick look at the project before we get started…",
        16,
      );
    }, 700);

    // sendInternal pushes the prompt over the WS WITHOUT echoing
    // it as a user-role message in the chat — exactly what we need
    // for a silent background ping. We delay the bridge call by ~2s
    // so the two pre-flight cards finish typing before the agent's
    // streaming reply starts piling on top of them.
    const t = setTimeout(() => {
      void wsManager.sendInternal(sid, prompt);
    }, 2000);
    return () => { clearTimeout(t); clearTimeout(peekT); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSessionId, activeSession?.project_path, hasUserMessageEarly, isStreaming, loadedTick]);

  // ── Fleet panel → "Send this" channel ──
  // The right-panel SessionRow's inline decision card dispatches
  // fleet:send-prompt {sessionId, text} when the user clicks
  // "Send this" on a continue decision. If the event targets the
  // current active session, route the text through handleAgentSend
  // as if the user typed it themselves. Other sessions are out of
  // scope for this chat-view instance — they'll be handled by
  // whichever chat-view is active for that session.
  useEffect(() => {
    const handler = (e: Event) => {
      const ev = e as CustomEvent<{ sessionId: string; text: string }>;
      const detail = ev.detail;
      if (!detail || typeof detail.text !== "string") return;
      if (detail.sessionId !== activeSessionId) return;
      void handleAgentSend(detail.text);
    };
    window.addEventListener("fleet:send-prompt", handler);
    return () => window.removeEventListener("fleet:send-prompt", handler);
  }, [activeSessionId, handleAgentSend]);

  // ── Fleet co-pilot: analyze on stream-end ──
  // When an agent session finishes streaming a response, hand the
  // last assistant text plus the prior user prompt to Fleet brain.
  // Fleet returns one of {continue, ask, done} which lands in
  // fleet-store and surfaces as a FleetDecisionCard in slotAbove.
  // Trigger is a strict true→false transition on isStreaming for
  // the SAME session id — guards re-entry on session-switch and
  // double-resolution races.
  //
  // Policy + cost-cap gates:
  //   - mode "manual" or "refine-only" → skip analysis entirely
  //   - cost cap exceeded             → skip (Fleet paused)
  //
  // Auto-iteration: when mode is "auto" AND the decision is
  // "continue" AND we haven't hit AUTO_CHAIN_CAP for this session,
  // fire the next prompt as an agent send automatically and mark
  // the decision as `auto: true` (the card renders as a status
  // pill, not action buttons).
  const fleetPrevStreamRef = useRef<{ id: string | null; streaming: boolean }>({ id: null, streaming: false });
  // Per-session record of the last user-message id we already handed
  // to Fleet brain. Guards against the analyze effect firing twice
  // for the same turn — e.g. when the WS auto-reconnect flips
  // isStreaming false→true→false mid-stream and the stream-end
  // transition trips again on the same (user, assistant) pair. Each
  // analyze call costs ~$0.0008 and potentially auto-fires another
  // prompt, so double-firing is both a cost-leak and a
  // double-stream risk.
  const fleetAnalyzedUserMsgRef = useRef<Record<string, string>>({});
  useEffect(() => {
    const sid = effectiveSessionId;
    const prev = fleetPrevStreamRef.current;
    fleetPrevStreamRef.current = { id: sid, streaming: isStreaming };

    if (!sid) return;
    if (!activeSessionId) return;
    if (prev.id !== sid) return;
    if (!prev.streaming) return;
    if (isStreaming) return;

    const fleetState = useFleetStore.getState().getSession(sid);
    if (!useFleetStore.getState().isFleetLiveFor(sid)) return;
    if (fleetState.mode === "refine-only") return;

    // Pull the latest user prompt + assistant response from the
    // chat store. Bypass the React snapshot so this effect doesn't
    // have to depend on `messages` (which fires on every token).
    const state = useChatStore.getState().sessions[sid];
    const msgs = state?.messages ?? [];
    if (msgs.length === 0) return;

    // ── Abort / mid-stream guard ──
    // A pending permission request means the SDK paused on a
    // ToolUse — the assistant text we'd analyze is a half-formed
    // turn, not a real response. Letting analyze fire here pollutes
    // the decisions queue AND, in auto-mode, could auto-prompt
    // BEFORE the user has even seen the permission card.
    if (state?.permissionRequest) return;

    let userText = "";
    let userMsgId = "";
    let assistantText = "";
    for (let i = msgs.length - 1; i >= 0; i--) {
      const m = msgs[i];
      if (!m) continue;
      if (!assistantText && m.role === "assistant") {
        assistantText = m.content
          .filter(b => b.type === "text")
          .map(b => (b as { type: "text"; text: string }).text)
          .join("\n");
      } else if (assistantText && m.role === "user" && !isFleetInputMessage(m)) {
        userText = m.content
          .filter(b => b.type === "text")
          .map(b => (b as { type: "text"; text: string }).text)
          .join("\n");
        userMsgId = m.id;
        break;
      }
    }
    if (!assistantText.trim() || !userText.trim()) return;

    // ── Aborted / very-short response guard ──
    // A response under 20 chars is almost always an abort, an SDK
    // init blip, or a "ok"/"done" one-liner that's not worth a
    // Fleet round-trip. Skip — the next real turn will analyze.
    if (assistantText.trim().length < 20) return;

    // ── Per-turn idempotency guard ──
    // If we already analyzed for THIS user message, don't re-run.
    // Catches the WS-reconnect double-stream pattern: stream A
    // ends → analyze fires → auto-prompt sent → stream B starts →
    // WS drops mid-stream B → isStreaming flips false → effect
    // re-enters → without this gate it would analyze stream B's
    // partial text against the SAME user prompt, potentially
    // auto-firing again and stacking cost / streams.
    if (userMsgId && fleetAnalyzedUserMsgRef.current[sid] === userMsgId) return;
    if (userMsgId) fleetAnalyzedUserMsgRef.current[sid] = userMsgId;

    const fleet = useFleetStore.getState();
    fleet.setStatus(sid, "thinking", "Analyzing response");

    analyzeFleetResponse({
      sessionId: sid,
      priorPrompt: userText,
      agentText: assistantText,
      projectPath: activeSession?.project_path ?? null,
    })
      .then(result => {
        // Approximate cost — analyze averages ~$0.0008.
        fleet.recordCost(sid, 0.0008);

        // Backend signalled "couldn't analyze this turn" — silently
        // drop. The user was already mid-chat; the worst thing we can
        // do is plant a fake "ask" card that says "Fleet couldn't
        // analyze. Continue manually" on top of their conversation.
        // Treat it as a no-op and let them keep typing.
        if (result.degraded) {
          fleet.setStatus(sid, "idle", null);
          return;
        }

        const modeNow = useFleetStore.getState().getSession(sid).mode;
        const chainDepth = useFleetStore.getState().getSession(sid).autoChainDepth;
        const autoEligible =
          result.decision === "continue"
          && modeNow === "auto"
          && !!result.next_prompt
          && chainDepth < AUTO_CHAIN_CAP;

        const decisionId = (typeof crypto !== "undefined" && crypto.randomUUID)
          ? crypto.randomUUID()
          : `dec-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;

        fleet.pushDecision({
          id: decisionId,
          sessionId: sid,
          kind: result.decision,
          reasoning: result.reasoning,
          nextPrompt: result.next_prompt ?? undefined,
          question: result.question ?? undefined,
          summary: result.summary ?? undefined,
          createdAt: Date.now(),
          auto: autoEligible,
        });

        if (result.decision === "done") {
          // Map backend snake_case sections to fleet-store camelCase.
          const rawSections = result.sections;
          const reportSections = rawSections ? {
            whatDone:  rawSections.what_done  ?? undefined,
            decisions: rawSections.decisions  ?? undefined,
            uncertain: rawSections.uncertain  ?? undefined,
            options:   rawSections.options    ?? undefined,
          } : undefined;
          fleet.pushReport({
            id: (typeof crypto !== "undefined" && crypto.randomUUID)
              ? crypto.randomUUID()
              : `rpt-${Date.now()}`,
            sessionId: sid,
            title: userText.slice(0, 80),
            body: result.summary || result.reasoning,
            sections: reportSections,
            outcome: "done",
            createdAt: Date.now(),
          });
          // Completion clears the auto chain so the next user
          // prompt starts a fresh count.
          fleet.resetAutoChain(sid);
        } else if (result.decision === "ask") {
          fleet.resetAutoChain(sid);
        }

        if (autoEligible && result.next_prompt) {
          fleet.bumpAutoChain(sid);
          fleet.setStatus(sid, "auto-continuing", "Auto-firing next prompt");
          // Fire next prompt as if the user had sent it. The agent
          // session's own onSend goes through wsManager — no
          // refine for auto-continue (Fleet wrote it itself), and as
          // Fleet's own send it isn't counted as the user's prompt.
          handleAgentSend(result.next_prompt, undefined, "fleet");
          // Auto-fired decisions don't need to linger in the queue.
          // Resolve immediately so the user's pending list stays
          // focused on things that actually need their input.
          setTimeout(() => fleet.resolveDecision(decisionId), 1200);
        }
      })
      .catch(() => {
        fleet.setStatus(sid, "idle", "Analysis unavailable");
        // Clear the idempotency mark so a subsequent retry path
        // (e.g. user re-sends the same message) isn't blocked by a
        // failed previous attempt.
        if (userMsgId && fleetAnalyzedUserMsgRef.current[sid] === userMsgId) {
          delete fleetAnalyzedUserMsgRef.current[sid];
        }
      });
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isStreaming, effectiveSessionId, activeSessionId, activeSession?.project_path]);

  // ── Local-only welcome typewriter ──
  // Replaces the (DB-bound) auto-intro flow for compose-phase
  // sessions. When the user finishes configuring a local-only session
  // (folder + tool + model are settled) but doesn't type for 10
  // seconds, drop a local-only assistant message into the chat to
  // break the silence. NO backend call, NO token spend — just a
  // typewriter card. The moment the user sends, commitDraft() runs
  // and the local-only entry is replaced with the backend row, which
  // tears this effect down and cancels the timer.
  useEffect(() => {
    if (!isLocalOnlyActive || !activeSession || !activeSessionId) return;
    if (!activeSession.project_path || !activeSession.tool || !activeSession.model_name) return;
    if (hasUserMessageEarly) return;
    if (draftWelcomeFiredRef.current.has(activeSessionId)) return;

    const did = activeSessionId;
    const t = setTimeout(() => {
      // Re-check just before firing — the user may have started
      // typing in the last frame, or commitDraft may have swapped
      // the entry for a real backend row.
      const fresh = useAppStore.getState().sessions.find(s => s.id === did);
      if (!fresh?.local_only) return;
      const currentMessages = useChatStore.getState().sessions[did]?.messages ?? [];
      if (currentMessages.some(m => m.role === "user")) return;
      draftWelcomeFiredRef.current.add(did);
      const welcomeId = `welcome-${did}`;
      useChatStore.getState().addMessage(did, {
        id: welcomeId,
        role: "assistant",
        content: [{ type: "text", text: "" }],
        timestamp: new Date().toISOString(),
      });
      const projectName = folderName(fresh.project_path) || "your project";
      const known = providerName(fresh.tool);
      const providerLabel =
        known !== "Custom" ? known : fresh.tool.charAt(0).toUpperCase() + fresh.tool.slice(1);
      const text = `Ready when you are — I'll be working in **${projectName}** with **${providerLabel}**. What would you like to do?`;
      typeOutAssistantMessage(did, welcomeId, text, 14);
    }, 10_000);
    return () => clearTimeout(t);
  }, [isLocalOnlyActive, activeSession, activeSessionId, hasUserMessageEarly]);

  // ── Auto-intro title parser ──
  // Once the auto-intro response has fully streamed, look at the
  // latest assistant message and pull the bolded "**<name>**" out of
  // the structured reply we asked for. That becomes the session
  // title (replacing the folder-name placeholder). Falls back to
  // doing nothing if the agent didn't comply with the format —
  // folder name stays as a sensible default.
  useEffect(() => {
    if (!activeSessionId) return;
    // Staff Agent is the Fleet hub — never let the auto-intro
    // markdown parser rename it. Without this guard a bolded word
    // in the staff's first response (broadcast confirmation, etc.)
    // would rewrite "Staff Agent" to that word and the next Fleet
    // open would fail to find the title-keyed staff row, spawning
    // a duplicate.
    if (activeSessionId === staffSessionId) return;
    if (!autoIntroFiredRef.current.has(activeSessionId)) return;
    if (autoIntroTitleParsedRef.current.has(activeSessionId)) return;
    if (isStreaming) return;
    const lastAssistant = [...messages].reverse().find(m =>
      m.role === "assistant"
      && !m.id.startsWith("welcome-")
      && !m.id.startsWith("warn-")
    );
    if (!lastAssistant) return;
    const text = lastAssistant.content
      .flatMap(b => (b as { type: string; text?: string }).type === "text"
        ? [(b as { text: string }).text]
        : [])
      .join("\n");
    const name = introNameFrom(text);
    if (name && name !== activeSession?.title) {
      updateSession(activeSessionId, { title: name });
      apiUpdateSession(activeSessionId, { title: name }).catch(() => {});
    }
    autoIntroTitleParsedRef.current.add(activeSessionId);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSessionId, messages, isStreaming, staffSessionId]);

  // ── Auto-intro "ready" follow-up ──
  // Once the agent's analysis has fully streamed in (isStreaming
  // flips back to false AND there's a real assistant message in
  // the thread), drop a short "Ready when you are" typewriter card
  // beneath it. Same welcome- prefix so it doesn't count as a real
  // message — the toolbar / BranchStrip swap is gated on a non-
  // synthetic message landing, so this card is invisible to that
  // logic. Fires once per session.
  useEffect(() => {
    if (!activeSessionId) return;
    if (!autoIntroFiredRef.current.has(activeSessionId)) return;
    if (autoIntroReadyShownRef.current.has(activeSessionId)) return;
    if (isStreaming) return;
    // If the user has already typed anything, they're already engaged
    // — dropping a "Ready when you are" card AFTER they've sent
    // "Hello" reads as the app talking past them. The card is only a
    // useful prompt when no real exchange has happened yet.
    if (messages.some(m => m.role === "user")) {
      autoIntroReadyShownRef.current.add(activeSessionId);
      return;
    }
    // We need the analysis to actually be there — at least one
    // assistant message that ISN'T one of our welcome- placeholders.
    const hasAnalysis = messages.some(m =>
      m.role === "assistant"
      && !m.id.startsWith("welcome-")
      && !m.id.startsWith("warn-")
    );
    if (!hasAnalysis) return;

    autoIntroReadyShownRef.current.add(activeSessionId);
    const sid = activeSessionId;
    const readyId = `welcome-ready-${sid}`;
    // 350ms breath after the agent stops streaming so the "ready"
    // card doesn't crash into the tail of the analysis message.
    const t = setTimeout(() => {
      useChatStore.getState().addMessage(sid, {
        id: readyId, role: "assistant",
        content: [{ type: "text", text: "" }],
        timestamp: new Date().toISOString(),
      });
      typeOutAssistantMessage(
        sid, readyId,
        "Ready when you are — what should we work on?",
        16,
      );
    }, 350);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSessionId, messages, isStreaming]);

  // Lazy-connect agent WebSockets — was: open ALL agent WS in
  // parallel the moment the user landed on Control Center, which
  // produced the connection storm + backend log spam the user
  // reported. New behaviour: connect ONLY the running / waiting /
  // starting agents (the ones whose status actually streams). Idle
  // agents stay disconnected until the user clicks one OR the
  // backend pushes a status change for them.
  //
  // Net effect on a 20-session control center: typical 2-3 active
  // agents stay live, the other 17 don't open WS until needed.
  // Backend log volume drops proportionally; control center cold
  // start is ~1.5 s → <100 ms.
  // eslint-disable-next-line react-hooks/rules-of-hooks
  useEffect(() => {
    if (!activeSessionId) {
      // Also disconnect when the OS tab is hidden. Browser keeps
      // the WS open in the background otherwise — no wins, just
      // chat-store updates burning CPU on a window the user isn't
      // looking at. Reconnects automatically on next visibility
      // change because the store gates ensureConnected internally.
      const isVisible = typeof document === "undefined" ? true : !document.hidden;
      if (!isVisible) return;

      const liveStatuses = new Set(["running", "starting", "waiting"]);
      sessions
        .filter(s => s.id !== staffSessionId && !(s as { archived_at?: string | null }).archived_at && (s.title || "").trim() !== "New chat")
        .filter(s => liveStatuses.has(s.status))
        .forEach(s => wsManager.ensureConnected(s.id).catch(() => {}));
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSessionId, sessions.map(s => `${s.id}:${s.status}`).join(","), staffSessionId]);

  // Composer takes priority — when the user clicks "New session" we
  // want the compose surface, not the Fleet hub. isControlCenter stays
  // strict (no active session AND no composer) so Hub-specific UI like
  // the routines / marketplace chrome doesn't leak into the compose
  // screen.
  const isComposing = composerOpen;
  const isControlCenter = !activeSessionId && !isComposing;
  // A backend without Fleet: the hub shows a note in Fleet's place.
  const fleetAvailable = useServerFeature("fleet");
  // Fleet's question card on a provider with no question tool of its own:
  // the `[[ASK]]` block of its latest message (`lib/fleet-ask.ts`), until the
  // user answers, skips it or writes on. A provider's own card comes first.
  const fleetAsk = isControlCenter && !isStreaming && !askQuestion ? fleetAskOf(messages) : null;
  const shownAsk = askQuestion ?? (fleetAsk && fleetAsk.id !== skippedFleetAsk ? fleetAsk : null);
  // Empty hub OR fresh compose → centered landing (headline + centered
  // composer). The compose welcome line doesn't count (see landing-layout):
  // "New chat" must open centered EVERY time, not only when the async welcome
  // write lost the race. The first real message / stream flips this off and
  // the normal scroll+dock layout takes over.
  const landing = isLandingLayout({ isControlCenter, isComposing, isStreaming, messages });
  // Provider the chip/picker is bound to — the composer's pick while composing,
  // the Staff row in the hub, the active session elsewhere. Hoisted because the
  // displayed model is validated against THIS provider's lineup.
  const chipTool = !effectiveSessionId
    ? (composer.tool ?? startupDefault.tool)
    : isControlCenter
      ? (staffSession?.tool ?? startupDefault.tool)
      : (activeSession?.tool ?? startupDefault.tool);
  // Draft sessions ("New chat" placeholder title — created by the
  // sidebar's New session button before any folder/message is set)
  // are hidden from the sidebar list. They shouldn't show up in the
  // active-fleet count either. Match the sidebar filter rule
  // (chat-view <-> sidebar.tsx must agree on what counts).
  // the make-believe fleet (⌘K → Demo, development builds): fake agents shown on Fleet's map only
  const demoSessions = useFleetDemo(s => s.sessions);
  const agentSessions = sessions.filter(s =>
    s.id !== staffSessionId
    && !(s as Session & { archived_at?: string | null }).archived_at
    && (s.title || "").trim() !== "New chat"
  );
  // Fleet's home: with agents to show, the empty Fleet chat opens on the orbit
  // map instead of the centred headline; the composer docks below it.
  // Fleet's map stays while the user talks to Fleet itself: its replies show on the map, under the hub.
  // The header's Map / Chat switch shows the full Fleet conversation instead.
  const [fleetView, setFleetViewState] = useState<"map" | "chat">(() => { try { return localStorage.getItem("fleet:view") === "chat" ? "chat" : "map"; } catch { return "map"; } });
  const setFleetView = (v: "map" | "chat") => { setFleetViewState(v); try { localStorage.setItem("fleet:view", v); } catch { /* the choice just isn't remembered */ } };
  const hasFleetMap = isControlCenter && !isComposing && agentSessions.length > 0;
  const orbit = hasFleetMap && fleetView === "map";
  // Fleet puts its own toolbars into this header, in line with the title, the way a chat's header holds its controls
  const [fleetHeadLeft, setFleetHeadLeft] = useState<HTMLDivElement | null>(null);
  const [fleetHeadRight, setFleetHeadRight] = useState<HTMLDivElement | null>(null);
  const [fleetHeadMid, setFleetHeadMid] = useState<HTMLDivElement | null>(null);
  // the card picked on Fleet: the composer then talks to that agent, and the card's bar docks on the composer
  const [fleetTarget, setFleetTarget] = useState<{ ids: string[]; label: string } | null>(null);
  // stable, and a no-op when nothing changed: Fleet reports its target from an effect
  const onFleetTarget = useCallback((ids: string[] | null, label: string) => setFleetTarget(prev => {
    const key = ids?.join(",") ?? "";
    if ((prev?.ids.join(",") ?? "") === key && (prev?.label ?? "") === label) return prev;
    return { ids: ids ?? [], label };
  }), []);
  const [fleetDock, setFleetDock] = useState<HTMLDivElement | null>(null);
  // a session entered from the map: its full chat opens beside the map, and the map stays
  const [fleetPanel, setFleetPanel] = useState<string | null>(null);
  /** dived into an agent (or into Fleet's own conversation): the header becomes that page's header */
  const fleetDived = orbit && !!fleetPanel;
  // the app's right panel shows the agent dived into; a sub-agent picked there dives into it
  // (only the map's own chat view: a chat shown inside a pane or the cockpit leaves it alone)
  useEffect(() => {
    if (!orbit) return;
    useFleetDive.getState().set(fleetPanel && fleetPanel !== "fleet" ? fleetPanel : null);
    return () => useFleetDive.getState().set(null);
  }, [orbit, fleetPanel]);
  useEffect(() => {
    const dive = (e: Event) => { const id = (e as CustomEvent<string>).detail; if (id) setFleetPanel(id); };
    window.addEventListener("fleet:dive", dive);
    return () => window.removeEventListener("fleet:dive", dive);
  }, []);
  const target = orbit && fleetTarget?.ids.length ? fleetTarget : null;
  // the hub selected: the composer talks to Fleet itself
  const fleetFocused = orbit && !target && fleetTarget?.label === "Fleet";

  // When Fleet is open, pre-load messages for ALL agents in the background
  // so IdleRow and RunningPanel can show last activity without user navigating.
  // eslint-disable-next-line react-hooks/rules-of-hooks
  // The preload keeps its own marks (`preloadedRef`): "loaded" is the open
  // session's load, which the auto-intro waits for.
  useEffect(() => {
    if (!isControlCenter) return;
    agentSessions.forEach(s => {
      if (preloadedRef.current.has(s.id) || loadedSessionsRef.current.has(s.id)) return;
      const state = useChatStore.getState().sessions[s.id];
      if (state && (state.messages.length > 0 || state.isStreaming)) {
        preloadedRef.current.add(s.id);
        return;
      }
      ensureSession(s.id);
      fetchMessages(s.id)
        .then(msgs => {
          // The session may have been opened, or got a message or a stream,
          // while this was pending: what the chat holds now is newer.
          const now = useChatStore.getState().sessions[s.id];
          if (msgs.length > 0 && !(now && (now.messages.length > 0 || now.isStreaming))) {
            setMessages(s.id, msgs.map(parseContent));
          }
          preloadedRef.current.add(s.id); // only mark preloaded on success
        })
        .catch(() => { /* will retry on next render */ });
    });
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isControlCenter, agentSessions.map(s => s.id).join(","), ensureSession, setMessages, parseContent]);

  if (isControlCenter && !fleetAvailable) {
    return (
      <div data-chat-surface="" style={{ flex: 1, display: "flex", flexDirection: "column", background: "var(--card)", overflow: "hidden" }}>
        <div className="drag-region" style={{ height: 44, flexShrink: 0, display: bare ? "none" : "flex", alignItems: "center", padding: "0 16px" }}>
          {!inAppBar && sidebarCollapsed && (paneIdx === undefined || paneIdx === 0) && (
            <span className="no-drag" style={{ display: "inline-flex", paddingLeft: 64 }}>
              <IBtn onClick={toggleSidebar} style={{ width: 22, height: 22, borderRadius: 5 }}>
                <PanelLeft size={14} />
              </IBtn>
            </span>
          )}
        </div>
        <div style={{ flex: 1, display: "flex", alignItems: "center", justifyContent: "center", minHeight: 0 }}>
          <div style={{ maxWidth: 420 }}><FleetUnavailable /></div>
        </div>
      </div>
    );
  }

  return (
    // data-chat-surface marks this chat's extent for the permission cards: a
    // key typed in a field outside it isn't theirs (cardKeyOwnedElsewhere).
    <div ref={surfaceRef} data-chat-surface="" style={{
      flex: 1, display: "flex", background: "var(--card)", overflow: "hidden", position: "relative",
      // Transcript font scale — exposed as a CSS variable so any
      // descendant that opts in (`font-size: calc(13px * var(--chat-font-scale))`)
      // responds, plus we set the root font-size so rem-based
      // rules pick it up automatically. Three steps: 0.875 / 1 / 1.125.
      ["--chat-font-scale" as string]: String(transcriptFontScale ?? 1),
      fontSize: `calc(1em * ${transcriptFontScale ?? 1})`,
    }}>
      <div style={{ flex: 1, display: "flex", flexDirection: "column", overflow: "hidden", minWidth: 0, position: "relative" }}>
        {isControlCenter && !bare && <FleetEarlyAccessNotice />}
        {/* Top bar — solid header. Below it sits a small gradient
            strip (rendered after this div) that softens the transition
            into the messages below. No blur, no mask, no overlay. */}
        <div className="drag-region" style={{
          height: 44, flexShrink: 0, position: "relative", zIndex: 2,
          display: bare ? "none" : "flex", alignItems: "center", justifyContent: "space-between",
          padding: "0 16px",
          background: "var(--card)",
        }}>
          {/* Fleet's island sits in the middle of the header, over the map */}
          {orbit && !fleetDived && <div ref={setFleetHeadMid} className="fr-head-mid" />}
          {/* ── Symmetric layout when sidebar is collapsed ──
              Traffic lights: 12px circles at chat-x: 28/48/68
              (centers), 8px edge-to-edge gap. Green right edge x:74.

              Goal: toggle button visually scaled like the lights
              (not a chunky chip) AND spaced like one — same ~10px
              gap on both sides.

              Toggle button 22×22 with PanelLeft size 14 (icon
              visually similar to a traffic-light circle).
              22×22 button + 14px icon → icon visual edges sit
              4px inside on each side.

              Want icon visual left at x:74 + 10 = x:84.
              ⇒ button_left = 84 - 4 = 80.
              parent .drag-region has padding 0 16px, so paddingLeft
              on no-drag = 80 - 16 = 64.
              gap:14 in flex → outer-edge to outer-edge between the
              button and the next item. After the IBtn's 4px right
              padding, that yields ~10px icon-to-text visual gap. */}
          <div className="no-drag" style={{
            display: "flex", alignItems: "center", gap: 14,
            // 84px inset reserves room for the macOS traffic lights
            // when the sidebar is collapsed (they'd otherwise overlap
            // the chat-header content). Windows has no traffic lights,
            // so the inset stays 0 and the header content starts flush.
            paddingLeft: !inAppBar && sidebarCollapsed ? 84 : 0,
            minWidth: 0,
          }}>
            {/* Sidebar toggle (collapsed state only). Sized down to
                22×22 with a 14px icon so it visually matches the
                traffic-light scale and reads as part of the same
                left-edge control row, not a separate chip.
                Suppressed in non-leading panes — the sidebar is
                global, so showing the toggle inside every pane
                duplicates the same affordance N times for no
                reason. paneIdx === undefined is the legacy single
                view; paneIdx === 0 is the leftmost pane in the
                first row of the split grid. */}
            {!inAppBar && sidebarCollapsed && (paneIdx === undefined || paneIdx === 0) && (
              <span data-align-anchor="traffic-lights" style={{ display: "inline-flex" }}>
                <IBtn onClick={toggleSidebar} style={{ width: 22, height: 22, borderRadius: 5 }}>
                  <PanelLeft size={14} />
                </IBtn>
              </span>
            )}
            {/* ── Agent identity cluster ──
                For agent chats: provider logo · title · project chip · status dot.
                Mirrors the right Hub card so the chat header carries the
                same context the user sees in the sidebar. The previous
                version showed nothing but the title — high-traffic
                surface, zero information density. */}
            {fleetDived ? null : isControlCenter ? (
              // Fleet hub: fixed "Fleet" label, no pencil affordance,
              // no rename. The Fleet hub is the command center — its
              // identity isn't a per-session title the user owns, so
              // we drop both the folder slot and the edit pencil.
              <>
                <SessionBreadcrumb
                  projectPath={null}
                  title="Fleet"
                  readonly
                  onRename={() => { /* no-op — readonly */ }}
                />
                <FleetPlanBadge />
              </>
            ) : activeSession && (
              <>
                <SessionBreadcrumb
                  projectPath={activeSession.project_path || null}
                  worktreePath={activeSession.worktree_path || null}
                  title={activeSession.title || "Untitled session"}
                  branch={activeSession.worktree_branch || null}
                  onRename={(next) => {
                    // Compose mode → write to composer; real session →
                    // optimistic store update + backend PATCH. Both
                    // paths leave the breadcrumb showing the new title
                    // immediately and the dropdown closes itself in the
                    // child.
                    if (composerOpen && !activeSessionId) {
                      setComposerField({ title: next });
                      return;
                    }
                    if (activeSessionId) {
                      // A rename the backend refuses (a title with [[ or ]])
                      // is undone, and the chat says why.
                      void renameSession(activeSessionId, activeSession.title, next);
                    }
                  }}
                />
                {/* Routing chip — surfaces the active pin's rationale on
                    hover. Source = "pinned" means the user manually picked
                    the agent (in the new-session screen), everything else
                    is a decision-router id and reads as auto-routed. The
                    chip is purely informational; it never blocks a turn
                    and is fetched once via useSessionRouting on mount.
                    Hidden entirely when the session has no pin yet. */}
                {/* SessionRoutingChip removed — too noisy above chat */}
              </>
            )}
            {hasFleetMap && !fleetDived && (
              <div className="fr-viewswitch" role="tablist" aria-label="Fleet view">
                <button type="button" role="tab" aria-selected={fleetView === "map"} className={fleetView === "map" ? "is-on" : undefined} onClick={() => setFleetView("map")}>Map</button>
                <button type="button" role="tab" aria-selected={fleetView === "chat"} className={fleetView === "chat" ? "is-on" : undefined} onClick={() => setFleetView("chat")}>Chat</button>
              </div>
            )}
            {orbit && <div ref={setFleetHeadLeft} className="fr-head-slot" />}
            {/* Fleet hub: header reads as empty wordmark space — the
                "Fleet" label + running/idle stat strip were removed
                per the user. The right Fleet panel carries identity
                + state now; the chat header just holds controls. */}
          </div>
          <div className="no-drag" style={{ display: "flex", alignItems: "center", gap: 4 }}>
            {/* All right-cluster icons normalized to 22×22 / size:14 so
                they match the left chat-header toggle. Previously they
                inherited IBtn's default 30×30 which made them look
                visibly larger than the PanelLeft toggle on the left
                edge of the same row. */}
            {orbit && <div ref={setFleetHeadRight} className="fr-head-slot" />}
            <OpenInMenu projectPath={
              isControlCenter ? null
              : isComposing ? (composer.projectPath || null)
              : (activeSession?.project_path || null)
            } />
            {/* Nothing on screen to clear while the surface is centered — the
                compose welcome line is hidden there, and showing a Clear chat
                button for it was the other half of the inconsistent open. */}
            {!landing && messages.length > 0 && !terminalLinked && (
              <IBtn onClick={handleClearChat} title="Clear chat" style={{ width: 22, height: 22, borderRadius: 5 }}>
                <Trash2 size={14} />
              </IBtn>
            )}
            {/* Agent run-state controls (Stop / Restart) removed
                from the header — the chat-input's own send button
                already flips into a Stop affordance while
                streaming, so the duplicate red square in the
                top-right was just clutter. Restart is rare enough
                that it lives in the sidebar right-click menu. */}
            {/* Right-panel toggle.
                Control-center (Fleet hub, no agent open) → plain
                toggle: the right panel just IS the Fleet hub sidebar,
                there's no per-view picker. The dropdown listing
                Preview/Diff/Terminal/Files/Tasks/Memories only makes
                sense when a workspace is attached to an active agent.
                Agent session → full PanelViewMenu picker.
                Pane mode follows the pane's own right-state. */}
            {fleetDived && fleetPanel !== "fleet" ? (() => {
              // dived into an agent on Fleet's map: the same picker its own chat has, for that agent's workspace in the right panel
              const sid = fleetPanel as string;
              return (
                <PanelViewMenu
                  sessionId={sid}
                  withAgent
                  open={rightPanelOpen}
                  activeViews={paneViewsById[sid] ?? []}
                  onToggle={toggleRightPanel}
                  onSelectView={(v) => { paneAddView(sid, v); if (!useAppStore.getState().rightPanelOpen) toggleRightPanel(); }}
                  onRemoveView={(v) => {
                    const left = (paneViewsById[sid] ?? []).filter(x => x !== v);
                    paneRemoveView(sid, v);
                    if (!left.length && useAppStore.getState().rightPanelOpen) toggleRightPanel();
                  }}
                />
              );
            })() : isControlCenter ? (
              <IBtn
                onClick={toggleRightPanel}
                title={rightPanelOpen ? "Hide Fleet panel" : "Show Fleet panel"}
                style={{ width: 22, height: 22, borderRadius: 5 }}
              >
                <PanelRight size={14} />
              </IBtn>
            ) : (() => {
              // Pane mode → use the pane-scoped state; single-view
              // → fall through to the global wiring (legacy path).
              const inPane = paneSessionId !== undefined && paneSessionId !== null;
              const sid = inPane ? (paneSessionId as string) : null;
              const paneOpen = sid != null ? !!paneRightOpenById[sid] : false;
              const paneViews = sid != null ? (paneViewsById[sid] ?? []) : [];
              const activeViews: WorkspaceView[] = inPane && sid != null
                ? paneViews
                : openWorkspaceViews;
              return (
                <PanelViewMenu
                  open={inPane ? paneOpen : rightPanelOpen}
                  activeViews={activeViews}
                  onToggle={inPane && sid != null
                    ? () => togglePaneRight(sid)
                    : toggleRightPanel}
                  onSelectView={inPane && sid != null
                    ? (v) => paneAddView(sid, v)
                    : addWorkspaceView}
                  onRemoveView={inPane && sid != null
                    ? (v) => paneRemoveView(sid, v)
                    : removeWorkspaceView}
                />
              );
            })()}
            {/* Split-pane button removed — splitting now happens
                purely via drag-and-drop: drag a session from the
                sidebar onto the chat surface, the edge drop-zones
                (left/right) appear, drop creates a new pane. The
                button felt redundant once the drop flow worked. */}
            {/* ChatMoreMenu (the "..." popover with Export options)
                removed from the header. The user wanted the chat
                top-bar trimmed of buttons that aren't a primary
                action; export now lives on the sidebar's
                right-click menu where it sits next to the other
                session-management actions (rename, fork, archive). */}
            {/* Pane close — only when this ChatView is rendered
                inside the split grid. Lives in the chat header
                so it has DEDICATED space (no overlap with the
                workspace panel buttons or the breadcrumb at the
                top-left of the pane). */}
            {onClosePane && (
              <button
                onClick={onClosePane}
                onMouseDown={(e) => e.preventDefault()}
                title="Close pane"
                style={{
                  width: 22, height: 22, padding: 0, borderRadius: 5,
                  display: "inline-flex", alignItems: "center", justifyContent: "center",
                  background: "transparent",
                  border: "none", outline: "none", cursor: "pointer",
                  color: "var(--c-low)",
                  transition: "color 0.12s, background 0.12s",
                }}
                onMouseEnter={(e) => {
                  e.currentTarget.style.background = "rgba(var(--fg-rgb), 0.08)";
                  e.currentTarget.style.color = "var(--c-fg)";
                }}
                onMouseLeave={(e) => {
                  e.currentTarget.style.background = "transparent";
                  e.currentTarget.style.color = "var(--c-low)";
                }}
              >
                <X size={12} strokeWidth={2.25} />
              </button>
            )}
          </div>
        </div>

        {/* ── Header → messages transition strip ──
            16px tall, sits IMMEDIATELY below the solid header. Pure
            gradient from the chat surface color down to transparent —
            no blur, no overlay over content, just a soft tail on the
            header itself. Messages scroll BEHIND it (z-index 1 vs
            messages 0). Pointer-events: none so it doesn't intercept
            scroll/clicks meant for the messages. */}
        <div aria-hidden style={{
          position: "absolute", left: 0, right: 0, top: bare ? 0 : 44,
          height: 16, zIndex: 1, pointerEvents: "none",
          background: "linear-gradient(to bottom, var(--card) 0%, color-mix(in srgb, var(--card) 60%, transparent) 50%, transparent 100%)",
        }} />

        {/* Messages scroll surface.
         *
         * overflowX: "hidden" — the previous setting (only `overflowY: "auto"`)
         * implicitly left horizontal overflow as `visible`, but with
         * ::-webkit-scrollbar height:4px set globally, ANY inner content
         * that nudged past the container width (a long unwrapped URL,
         * a wide tool output, a long inline code span) painted a
         * horizontal scrollbar across the bottom of the messages area
         * even though we never actually want horizontal scrolling here.
         * Force-clip it so the bar appears only when the user genuinely
         * overflows vertically. */}
        {/* chat-main — constant parent so ChatInput keeps its instance
            across the landing↔normal switch. The composer (single instance)
            always lives below; the surrounding spacers/headline/scroll
            surface ANIMATE between the two layouts rather than being swapped
            in and out, so the centered landing bar glides down to its docked
            position without remounting ChatInput (the typed draft survives).

            Landing:  top spacer flex 1 · headline visible · scroll surface
                      collapsed (flex 0, no messages) · bottom spacer flex 1
                      ⇒ composer centered between the two equal spacers.
            Normal:   top/bottom spacers flex 0 · headline collapsed · scroll
                      surface flex 1 ⇒ transcript fills, composer docked.

            All four flex-grows + the headline transition over 0.3s. None of
            these elements unmount on the switch, so React keeps every node
            (including ChatInput) stable. */}
        <div style={{ flex: 1, display: "flex", flexDirection: "column", minHeight: 0, position: orbit ? "relative" : undefined }}>
          {/* Top spacer — pushes the centered block down in landing,
              collapses to nothing in normal mode. Always present. */}
          <div style={{ flexGrow: landing && !orbit ? 1 : 0, flexShrink: 0, flexBasis: "0%", transition: "flex-grow 0.3s ease" }} aria-hidden />
          {/* Fleet's canvas fills the column (absolute, see .fr-map); this spacer holds the composer at the bottom */}
          {orbit && <div style={{ flex: 1 }} aria-hidden />}
          {orbit && fleetPanel === "fleet" && effectiveSessionId && (
            <FleetConversation onClose={() => setFleetPanel(null)} busy={isStreaming} head={{ left: fleetHeadLeft, right: fleetHeadRight }}
              chat={<PaneSessionProvider sessionId={effectiveSessionId}><ChatView key="fleet-conversation" paneSessionId={effectiveSessionId} bare /></PaneSessionProvider>} />
          )}
          {orbit && fleetPanel && fleetPanel !== "fleet" && agentSessions.some(s => s.id === fleetPanel) && (
            <FleetCockpit session={agentSessions.find(s => s.id === fleetPanel)!} onClose={() => setFleetPanel(null)} head={{ left: fleetHeadLeft, right: fleetHeadRight }}
              chat={<PaneSessionProvider sessionId={fleetPanel}><ChatView key={fleetPanel} paneSessionId={fleetPanel} bare="header" /></PaneSessionProvider>} />
          )}
          {orbit && <FleetRoots sessions={demoSessions.length ? [...agentSessions, ...demoSessions] : agentSessions} onOpen={setFleetPanel} onLeave={(id) => useAppStore.getState().setActiveSession(id)} panelId={fleetPanel} head={{ left: fleetHeadLeft, right: fleetHeadRight, mid: fleetHeadMid }} dock={fleetDock}
            onTarget={onFleetTarget} fleetSessionId={isControlCenter ? effectiveSessionId : null} />}
          {/* Headline — fades + collapses out of the flow when leaving
              landing. maxHeight gives the height collapse something to
              animate; overflow hidden clips it as it shrinks. */}
          <div
            aria-hidden={!landing || orbit}
            style={{
              flexShrink: 0,
              overflow: "hidden",
              opacity: landing && !orbit ? 1 : 0,
              maxHeight: landing && !orbit ? 80 : 0,
              transform: landing ? "none" : "translateY(-6px)",
              transition: "opacity 0.25s ease, max-height 0.3s ease, transform 0.3s ease",
              pointerEvents: landing ? "auto" : "none",
            }}
          >
            <LandingHeadline composing={isComposing} />
          </div>
          {/* Messages scroll surface — ALWAYS mounted (keeps scrollRef /
              contentRef stable). flex 0 in landing (it has no messages to
              show and must not steal the centering space); flex 1 in normal
              so the transcript fills the column. The flex-grow change is what
              the spacers animate against. */}
          <div
            ref={scrollRef}
            data-chat-scroll="1"
            style={{ flex: landing || orbit ? 0 : 1, display: orbit ? "none" : undefined, transition: "flex-grow 0.3s ease", overflowY: "auto", overflowX: "hidden", overscrollBehavior: "none", minHeight: 0 }}
            onContextMenu={(e) => {
                const sel = window.getSelection()?.toString().trim() ?? "";
                if (!sel) return;
                e.preventDefault();
                const winH = window.innerHeight;
                const menuH = 180;
                const y = e.clientY + menuH > winH - 12 ? e.clientY - menuH : e.clientY;
                setChatCtxMenu({ x: e.clientX, y, text: sel });
              }}
            >
            <div ref={contentRef}>
              <div style={{ maxWidth: 920, margin: "0 auto", width: "100%", padding: "24px 32px 8px" }}>
                {/* Landing collapses this surface to zero height, so anything
                    handed to it would only sit clipped behind the centered
                    composer — hand it nothing. (Compose mode gets here with
                    the welcome line already in `messages`; it re-appears above
                    the transcript the moment the surface docks.) */}
                <MessageList key={effectiveSessionId ?? "fleet"} messages={landing ? NO_MESSAGES : messages} latestUserMsgRef={latestUserMsgRef} />
                {/* Suppress StreamingMessage while a compaction pill is
                    active — /compact runs entirely server-side (no agent
                    turn, no thinking, no tools), so the idle "Thinking…"
                    / shimmer would be misleading. The inline status pill
                    below is the only feedback surface for this flow. */}
                {isStreaming && !compactionPillActive && (
                  <StreamingMessage text={streamingText} thinking={streamingThinking} />
                )}
                {effectiveSessionId && <ContainerSetupPill sessionId={effectiveSessionId} />}
                {effectiveSessionId && <CompactionPill sessionId={effectiveSessionId} />}
                <div ref={bottomRef} />
                <div style={{ height: scrollSpacer }} />
              </div>
            </div>
          </div>

          {/* ── Messages → chat-input transition strip (normal mode) ──
              Mirror of the header's tail strip, flipped. 16px gradient
              from transparent (top) to var(--card) (bottom) so messages
              scrolling down fade out instead of slamming into the input.
              Negative marginTop pulls the strip UP into the messages
              area; flex-shrink:0 + relative positioning keeps it on top
              of message content (z-index 1 vs messages 0). Suppressed on
              the centered landing — there are no messages to fade. */}
          {!landing && (
            <div aria-hidden style={{
              height: 16, marginTop: -16,
              flexShrink: 0, zIndex: 1, position: "relative",
              pointerEvents: "none",
              background: "linear-gradient(to top, var(--card) 0%, color-mix(in srgb, var(--card) 60%, transparent) 50%, transparent 100%)",
            }} />
          )}

          {/* Composer — single instance, ALWAYS rendered here (never moved
              into a branch that unmounts). Centered (capped width) in
              landing, full-width docked in normal mode. The width/padding
              transition so the bar eases out to full width as it docks; the
              vertical glide is driven by the spacers above/below.
              maxWidth uses a large numeric (not "100%") in normal mode so the
              max-width transition has two animatable endpoints — the chat
              column is narrower than 2000px in practice, so it reads as
              full-width while still easing. */}
          <div data-fleet-composer={orbit ? "1" : undefined} style={{
            // Fleet's own conversation is read here and written in Fleet's composer
            ...(bare === true ? { display: "none" } : {}),
            width: "100%",
            // on Fleet's map it keeps one width: it must not jump wider once Fleet has a conversation
            maxWidth: landing || orbit ? 720 : 2000,
            margin: "0 auto",
            paddingInline: landing || orbit ? 24 : 0,
            ...(orbit ? {} : { transition: "max-width 0.3s ease, padding 0.3s ease" }),
            // on Fleet the canvas runs under the composer, which floats above it
            ...(orbit ? { position: "relative" as const, zIndex: fleetPanel ? 9 : 2 } : {}),
            // dived into an agent, the agent's own composer takes over: Fleet's fades out of the way and comes back on the way out
            ...(orbit && fleetPanel && fleetPanel !== "fleet" ? { position: "absolute" as const, left: 0, right: 0, bottom: 0, opacity: 0, pointerEvents: "none" as const, visibility: "hidden" as const, transition: "opacity .18s ease, visibility 0s .18s" } : orbit ? { opacity: 1, visibility: "visible" as const, transition: "opacity .25s ease .15s, max-width 0.3s ease, padding 0.3s ease" } : {}),
          }}>
            {activeSession && <ExternalStatusLine session={activeSession} />}
            <ChatInput
              // ── Per-session input state ──
              // ChatInput holds its own `value` state. Without `key`, React
              // keeps the same instance across session switches, so a
              // half-typed message in agent A leaks into agent B's input
              // box. Keying by effectiveSessionId remounts the component
              // when the active session changes, giving each session its
              // own draft. Trade-off: typing in A then switching to B
              // discards A's draft instead of preserving it. Acceptable
              // — that's the standard mental model for chat apps.
              key={effectiveSessionId ?? "fleet-empty"}
              headSlot={orbit ? setFleetDock : undefined}
              hideModel={!!target}
              onSend={target ? (text, attachments) => { for (const id of target.ids) void wsManager.send(id, text, attachments); } : isControlCenter ? handleStaffSend : handleAgentSend}
              // Empty-hub / compose source picker — the composer's "+"
              // (and the empty-landing affordance) spawns a draft agent
              // and deep-links the toolbar into the matching source tab.
              onNewSource={(tab) => {
                window.dispatchEvent(new Event("fleet:new-agent"));
                requestAnimationFrame(() => {
                  window.dispatchEvent(new CustomEvent("fleet:open-source-tab", { detail: { tab } }));
                });
              }}
              onStop={handleStop}
          disabled={isStreaming}
          streaming={isStreaming}
          locked={!!permissionRequest || !!cursorQuestion || !!cursorPlan}
          askQuestion={shownAsk}
          onAnswerQuestion={effectiveSessionId ? (id, answers) => {
            // Fleet's own card: the answer is the user's reply to Fleet,
            // sent as is (not to the planner, which would take it for a goal).
            if (isFleetAsk(id)) { void wsManager.send(effectiveSessionId, fleetAnswerText(answers)); return; }
            wsManager.sendAskQuestionResponse(effectiveSessionId, id, true, answers);
          } : undefined}
          onSkipQuestion={effectiveSessionId ? (id) => {
            if (isFleetAsk(id)) { setSkippedFleetAsk(id); return; }
            wsManager.sendAskQuestionResponse(effectiveSessionId, id, false, []);
          } : undefined}
          // Which pane this composer is in (undefined in the single view):
          // its permission keys and the broadcast composer events follow
          // the pane that owns input.
          paneIdx={paneIdx}
          permissionRequest={permissionRequest && permissionRequest.tool_name !== "AskUserQuestion" ? permissionRequest : null}
          onPermissionAllow={effectiveSessionId ? (id) => wsManager.sendPermissionResponse(effectiveSessionId, id, true, false) : undefined}
          onPermissionAllowAlways={effectiveSessionId ? (id) => wsManager.sendPermissionResponse(effectiveSessionId, id, true, true) : undefined}
          onPermissionDeny={effectiveSessionId ? (id) => wsManager.sendPermissionResponse(effectiveSessionId, id, false, false) : undefined}
          placeholder={
            shownAsk
              ? "Type a custom answer…  or pick an option above"
              : cursorQuestion
              ? "Answer above to continue…"
              : cursorPlan
                ? "Review the plan above to continue…"
                : permissionRequest
              ? permissionRequest.tool_name === "AskUserQuestion"
                ? "Respond above to continue…"
                : permissionRequest.tool_name === "ExitPlanMode" || permissionRequest.tool_name === "EnterPlanMode"
                  ? "Review the plan above to continue…"
                  : "Approve or deny above to continue…"
              : target
                ? `Message ${target.label}…`
              : fleetFocused
                ? "Tell Fleet what to do: start a session, hand off a task, check on an agent…"
              : isControlCenter
                ? fleetGlobalMode === "auto"
                  ? "Describe a goal — Fleet plans and dispatches it across your agents…"
                  : fleetGlobalMode === "copilot"
                    ? "Describe a goal — Fleet plans it across your agents for you to approve…"
                    : "Ask anything…  @ to target a specific agent"
                : isComposing
                  ? "Describe a task…"
                  : "Send a message…"
          }
          // Fleet hub picker reads the Staff Agent row so the user's
          // last switch is what shows up; non-hub paths keep using
          // `activeSession` (real session in session mode, the
          // composerVirtualSession in compose mode).
          // While the composer is open (new Fleet task / draft) the picker must
          // reflect the COMPOSER's pick: chat-input writes picks to the composer
          // field (setComposerField) when there's no session id. Reading
          // staffSession here instead left compose-mode picks with no visual
          // feedback — the pick still applied on commit, but the rail + chip
          // never updated, so it read as "can't select a model". Outside
          // compose: the Staff row in the hub, the active session elsewhere.
          model={resolveChipModel(
            chipTool,
            !effectiveSessionId
              ? (composer.modelName ?? startupDefault.model)
              : isControlCenter
                ? (staffSession?.model_name ?? startupDefault.model)
                // Real session: NEVER substitute the startup default. A
                // spawned gemini session with model_name NULL used to show
                // the user's persisted default (e.g. gpt-5.5), and the chip
                // resolver matches by model id first — so it rendered a
                // CODEX face on a GEMINI session. Null renders the session's
                // own provider with a "Default" label instead.
                : (activeSession?.model_name ?? null),
            discoveredModels,
          )}
          tool={chipTool}
          // Real context-fill + cumulative session stats. The fill
          // comes from the bridge's reading when there is one, else
          // from the in-store messages array, as the totals do. The arc
          // shows the LATEST assistant turn's input fill (so the
          // user sees how much room remains for the next prompt);
          // the popover's "Session usage" section shows totals
          // across every assistant turn so far.
          {...(() => {
            // Cumulative totals — every assistant turn that ever
            // reported usage (cost-tracked).
            let inputTotal = 0, outputTotal = 0;
            let cacheReadTotal = 0, cacheWriteTotal = 0;
            let turns = 0;
            let lastUsage: typeof messages[number]["usage"] = undefined;
            // Pull a message's plain text out of its string|blocks content so we
            // can spot the compaction boundary marker.
            const textOf = (c: typeof messages[number]["content"]): string =>
              typeof c === "string"
                ? c
                : Array.isArray(c)
                  ? c.map(b => (b && typeof b === "object" && "text" in b ? String((b as { text?: unknown }).text ?? "") : "")).join("")
                  : "";
            for (const msg of messages) {
              // A /compact boundary frees the model's context: everything before
              // it was replaced by the summary. Reset the "last turn" view so the
              // context arc reflects the post-compact state, not the pre-compact
              // peak (otherwise it stays pinned at the old 277k/200k reading).
              if (textOf(msg.content).includes("[fleet:compact-summary]")) {
                lastUsage = undefined;
                continue;
              }
              if (msg.role !== "assistant" || !msg.usage) continue;
              const mu = msg.usage;
              inputTotal       += mu.input_tokens       ?? 0;
              outputTotal      += mu.output_tokens      ?? 0;
              cacheReadTotal   += mu.cache_read_tokens  ?? 0;
              cacheWriteTotal  += mu.cache_write_tokens ?? 0;
              turns += 1;
              lastUsage = mu;
            }
            // Latest turn's "what the model saw" — input + both
            // cache lanes. The arc tracks how close THIS request
            // was to the cap, not the cumulative total.
            // Prefer the bridge's reading (`liveContext`). A message's `usage`
            // is the whole turn's total: Claude Code sums every model call of
            // the turn, so a turn with ten tool calls counts its cached prefix
            // ten times and the bar overshoots. A /compact drops the reading
            // (ws-manager, `compaction_done`), so one that is here is current,
            // the first turn's included: Codex sends it before the turn's
            // usage-bearing message lands.
            // An Auto session's reading counts only if it came after the last
            // route: an older one describes the model routed before.
            const live = liveContext && liveContext.window > 0
              && (!routedTurn || liveContext.at >= routedTurn.at) ? liveContext : undefined;
            // Fallback for agents whose bridge sends no reading: the latest
            // turn's input + both cache lanes against the window the picker
            // lists for the model (see contextWindowForModel).
            const lastInputView = live
              ? live.used
              : lastUsage
                ? (lastUsage.input_tokens ?? 0)
                  + (lastUsage.cache_read_tokens ?? 0)
                  + (lastUsage.cache_write_tokens ?? 0)
                : 0;
            const max = live
              ? live.window
              : contextWindowForModel(
                  routedTurn?.model ?? (activeSession ?? shownSession)?.model_name,
                  providerTiles,
                  discoveredModels,
                  routedTurn?.agent ?? (activeSession ?? shownSession)?.tool,
                );
            return {
              contextPercent: lastInputView / max,
              contextUsedTokens: lastInputView,
              contextMaxTokens: max,
              sessionUsage: {
                inputTotal, outputTotal,
                cacheReadTotal, cacheWriteTotal,
                turns,
                costUsd: activeSession?.budget_used,
                startedAt: activeSession?.created_at,
              },
            };
          })()}
          projectPath={isControlCenter ? undefined : activeSession?.project_path}
          worktreePath={isControlCenter ? undefined : activeSession?.worktree_path}
          branch={isControlCenter ? undefined : activeSession?.worktree_branch}
          sessionId={effectiveSessionId}
          permissionMode={isControlCenter ? undefined : (activeSession?.permission_mode ?? "default")}
          sandbox={isControlCenter ? null : (activeSession?.sandbox ?? null)}
          toolOverridesRaw={isControlCenter ? null : (activeSession?.tool_overrides ?? null)}
          effort={
            isControlCenter
              ? undefined
              : !effectiveSessionId
                // Compose mode — read the draft's seeded/picked effort (mirrors
                // the model prop above); activeSession is null here so the old
                // `activeSession?.effort ?? "high"` always showed "high".
                ? (composer.effort ?? "high")
                : (activeSession?.effort ?? "high")
          }
          onEffortChange={isControlCenter ? undefined : (e) => {
            if (!effectiveSessionId) {
              // compose mode — no real session yet
              useAppStore.getState().setComposerField({ effort: e });
            } else if (activeSession?.local_only) {
              useAppStore.getState().setDraftField({ effort: e });
            } else {
              updateSession(effectiveSessionId, { effort: e });
              void apiUpdateSession(effectiveSessionId, { effort: e }).catch(() => {});
            }
          }}
          // BranchStrip is the POST-DEPLOY surface — it shows
          // base ← fleet/<slug>-<sid> + diff + Create PR once the
          // session is actually running. Pre-deploy we hide it: the
          // SessionToolbar's chip strip is the setup surface and a
          // dimmed BranchStrip floating above an empty chat reads as
          // noise. Same gate as before: hide while we have no real
          // message yet AND the agent isn't streaming.
          hideBranchStrip={!isControlCenter && !!activeSession && !established && !isStreaming}
          sessionTitle={isControlCenter ? undefined : (activeSession?.title ?? null)}
          // `effectiveSessionId` is the session the chat-input is
          // actually bound to: the real session in session mode, the
          // Staff Agent row in Control Center, or null in compose
          // mode. Routing same-provider model changes through this
          // means the Fleet hub picker now mutates the Staff row
          // instead of dropping the pick on the floor; chat history
          // stays on the same session id so no context is lost.
          // Compose mode keeps its undefined handler — chat-input's
          // own fallback writes the pick into `composer.modelName`.
          onModelChange={effectiveSessionId ? (m) => handleModelChange(effectiveSessionId, m) : undefined}
          autoMode={isControlCenter ? fleetAutoMode : undefined}
          onToggleAutoMode={isControlCenter ? toggleFleetAutoMode : undefined}
          controlCenter={isControlCenter}
          slotAbove={
            <>
              {/* Non-AskUserQuestion permission gates (Bash, Edit, Read, …)
                  now render INLINE inside the composer (it grows to host the
                  Allow/Deny card). See ChatInput's permissionRequest prop.
                  Only the AskUserQuestion variant keeps the attached card. */}
              {permissionRequest && permissionRequest.tool_name === "AskUserQuestion" && effectiveSessionId ? (
                <PermissionDialog
                  request={permissionRequest}
                  paneIdx={paneIdx}
                  onAllow={(id) => wsManager.sendPermissionResponse(effectiveSessionId, id, true, false)}
                  onAllowAlways={(id) => wsManager.sendPermissionResponse(effectiveSessionId, id, true, true)}
                  onDeny={(id) => wsManager.sendPermissionResponse(effectiveSessionId, id, false, false)}
                />
              ) : null}
              {cursorQuestion && effectiveSessionId ? (
                <CursorQuestionCard
                  question={cursorQuestion}
                  onAnswer={(id, outcome) => wsManager.sendQuestionResponse(effectiveSessionId, id, outcome)}
                  onSkip={(id) => wsManager.sendQuestionResponse(effectiveSessionId, id, { outcome: "skipped" })}
                />
              ) : null}
              {/* AskUserQuestion now renders INLINE inside the composer
                  (it grows to host the options). See ChatInput's askQuestion
                  prop — no separate card above the box. */}
              {cursorPlan && effectiveSessionId ? (
                <CursorPlanCard
                  plan={cursorPlan}
                  onAccept={(id) => wsManager.sendPlanResponse(effectiveSessionId, id, { outcome: "accepted" })}
                  onReject={(id) => wsManager.sendPlanResponse(effectiveSessionId, id, { outcome: "rejected" })}
                />
              ) : null}
              {/* Fleet decision card — surfaces what the co-pilot
                  thinks should happen after the last agent turn.
                  Self-gated: returns null when the session is in
                  manual mode or has no pending decision. */}
              {!isControlCenter && effectiveSessionId && (
                <ChatDecisionCard
                  sessionId={effectiveSessionId}
                  onSend={(text) => handleAgentSend(text)}
                />
              )}
              {/* Home delegation — the composer as a "delegate a goal" input.
                  On the hub with copilot/auto, the typed message is planned
                  across the fleet and previewed here, then dispatched + tracked
                  inline. Self-gated on isControlCenter so agent chats are
                  untouched. */}
              {isControlCenter && (fleetGlobalMode === "copilot" || fleetGlobalMode === "auto") && delegatePhase === "idle" && (
                <div style={{
                  marginBottom: 8, padding: "7px 11px",
                  fontSize: 11.5, color: "var(--c-low)",
                  background: "var(--c-srf)", border: "1px solid var(--c-brd)", borderRadius: 8,
                  display: "flex", alignItems: "center", gap: 7,
                }}>
                  <Sparkles size={12} strokeWidth={2.2} style={{ color: "rgba(96,165,250,0.95)", flexShrink: 0 }} />
                  <span>Co-pilot on — your next message is planned across the fleet, not sent to chat.</span>
                </div>
              )}
              {isControlCenter && delegatePhase !== "idle" && (
                <div style={{
                  marginBottom: 8, padding: "10px 12px",
                  background: "var(--c-srf)", border: "1px solid var(--c-brd)", borderRadius: 10,
                  display: "flex", flexDirection: "column",
                  animation: "fleet-pane-in 0.18s cubic-bezier(0.22, 1, 0.36, 1) both",
                }}>
                  {delegatePhase === "planning" && (
                    <div style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 12.5, color: "var(--c-med)" }}>
                      <Loader2 size={13} className="animate-spin" style={{ color: "rgba(96,165,250,0.95)" }} />
                      Planning across the fleet…
                    </div>
                  )}
                  {delegatePhase === "preview" && delegatePlan && (
                    delegatePlan.dispatches.length > 0 ? (
                      <PlanPreviewCard
                        dispatches={delegatePlan.dispatches}
                        summary={delegatePlan.summary}
                        titleFor={(id) => agentSessions.find(s => s.id === id)?.title ?? id}
                        onConfirm={(dispatches) => {
                          setDelegatePhase("tracking");
                          // The user's own "Dispatch all": an approved plan.
                          delegateFleet(dispatches, { approved: true, goal: delegateGoal })
                            .then(r => setActiveBatch(r.batch_id))
                            .catch(() => setDelegatePhase("preview"));
                        }}
                        onCancel={() => { setDelegatePhase("idle"); setDelegatePlan(null); }}
                      />
                    ) : (
                      // No existing agent fits (or the fleet is empty) — offer to
                      // spin up a fresh agent on a folder the user picks, then run
                      // the goal there. This is where the "where does it work?"
                      // folder is answered: only when a brand-new agent is needed.
                      <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                        <div style={{ fontSize: 12.5, color: "var(--c-med)", lineHeight: 1.5 }}>
                          {delegatePlan.summary || "No existing agent fits this goal."}
                        </div>
                        <div style={{ fontSize: 11.5, color: "var(--c-low)", lineHeight: 1.5 }}>
                          Pick a folder and Fleet will spin up an agent there to run this goal.
                        </div>
                        <div style={{ display: "flex", gap: 8 }}>
                          <button
                            onClick={async () => {
                              try {
                                // The real native folder dialog lives in the
                                // window-owning shell (electronAPI bridge); the
                                // backend /fs/pick is a no-op. Mirror the
                                // session-toolbar picker, prompt-fallback in dev.
                                const w = window as unknown as { electronAPI?: { openFolderDialog?: () => Promise<string | null> } };
                                const folder = w.electronAPI?.openFolderDialog
                                  ? await w.electronAPI.openFolderDialog()
                                  : window.prompt("Project folder path");
                                if (!folder) return;
                                setDelegatePhase("planning");
                                // The user's own click: an approved batch.
                                setActiveBatch(await runGoalOnFreshAgent(folder, delegateGoal));
                                setDelegatePhase("tracking");
                              } catch {
                                setDelegatePhase("preview");
                              }
                            }}
                            style={{
                              display: "inline-flex", alignItems: "center", gap: 6,
                              padding: "6px 12px", borderRadius: 7, fontSize: 12.5, fontWeight: 600,
                              color: "var(--c-high)", background: "var(--c-srf2)",
                              border: "1px solid var(--c-brd2)", cursor: "pointer", fontFamily: "inherit",
                            }}
                          >
                            <FolderOpen size={13} strokeWidth={2} /> Pick a folder &amp; run here
                          </button>
                          <button
                            onClick={() => { setDelegatePhase("idle"); setDelegatePlan(null); }}
                            style={{
                              padding: "6px 12px", borderRadius: 7, fontSize: 12.5,
                              color: "var(--c-med)", background: "transparent",
                              border: "1px solid var(--c-brd)", cursor: "pointer", fontFamily: "inherit",
                            }}
                          >
                            Cancel
                          </button>
                        </div>
                      </div>
                    )
                  )}
                  {delegatePhase === "tracking" && delegateBatchId && (
                    <>
                      <BatchProgressCard batchId={delegateBatchId} />
                      <button
                        onClick={() => { setDelegatePhase("idle"); setDelegatePlan(null); clearActiveBatch(); }}
                        style={{
                          marginTop: 10, alignSelf: "flex-start",
                          padding: "5px 11px", borderRadius: 7, fontSize: 12, fontWeight: 600,
                          color: "var(--c-med)", background: "transparent",
                          border: "1px solid var(--c-brd)", cursor: "pointer", fontFamily: "inherit",
                        }}
                      >
                        Done
                      </button>
                    </>
                  )}
                </div>
              )}
              {/* Session toolbar — pre-deploy setup row with folder /
                  git+worktree / model / perms / notes. Shown WHILE
                  the session has no messages yet (creation phase).
                  Once the user sends their first message and the
                  chat goes live, the toolbar unmounts and BranchStrip
                  takes over with the full base ← branch / diff / PR
                  view. */}
              {!isControlCenter && activeSession
                && !established && !isStreaming && (
                <SessionToolbar
                  // In compose mode `effectiveSessionId` is null —
                  // pass the synthetic id so the toolbar's internal
                  // store lookup (`sessions.find(s => s.id === ...)`)
                  // misses cleanly and falls back to props. The id
                  // never reaches backend / WS — chat-view's render
                  // is the only place that sees it.
                  sessionId={effectiveSessionId ?? activeSession.id}
                  projectPath={activeSession.project_path || null}
                  tool={activeSession.tool ?? "claude-code"}
                  model={activeSession.model_name ?? null}
                  permissionMode={activeSession.permission_mode ?? "default"}
                  effort={activeSession.effort ?? "high"}
                  claudeSessionId={activeSession.claude_session_id}
                  useWorktree={activeSession.use_worktree ?? true}
                />
              )}
            </>
          }
          agentMentions={isControlCenter ? (() => {
            const agents = agentSessions.map(s => ({
              id: s.id, name: s.title, status: s.status,
              project_path: s.project_path || undefined,
              kind: "agent" as const,
            }));
            const seenPaths = new Set<string>();
            const folders = agentSessions
              .map(s => s.project_path)
              .filter((p): p is string => !!p)
              .filter(p => { if (seenPaths.has(p)) return false; seenPaths.add(p); return true; })
              .map(p => ({
                id: `folder:${p}`,
                name: folderName(p) || p,
                status: "",
                project_path: p,
                kind: "folder" as const,
              }));
            return [...agents, ...folders];
          })() : undefined}
            />
          </div>

          {/* Balancing spacer — centers the landing block vertically by
              pushing equal flex space above (the top spacer) and below the
              composer. Always present (mirrors the top spacer) so it can
              animate flex-grow 1→0 in lockstep; collapses to nothing in
              normal mode. */}
          <div style={{ flexGrow: landing && !orbit ? 1 : 0, flexShrink: 0, flexBasis: "0%", transition: "flex-grow 0.3s ease" }} aria-hidden />
        </div>
      </div>
      {chatCtxMenu && (
        <ChatContextMenu
          x={chatCtxMenu.x}
          y={chatCtxMenu.y}
          text={chatCtxMenu.text}
          sessionId={effectiveSessionId}
          onClose={closeChatCtxMenu}
        />
      )}
    </div>
  );
}

/** The Fleet decision card in a chat's composer slot. Exported for tests. */
export function ChatDecisionCard({ sessionId, onSend }: {
  sessionId: string;
  onSend: (text: string) => void;
}) {
  return (
    <FleetDecisionCard
      sessionId={sessionId}
      onSend={onSend}
      onAnswer={(question) => {
        // Pre-fill the user's input with the question verbatim so they can
        // edit or append before sending. Fires through the same custom event
        // the @-mention picker uses to nudge the input. Names this chat's
        // session so the text lands in this pane's composer even if the pane
        // isn't focused yet (see ChatContextMenu's sessionId).
        window.dispatchEvent(new CustomEvent("fleet:focus-input", {
          detail: { text: question, sessionId },
        }));
      }}
    />
  );
}

/** Right-click menu on a transcript selection. Exported for tests. */
export function ChatContextMenu({ x, y, text, sessionId, onClose }: {
  x: number; y: number; text: string;
  /** The chat this transcript belongs to. Its prompts go to that chat's
   *  composer. In a split view this pane may not be the focused one yet: a
   *  click reaches the pane's click-to-focus handler only after the item has
   *  sent its prompt, and WebKit doesn't focus a clicked button. */
  sessionId?: string | null;
  onClose: () => void;
}) {
  const menuRef = useRef<HTMLDivElement>(null);

  // Dismiss on a click outside the menu, or on Escape.
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // Claim the key so closing this does nothing else: no stop, no back
      // to Fleet, no permission deny. This document listener runs before
      // those window ones.
      claimEscape(e);
      onClose();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => { document.removeEventListener("mousedown", onDown); document.removeEventListener("keydown", onKey); };
  }, [onClose]);

  const dispatch = (prompt: string) => {
    window.dispatchEvent(new CustomEvent("fleet:focus-input", { detail: { text: prompt, sessionId } }));
    onClose();
  };

  const Row = ({ icon: Icon, label, onClick }: { icon: React.ElementType; label: string; onClick: () => void }) => (
    <button
      onClick={onClick}
      style={{
        display: "flex", alignItems: "center", gap: 8, width: "100%",
        padding: "5px 8px", background: "none", border: "none",
        borderRadius: 6, cursor: "pointer", fontSize: 12, textAlign: "left",
        color: "var(--c-med)", fontFamily: "inherit",
      }}
      onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf)"; e.currentTarget.style.color = "var(--c-high)"; }}
      onMouseLeave={e => { e.currentTarget.style.background = "none"; e.currentTarget.style.color = "var(--c-med)"; }}
    >
      <Icon size={11} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />
      <span>{label}</span>
    </button>
  );

  const Sep = () => <div style={{ height: 1, background: "var(--c-brd)", margin: "3px 0" }} />;

  const preview = text.length > 60 ? text.slice(0, 60) + "…" : text;

  return (
    <div ref={menuRef} style={{
      position: "fixed", left: x, top: y,
      zIndex: 9999, minWidth: 200,
      borderRadius: 10, padding: "4px",
      background: "var(--popover)",
      border: "1px solid var(--c-brd2)",
      boxShadow: "0 8px 24px rgba(0,0,0,0.18), 0 2px 8px rgba(0,0,0,0.10), 0 0 0 0.5px rgba(0,0,0,0.06)",
    }}>
      <div style={{ padding: "5px 8px 6px", borderBottom: "1px solid var(--c-brd)", marginBottom: 3 }}>
        <div style={{ fontSize: 11, fontWeight: 500, color: "var(--c-ghost)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
          "{preview}"
        </div>
      </div>
      <Row icon={Copy} label="Copy" onClick={() => { void navigator.clipboard.writeText(text); onClose(); }} />
      <Sep />
      <Row icon={Sparkles} label="Explain this" onClick={() => dispatch(`Explain the following:\n\n> ${text}`)} />
      <Row icon={HelpCircle} label="Ask about this" onClick={() => dispatch(`> ${text}\n\n`)} />
      <Row icon={Scissors} label="Summarize" onClick={() => dispatch(`Summarize the following in one sentence:\n\n> ${text}`)} />
      <Sep />
      <Row icon={Globe} label="Search online" onClick={() => {
        const url = `https://www.google.com/search?q=${encodeURIComponent(text)}`;
        openExternalUrl(url);
        onClose();
      }} />
    </div>
  );
}

/* ══════════════════════════════════════
   FLEET — control-center surface (dashboard or empty welcome)
══════════════════════════════════════ */

/* ── SessionBreadcrumb ────────────────────────────────────────────
   Top-left of the chat header:
     📁 <folder path> / <session title>  [✎ on hover]
   Hover over the cluster surfaces a pencil glyph next to the title;
   clicking it swaps the title <span> for an inline <input> at the
   same position. Enter commits, Esc cancels, blur saves (same as
   Enter) so the user can't accidentally lose a typed name. No
   separate dropdown / popover — feels more like an in-place rename
   than a modal action.

   The folder side is the FULL project_path (not just the basename) —
   the previous breadcrumb showed `folderName / sessionTitle` which
   read as `lalala / lalala` once the session title was derived from
   the same basename. Showing the full path makes the two halves
   carry distinct information again. Long paths middle-truncate to
   keep the header from blowing out. Exported for tests. */
export function SessionBreadcrumb({
  projectPath,
  worktreePath,
  title,
  branch,
  onRename,
  readonly = false,
}: {
  projectPath: string | null;
  worktreePath?: string | null;
  title: string;
  branch?: string | null;
  onRename: (next: string) => void;
  readonly?: boolean;
}) {
  const [hover, setHover] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(title);
  const [dropdownOpen, setDropdownOpen] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const dropdownRef = useRef<HTMLDivElement>(null);

  // Refocus + select-all when we enter edit mode so the user can
  // type immediately. Re-sync the draft from the prop too — covers
  // the case where the title changed under us (commitComposer
  // resolved title via folder basename, etc.) since the last edit.
  useEffect(() => {
    if (editing) {
      setDraft(title);
      requestAnimationFrame(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      });
    }
  }, [editing, title]);

  const commit = () => {
    const next = draft.trim();
    if (next && next !== title) onRename(next);
    setEditing(false);
  };

  useEffect(() => {
    if (!dropdownOpen) return;
    const handler = (e: MouseEvent) => {
      if (dropdownRef.current && !dropdownRef.current.contains(e.target as Node)) {
        setDropdownOpen(false);
        setHover(false);
      }
    };
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [dropdownOpen]);

  if (readonly) return (
    <span style={{ fontSize: 13, fontWeight: 600, color: "var(--c-high)", padding: "4px 6px", fontFamily: "var(--font-sans)", letterSpacing: "-0.02em" }}>
      Fleet
    </span>
  );

  const folderBasename = projectPath ? folderName(projectPath) : null;
  const branchShort = branch ? branch.replace(/^[^/]+\//, "") : null;
  const leftLabel = branchShort || folderBasename;

  return (
    <div
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      style={{
        display: "inline-flex", alignItems: "center", gap: 6,
        padding: "4px 6px", borderRadius: 6, flexShrink: 1, minWidth: 0,
        color: "var(--c-high)",
        transition: "background 0.12s",
        background: hover ? "var(--c-srf)" : "none",
      }}
    >
      {leftLabel && (
        <div ref={dropdownRef} style={{ position: "relative", flexShrink: 0 }}>
          <button
            onClick={() => setDropdownOpen(v => !v)}
            style={{
              display: "inline-flex", alignItems: "center",
              fontSize: 13, fontWeight: 500, color: "var(--c-high)",
              fontFamily: "var(--font-sans)", letterSpacing: "-0.015em",
              background: "none", border: "none", padding: 0, margin: 0,
              cursor: "pointer", outline: "none",
            }}
          >
            {leftLabel}
          </button>
          {dropdownOpen && (
            <div style={{
              position: "absolute", top: "calc(100% + 4px)", left: 0,
              zIndex: 9999, minWidth: 180,
              borderRadius: 10, padding: "4px",
              background: "var(--popover)",
              border: "1px solid var(--c-brd2)",
              boxShadow: "0 8px 24px rgba(0,0,0,0.18), 0 2px 8px rgba(0,0,0,0.10), 0 0 0 0.5px rgba(0,0,0,0.06)",
            }}>
              {([
                {
                  icon: FolderOpen,
                  label: "Show in Finder",
                  action: () => {
                    const target = worktreePath || projectPath!;
                    (window as unknown as { electronAPI?: { showItemInFolder?: (p: string) => void } }).electronAPI?.showItemInFolder?.(target);
                    setDropdownOpen(false);
                    setHover(false);
                  },
                },
                {
                  icon: Copy,
                  label: "Copy path",
                  action: () => {
                    void navigator.clipboard.writeText(projectPath!);
                    setDropdownOpen(false);
                    setHover(false);
                  },
                },
                ...(branch ? [{
                  icon: GitBranch,
                  label: "Copy branch name",
                  action: () => {
                    void navigator.clipboard.writeText(branch);
                    setDropdownOpen(false);
                    setHover(false);
                  },
                }] : []),
              ] as { icon: React.ElementType; label: string; action: () => void }[]).map(({ icon: Icon, label, action }) => (
                <button
                  key={label}
                  onClick={action}
                  style={{
                    display: "flex", alignItems: "center", gap: 8,
                    width: "100%", textAlign: "left",
                    padding: "5px 8px", borderRadius: 6,
                    fontSize: 12, color: "var(--c-med)",
                    background: "none", border: "none", cursor: "pointer",
                    fontFamily: "inherit",
                  }}
                  onMouseEnter={e => {
                    e.currentTarget.style.background = "var(--c-srf)";
                    e.currentTarget.style.color = "var(--c-high)";
                  }}
                  onMouseLeave={e => {
                    e.currentTarget.style.background = "none";
                    e.currentTarget.style.color = "var(--c-med)";
                  }}
                >
                  <Icon size={11} style={{ color: "var(--c-ghost)", flexShrink: 0 }} />
                  <span>{label}</span>
                </button>
              ))}
            </div>
          )}
        </div>
      )}
      {leftLabel && (
        <span style={{ color: "var(--c-ghost)", fontSize: 12, flexShrink: 0, fontFamily: "var(--font-sans)" }}>/</span>
      )}
      {editing ? (
        <input
          ref={inputRef}
          value={draft}
          onChange={e => setDraft(e.target.value)}
          onKeyDown={e => {
            if (e.key === "Enter") { e.preventDefault(); commit(); }
            // Claim it: cancelling the rename must not also deny a pending
            // permission card.
            else if (e.key === "Escape") { claimEscape(e.nativeEvent); setEditing(false); }
          }}
          onBlur={commit}
          spellCheck={false}
          style={{
            fontSize: 13, fontWeight: 400,
            color: "var(--c-high)",
            fontFamily: "var(--font-sans)", letterSpacing: "-0.01em",
            background: "rgba(255,255,255,0.05)",
            border: "1px solid rgba(255,255,255,0.14)",
            borderRadius: 4,
            padding: "1px 6px",
            outline: "none",
            minWidth: 120,
            maxWidth: 320,
          }}
        />
      ) : (
        <span
          onClick={readonly ? undefined : () => setEditing(true)}
          title={readonly ? undefined : "Rename session"}
          style={{
            fontSize: 13, fontWeight: 400, color: "var(--c-med)",
            fontFamily: "var(--font-sans)", letterSpacing: "-0.01em",
            whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis",
            minWidth: 0,
            cursor: readonly ? "default" : "text",
            borderRadius: 4,
            padding: "1px 4px",
            margin: "0 -4px",
            background: hover && !readonly ? "rgba(var(--fg-rgb), 0.06)" : "transparent",
            transition: "background 0.1s",
          }}
        >
          {title}
        </span>
      )}
    </div>
  );
}

/** Centered landing headline shown above the composer on the empty Fleet
 *  hub and the empty compose screen. On the hub you talk to Fleetify, which
 *  picks or starts the agents; New session (`composing`) starts one agent on
 *  one task, so it asks for the task. The placeholder inside the composer
 *  carries the context-specific prompt. */
export function LandingHeadline({ composing = false }: { composing?: boolean }) {
  return (
    <h1 style={{
      margin: "0 0 18px",
      fontSize: 26, fontWeight: 600, letterSpacing: "-0.025em",
      color: "var(--foreground)", textAlign: "center", lineHeight: 1.2,
    }}>
      {composing ? "What are we working on?" : "Talk to Fleetify"}
    </h1>
  );
}

/* ── Panel view menu ──
 *
 * Claude Code-style dropdown anchored to the panel-toggle button in
 * the chat header. Six entries with right-aligned keyboard shortcut
 * hints. Selecting any item opens the right panel and switches it
 * to that view. Same shortcuts also fire globally via
 * use-keyboard-shortcuts so the user never needs the menu open to
 * reach them.
 *
 * Order matches the reference: Preview, Diff, Terminal, Files,
 * Tasks, Plan. The four with shortcuts use the modifier hints that
 * Claude Code Desktop ships (⇧⌘P / ⇧⌘D / ⌃` / ⇧⌘F on macOS; the
 * Ctrl+Shift+… equivalents on Windows / Linux). */
const PANEL_VIEWS: {
  id: WorkspaceView;
  label: string;
  Icon: React.ComponentType<{ size: number; strokeWidth?: number }>;
  /** Keyboard shortcut as platform-neutral tokens — rendered per-OS via
   *  formatShortcut(). Order is modifier-then-key. */
  shortcut?: string[];
}[] = [
  { id: "preview",  label: "Preview",  Icon: Play,             shortcut: ["Shift", "Mod", "P"] },
  { id: "browser",  label: "Browser",  Icon: Globe,            shortcut: ["Shift", "Mod", "B"] },
  { id: "diff",     label: "Diff",     Icon: GitCompareArrows, shortcut: ["Shift", "Mod", "D"] },
  { id: "terminal", label: "Terminal", Icon: TerminalIcon,     shortcut: ["Ctrl", "`"] },
  { id: "files",    label: "Files",    Icon: FolderOpen,       shortcut: ["Shift", "Mod", "F"] },
  { id: "tasks",    label: "Tasks",    Icon: ListTodo },
  { id: "memories", label: "Memories", Icon: Layers },
  // Agent panel intentionally NOT listed — it's auto-spawned by
  // sub-agent dispatch lifecycle events (subagent_start in ws-manager),
  // not something the user opens manually. Adding a menu entry made
  // it look like an idle workspace pane, which it isn't.
];

/** Exported for tests. */
export function PanelViewMenu({
  open, activeViews, onSelectView, onRemoveView, sessionId, withAgent,
}: {
  open: boolean;
  /** the session whose workspace this picks for, when it is not the active one (an agent dived into on Fleet's map) */
  sessionId?: string | null;
  /** list the Agent view too: on Fleet every view of the agent can be opened by hand */
  withAgent?: boolean;
  activeViews: WorkspaceView[];
  /** Kept for back-compat with callers that still pass an onToggle.
   *  The "Close panel" footer was dropped — toggling open/closed is
   *  now an emergent property of having any view in activeViews,
   *  not a separate row in the picker. */
  onToggle?: () => void;
  onSelectView: (v: WorkspaceView) => void;
  onRemoveView: (v: WorkspaceView) => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  // the menu opens in a layer of its own, above everything: a page laid over the chat (Fleet's) must not cover it
  const [at, setAt] = useState<{ top: number; right: number } | null>(null);
  // Read straight from the store rather than plumbing two more props through
  // the pane/global branch at the call site — the menu is the only consumer.
  const storeActiveId = useAppStore((s) => s.activeSessionId);
  const activeSessionId = sessionId ?? storeActiveId;
  const staffSessionId  = useAppStore((s) => s.staffSessionId);
  const views: typeof PANEL_VIEWS = withAgent ? [...PANEL_VIEWS, { id: "process", label: "Agent", Icon: Sparkles }] : PANEL_VIEWS;

  useEffect(() => {
    if (!menuOpen) return;
    const click = (e: MouseEvent) => {
      const t = e.target as Node;
      if (wrapRef.current?.contains(t) || menuRef.current?.contains(t)) return;
      setMenuOpen(false);
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // Claim the key so closing this does nothing else: no stop, no back
      // to Fleet, no permission deny. This document listener runs before
      // those window ones.
      claimEscape(e);
      setMenuOpen(false);
    };
    document.addEventListener("mousedown", click);
    document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", click); document.removeEventListener("keydown", esc); };
  }, [menuOpen]);

  const toggle = useCallback((v: WorkspaceView) => {
    if (activeViews.includes(v)) onRemoveView(v);
    else                          onSelectView(v);
    setMenuOpen(false);
  }, [activeViews, onSelectView, onRemoveView]);

  return (
    <div ref={wrapRef} style={{ position: "relative", display: "flex" }}>
      <button
        onClick={(e) => { const r = e.currentTarget.getBoundingClientRect(); setAt({ top: r.bottom + 5, right: window.innerWidth - r.right }); setMenuOpen(v => !v); }}
        onContextMenu={(e) => { e.preventDefault(); const r = e.currentTarget.getBoundingClientRect(); setAt({ top: r.bottom + 5, right: window.innerWidth - r.right }); setMenuOpen(v => !v); }}
        title="Open panel section"
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        style={{
          width: 22, height: 22, borderRadius: 5,
          display: "flex", alignItems: "center", justifyContent: "center",
          background: menuOpen ? "var(--c-brd)" : "none",
          border: "none", outline: "none",
          color: menuOpen ? "var(--c-med)" : "var(--c-dim)", cursor: "pointer",
          transition: "background 0.1s, color 0.1s",
        }}
        onMouseEnter={(e) => { e.currentTarget.style.background = "var(--c-brd)"; e.currentTarget.style.color = "var(--c-med)"; }}
        onMouseLeave={(e) => {
          if (!menuOpen) { e.currentTarget.style.background = "none"; e.currentTarget.style.color = "var(--c-dim)"; }
        }}
      >
        <PanelRight size={14} />
      </button>

      {menuOpen && at && createPortal(
        <div
          ref={menuRef}
          role="menu"
          style={{
            position: "fixed", top: at.top, right: at.right,
            minWidth: 198, zIndex: 1000,
            background: "var(--popover)",
            border: "1px solid var(--c-brd2)",
            borderRadius: 10,
            padding: 4,
            boxShadow: "0 8px 24px rgba(0,0,0,0.18), 0 2px 8px rgba(0,0,0,0.10), 0 0 0 0.5px rgba(0,0,0,0.06)",
            fontFamily: "inherit",
            animation: "fleetMenuIn 0.12s cubic-bezier(0.4, 0, 0.2, 1)",
          }}
        >
          {views.filter(v => isViewSelectable(v.id, activeSessionId, staffSessionId))
            .map(({ id, label, Icon, shortcut }) => {
            const active = open && activeViews.includes(id);
            return (
              <button
                key={id}
                role="menuitemcheckbox"
                aria-checked={active}
                onClick={() => toggle(id)}
                onMouseDown={(e) => e.preventDefault()}
                style={{
                  display: "flex", alignItems: "center", gap: 8,
                  width: "100%", padding: "5px 8px",
                  background: "transparent",
                  border: "none", outline: "none", borderRadius: 6,
                  color: "var(--c-med)",
                  cursor: "pointer", textAlign: "left",
                  fontSize: 12, fontWeight: 500, letterSpacing: "-0.005em",
                  fontFamily: "inherit", lineHeight: 1.3,
                }}
                onMouseEnter={(e) => {
                  (e.currentTarget as HTMLElement).style.background = "var(--c-srf)";
                  (e.currentTarget as HTMLElement).style.color = "var(--c-high)";
                }}
                onMouseLeave={(e) => {
                  (e.currentTarget as HTMLElement).style.background = "transparent";
                  (e.currentTarget as HTMLElement).style.color = "var(--c-med)";
                }}
              >
                <span style={{
                  width: 13, height: 13,
                  display: "flex", alignItems: "center", justifyContent: "center",
                  color: active ? "var(--c-high)" : "var(--c-ghost)",
                  flexShrink: 0,
                }}>
                  <Icon size={12} strokeWidth={1.7} />
                </span>
                <span style={{ flex: 1, minWidth: 0 }}>{label}</span>
                <span style={{
                  width: 10, marginRight: shortcut ? 6 : 0,
                  display: "inline-flex", alignItems: "center", justifyContent: "center",
                  color: active ? "var(--c-med)" : "transparent",
                  flexShrink: 0,
                }}>
                  <Check size={10} strokeWidth={2.5} />
                </span>
                {shortcut && (
                  <span style={{
                    display: "inline-flex", alignItems: "center", gap: 0,
                    color: "var(--c-ghost)",
                    fontSize: 11,
                    fontFamily: "inherit",
                    flexShrink: 0,
                    fontVariantNumeric: "tabular-nums",
                  }}>
                    {formatShortcut(shortcut)}
                  </span>
                )}
              </button>
            );
          })}
        </div>,
        document.body,
      )}

      <style>{`
        @keyframes fleetMenuIn {
          from { opacity: 0; transform: translateY(-4px) scale(0.98); }
          to   { opacity: 1; transform: translateY(0) scale(1); }
        }
      `}</style>
    </div>
  );
}


/** How many messages one page of a backend session's history holds. */
const READ_ONLY_PAGE = 50;

/* ── A session of another backend ──
 *
 * What the chat view shows for a session another backend holds
 * (`lib/session-backends.ts`): its history from the messages route, and its
 * live frames over the same socket, with the same resume, as a local
 * session's (`wsManager.ensureConnected`). What its capabilities allow comes
 * with it, and nothing else:
 *
 * - `compose`: a plain-text composer (`BackendComposer`), interrupting the
 *   turn (its button, or Escape) and stopping the session; without it, the
 *   composer's place says "Read only".
 * - `answer`: a permission prompt is a card that allows, denies with an
 *   optional reason, or allows for good when the prompt offers it; without
 *   it, and for every other kind of prompt, the prompt shows as text.
 * - no panels, files, memory or Fleet.
 *
 * While its stream is down (it ended or dropped, and its log hasn't flowed
 * again since) and it runs, a quiet line says so. Nothing of it is kept: its messages live in the
 * chat store, in memory, like any session's, and its draft in the
 * composer's state. */
function BackendChatView({ sessionId, paneIdx, onClosePane }: {
  sessionId: string;
  paneIdx?: number;
  onClosePane?: () => void;
}) {
  const { session } = useBackendSession(sessionId);
  const capabilities = useSessionCapabilities(sessionId);
  const linkLost = useBackendLinkStore((s) => s.lost[sessionId] === true);
  const sidebarCollapsed = useAppStore((s) => s.sidebarCollapsed);
  const toggleSidebar = useAppStore((s) => s.toggleSidebar);
  const transcriptFontScale = useAppStore((s) => s.transcriptFontScale);
  const inAppBar = useMemo(() => usesInAppTitleBar(), []);
  const ensureSession = useChatStore((s) => s.ensureSession);
  const setMessages = useChatStore((s) => s.setMessages);
  const { messages, streamingText, streamingThinking, isStreaming, permissionRequest, cursorQuestion, cursorPlan, askQuestion } =
    useChatStore(selectSession(sessionId));
  const latestUserMsgRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  // Follows the newest message unless the reader scrolled up.
  const followRef = useRef(true);
  // Whether older history may be left to fetch, and whether a page of
  // history is on its way: one at a time, so pages land in order.
  const hasOlderRef = useRef(true);
  const loadingRef = useRef(false);

  // The latest page of its history. A turn streaming meanwhile owns the
  // view: its frames build it, and the page would overwrite them.
  useEffect(() => {
    ensureSession(sessionId);
    const atStart = useChatStore.getState().sessions[sessionId];
    if (atStart?.isStreaming) return;
    const before = new Set((atStart?.messages ?? []).map((m) => m.id));
    const reloadsAtStart = wsManager.transcriptReloads.get(sessionId);
    let cancelled = false;
    loadingRef.current = true;
    fetchMessages(sessionId, { limit: READ_ONLY_PAGE })
      .then((rows: unknown) => {
        if (cancelled || !Array.isArray(rows)) return;
        hasOlderRef.current = rows.length >= READ_ONLY_PAGE;
        // An attach reloaded the transcript meanwhile, leaving out the rows
        // a running turn writes to: that page stands, and this one, which
        // may hold them, isn't written. Unless that reload left nothing (it
        // failed, or hasn't landed): then this page is written, and a reload
        // that lands later replaces it with its own.
        if (
          wsManager.transcriptReloads.get(sessionId) !== reloadsAtStart &&
          (useChatStore.getState().sessions[sessionId]?.messages.length ?? 0) > 0
        ) return;
        const now = useChatStore.getState().sessions[sessionId];
        const shown = now?.messages ?? [];
        // A turn ran meanwhile. The page may hold the row it writes to, and
        // what it showed live carries IDs of its own, which the page's rows
        // don't match: the transcript is reloaded instead once the turn is
        // over, which takes the stored rows in place of the live ones.
        if (now?.isStreaming) {
          wsManager.staleViews.add(sessionId);
          return;
        }
        if (shown.some((m) => !before.has(m.id) && !isRendererOnlyMessage(m))) {
          void wsManager.reloadTranscript(sessionId);
          return;
        }
        // What only the renderer added meanwhile (a notice) stays, after it.
        const page = rows.map(parseStoredMessage);
        const onPage = new Set(page.map((m) => m.id));
        const since = shown.filter((m) => !before.has(m.id) && !onPage.has(m.id));
        setMessages(sessionId, [...page, ...since]);
      })
      .catch(() => { /* the frames still come; the page comes with the next open */ })
      .finally(() => { loadingRef.current = false; });
    return () => { cancelled = true; };
  }, [sessionId, ensureSession, setMessages]);

  // Its live frames.
  useEffect(() => {
    wsManager.ensureConnected(sessionId).catch(() => {});
  }, [sessionId]);

  // The page of history before the oldest message shown, once the reader
  // scrolls near the top: put above it, with the reader's place kept.
  const loadOlder = useCallback(() => {
    if (!hasOlderRef.current || loadingRef.current) return;
    const oldest = useChatStore.getState().sessions[sessionId]?.messages[0];
    if (!oldest?.timestamp) return;
    loadingRef.current = true;
    fetchMessages(sessionId, { limit: READ_ONLY_PAGE, before: oldest.timestamp })
      .then((rows: unknown) => {
        if (!Array.isArray(rows)) return;
        if (rows.length < READ_ONLY_PAGE) hasOlderRef.current = false;
        const shown = useChatStore.getState().sessions[sessionId]?.messages ?? [];
        const have = new Set(shown.map((m) => m.id));
        const older = rows.map(parseStoredMessage).filter((m) => !have.has(m.id));
        if (older.length === 0) return;
        // Measured now, right before the page goes in, not when it was
        // asked for: a message that came in live meanwhile is already in
        // the height, so only the page counts as growth above the reader.
        const el = scrollRef.current;
        const prevHeight = el?.scrollHeight ?? 0;
        const prevTop = el?.scrollTop ?? 0;
        setMessages(sessionId, [...older, ...shown]);
        requestAnimationFrame(() => {
          const now = scrollRef.current;
          if (el && now) now.scrollTop = prevTop + (now.scrollHeight - prevHeight);
        });
      })
      .catch(() => { /* the next scroll up tries again */ })
      .finally(() => { loadingRef.current = false; });
  }, [sessionId, setMessages]);

  useEffect(() => {
    const el = scrollRef.current;
    if (el && followRef.current) el.scrollTop = el.scrollHeight;
  }, [messages, streamingText, isStreaming]);

  // A permission prompt this view can answer is a card; any other prompt
  // shows as text.
  const answerable = capabilities.answer ? permissionRequest : null;
  const prompt = readOnlyPromptText({
    permissionRequest: answerable ? null : permissionRequest,
    cursorQuestion, cursorPlan, askQuestion,
  });
  const title = session?.title || "Untitled session";

  // Escape interrupts the turn, as in a local session's view.
  const surfaceRef = useRef<HTMLDivElement>(null);
  const interrupt = useCallback(() => { void wsManager.abort(sessionId); }, [sessionId]);
  usePaneEscapeToStop(surfaceRef, paneIdx, isStreaming && capabilities.compose, interrupt);

  const live = isStreaming || (session ? isLiveState(session.state) : false);
  const [stopping, setStopping] = useState(false);
  const [stopError, setStopError] = useState<string | null>(null);
  const stop = () => {
    if (stopping) return;
    setStopping(true);
    setStopError(null);
    stopBackendSession(sessionId)
      .catch((err: unknown) => setStopError(err instanceof Error ? err.message : "Couldn't stop the session. Try again."))
      .finally(() => setStopping(false));
  };

  return (
    <PaneSessionProvider sessionId={sessionId}>
      <div ref={surfaceRef} data-chat-surface="" style={{
        flex: 1, display: "flex", flexDirection: "column", background: "var(--card)", overflow: "hidden",
        minWidth: 0, position: "relative",
        ["--chat-font-scale" as string]: String(transcriptFontScale ?? 1),
        fontSize: `calc(1em * ${transcriptFontScale ?? 1})`,
      }}>
        <div className="drag-region" style={{
          height: 44, flexShrink: 0, display: "flex", alignItems: "center", justifyContent: "space-between",
          padding: "0 16px", background: "var(--card)",
        }}>
          <div className="no-drag" style={{
            display: "flex", alignItems: "center", gap: 14, minWidth: 0,
            paddingLeft: !inAppBar && sidebarCollapsed ? 84 : 0,
          }}>
            {!inAppBar && sidebarCollapsed && (paneIdx === undefined || paneIdx === 0) && (
              <span style={{ display: "inline-flex" }}>
                <IBtn onClick={toggleSidebar} style={{ width: 22, height: 22, borderRadius: 5 }}>
                  <PanelLeft size={14} />
                </IBtn>
              </span>
            )}
            <span style={{ display: "inline-flex", alignItems: "center", gap: 8, minWidth: 0 }}>
              {session?.agent && <ProviderLogo tool={session.agent} size={14} />}
              <span style={{
                fontSize: 13, fontWeight: 600, color: "var(--c-high)", fontFamily: "var(--font-sans)",
                letterSpacing: "-0.02em", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis",
              }}>
                {title}
              </span>
            </span>
          </div>
          <div className="no-drag" style={{ display: "flex", alignItems: "center", gap: 6 }}>
            {capabilities.compose && live && (
              <button
                type="button"
                onClick={stop}
                disabled={stopping}
                style={{
                  height: 24, padding: "0 9px", borderRadius: 6,
                  border: "1px solid var(--c-brd)", background: "transparent",
                  color: "var(--c-med)", fontSize: 11.5, fontWeight: 500,
                  cursor: stopping ? "default" : "pointer", fontFamily: "inherit",
                  opacity: stopping ? 0.6 : 1,
                }}
              >
                {stopping ? "Stopping…" : "Stop session"}
              </button>
            )}
            {onClosePane && (
              <IBtn onClick={onClosePane} style={{ width: 26, height: 26 }}>
                <X size={14} />
              </IBtn>
            )}
          </div>
        </div>
        <div
          ref={scrollRef}
          data-chat-scroll="1"
          onScroll={(e) => {
            const el = e.currentTarget;
            followRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
            if (el.scrollTop < 200) loadOlder();
          }}
          style={{ flex: 1, overflowY: "auto", overflowX: "hidden", overscrollBehavior: "none", minHeight: 0 }}
        >
          <div style={{ maxWidth: 920, margin: "0 auto", width: "100%", padding: "24px 32px 8px" }}>
            <MessageList key={sessionId} messages={messages} latestUserMsgRef={latestUserMsgRef} />
            {isStreaming && (
              <StreamingMessage text={streamingText} thinking={streamingThinking} sessionId={sessionId} />
            )}
          </div>
        </div>
        <div style={{ maxWidth: 920, margin: "0 auto", width: "100%", padding: "8px 32px 16px", flexShrink: 0 }}>
          {linkLost && live && (
            <div role="status" style={{ marginBottom: 8, fontSize: 12, lineHeight: "16px", color: "var(--c-dim)" }}>
              Connection lost. The session keeps running; reconnecting…
            </div>
          )}
          {stopError && (
            <div role="status" style={{ marginBottom: 8, fontSize: 12, lineHeight: "16px", color: "var(--c-dim)" }}>
              {stopError}
            </div>
          )}
          {answerable && (
            // Keyed by prompt: another prompt gets a card of its own, so a
            // reason typed for one never goes with the next.
            <PermissionDialog
              key={answerable.id}
              request={answerable}
              paneIdx={paneIdx}
              askDenyReason
              onAllow={(id) => { void wsManager.sendPermissionResponse(sessionId, id, true, false); }}
              onAllowAlways={(id) => { void wsManager.sendPermissionResponse(sessionId, id, true, true); }}
              onDeny={(id, _tool, message) => { void wsManager.sendPermissionResponse(sessionId, id, false, false, message); }}
            />
          )}
          {prompt && (
            <div style={{
              marginBottom: 8, padding: "10px 12px", borderRadius: 10,
              border: "1px solid var(--c-brd)", background: "rgba(var(--fg-rgb),0.03)",
            }}>
              <div style={{ fontSize: 11, fontWeight: 500, color: "var(--c-dim)", marginBottom: 4 }}>
                Waiting for an answer
              </div>
              <div style={{
                fontSize: 12.5, lineHeight: "18px", color: "var(--c-med)", whiteSpace: "pre-wrap",
                wordBreak: "break-word", maxHeight: 160, overflowY: "auto",
              }}>
                {prompt}
              </div>
            </div>
          )}
          {capabilities.compose ? (
            <BackendComposer sessionId={sessionId} streaming={isStreaming} locked={answerable !== null} />
          ) : (
            <div style={{
              padding: "12px 14px", borderRadius: 12, border: "1px solid var(--c-brd)",
              fontSize: 13, color: "var(--c-dim)", background: "rgba(var(--fg-rgb),0.02)",
            }}>
              Read only
            </div>
          )}
        </div>
      </div>
    </PaneSessionProvider>
  );
}

/** The prompt a backend session waits on and this view can't answer, as
 *  plain text, or null. */
function readOnlyPromptText({ permissionRequest, cursorQuestion, cursorPlan, askQuestion }: {
  permissionRequest: import("@/stores/chat-store").PermissionRequest | null;
  cursorQuestion: import("@/stores/chat-store").CursorQuestion | null;
  cursorPlan: import("@/stores/chat-store").CursorPlan | null;
  askQuestion: import("@/stores/chat-store").AskQuestion | null;
}): string | null {
  if (permissionRequest) {
    const head = permissionRequest.tool_description || permissionRequest.tool_name;
    return permissionRequest.command ? `${head}\n${permissionRequest.command}` : head;
  }
  if (askQuestion) return askQuestion.questions.map((q) => q.question).join("\n");
  if (cursorQuestion) {
    return [cursorQuestion.title, ...cursorQuestion.questions.map((q) => q.prompt)].filter(Boolean).join("\n");
  }
  if (cursorPlan) return [cursorPlan.name, cursorPlan.overview, cursorPlan.plan].filter(Boolean).join("\n\n");
  return null;
}

function IBtn({ children, onClick, title, style }: { children: React.ReactNode; onClick?: () => void; title?: string; style?: React.CSSProperties }) {
  return (
    <button onClick={onClick} title={title} style={{
      width: 30, height: 30, borderRadius: 6,
      display: "flex", alignItems: "center", justifyContent: "center",
      background: "none", border: "none", outline: "none",
      color: "var(--c-dim)", cursor: "pointer",
      ...style,
    }}
      onMouseEnter={(e) => { e.currentTarget.style.background = "var(--c-brd)"; e.currentTarget.style.color = "var(--c-med)"; }}
      onMouseLeave={(e) => { e.currentTarget.style.background = "none"; e.currentTarget.style.color = "var(--c-dim)"; }}
    >{children}</button>
  );
}
