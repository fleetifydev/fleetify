import { useState, useRef, useCallback, useEffect, useMemo } from "react";
import {
  Square, ChevronDown, Check,
  FolderOpen, Mic, X, FileText,
  Plus, Loader2,
  Sparkles, Undo2, Wand2, MoreHorizontal,
  ArrowUp, SquareMousePointer, Clock3,
} from "lucide-react";
import { folderName, getPlatform } from "@/lib/utils";
import { UsageRows, UsageRing, useUsage } from "./composer-limits";
import { formatShortcut } from "@/lib/keyboard-shortcuts";
import { humanizeToolName, parseServerTool, serverToolAction } from "@/lib/tool-names";
import { useRemoteStore, useServerNames } from "@/stores/remote-store";
import { modeCap, serverOf } from "@/lib/remote-run";
import { searchProjectFiles, apiFetch, type FileSearchEntry, updateSession as apiUpdateSession, enhancePrompt } from "@/lib/api";
import { registerConfigPatch } from "@/lib/session-config-sync";
import { useDiscoveredModelsStore } from "@/stores/discovered-models-store";
import { effortLabel } from "@/lib/effort";
import { useUsageStore } from "@/stores/usage-store";
import { useBypassPermissions, modeAllowed } from "@/lib/bypass-permissions";
import { useFleetStore } from "@/stores/fleet-store";
import { FleetModeChip } from "./fleet-mode-chip";
import { wsManager } from "@/services/ws-manager";
import { FileMentionPopup } from "./file-mention-popup";
import { CHAT_STYLE_INFO } from "./chat-style-picker";
import { BranchStrip, computeBranchName } from "@/components/git/branch-strip";
import { useVoiceDictation, useVoiceReady } from "@/hooks/use-voice-dictation";
import { voice } from "@/lib/voice-api";
import { useAppStore, CHAT_STYLES } from "@/stores/app-store";
import { useChatStore, pushChatError } from "@/stores/chat-store";
import { useMCPStore } from "@/stores/mcp-store";
import { ProviderLogo } from "@/components/ui/provider-logo";
import { RoutingChip } from "@/components/settings/routers/routing-chip";
import { commandsForContext, type SlashCmdDef } from "@/lib/slash-commands";
import { useProvidersConfig } from "@/hooks/use-providers-config";
import { isOnScreen, claimEscape, cardShortcut, cardShortcutOwnedElsewhere } from "@/hooks/use-escape-to-stop";
import { paneOwnsInput } from "./pane-session-context";
import { type Effort as UMEffort } from "./unified-model-picker";
import { ConnectorLogo, connectorLook } from "@/lib/connector-logo";
import { RunPanel, Seg } from "./run-panel";
import { Presence, PresenceCard, followUpLine, type PresenceState } from "./presence";
import { liveVerb } from "./message/streaming-message";
import { shellCommandLine, fmtDuration } from "./message/tool-format";
import { modeLook, MODE_WORD } from "./mode-look";
import { buildPickerGroups, effortForDiscoveredModel, resolveDispatchTool, resolveModelChip, type PickerModel } from "@/lib/picker-groups";
import { trackModelSelected } from "@/lib/product-events";
import { permissionCapabilityFor, permissionModesFor, defaultPermissionMode, toolMatrixFor, parseToolOverrides, sandboxOptionsFor } from "@/lib/capabilities";
import { decideModeCommand } from "@/lib/permission-modes";
import { ToolMatrixEditor } from "./tool-matrix-editor";
import { PermissionDetail } from "./permission-detail";
import { SandboxControl } from "./sandbox-control";
import { ServersChip } from "@/components/remote/servers-chip";
import { PromptsPicker } from "./prompts-picker";
import { HelpDialog } from "./help-dialog";
import { listPrompts, resolvePromptArg } from "@/lib/prompts-api";
import { buildElementContextBlock, elementRefLabel, elementRefTitle, mergePromptIntoDraft, type ElementRef } from "@/lib/element-ref";
import { isTerminalLinked, PROVIDER_LOCKED, ENHANCE_UNAVAILABLE } from "@/lib/cli-sessions";
import { canAlwaysAllow } from "@/lib/always-allow";
import { useServerFeature } from "@/lib/features/server-features";
import { knownMentionAt, mentionNames } from "@/lib/mentions";
import { useChatInfo } from "@/lib/chat-info";

/* ─────────────────── source kinds (Fleet hub) ─────────────────── */

export const SOURCE_KINDS = [
  { tab: "local",     label: "Local folder" },
  { tab: "git",       label: "Clone from Git" },
  { tab: "remote",    label: "Remote SSH" },
  { tab: "container", label: "Docker container" },
] as const;

/* ─────────────────── constants ─────────────────── */

interface ModelOption { id: string; label: string; ctx: string }

/** Claude Code's default model when nothing else is known: the embedded
 *  catalog snapshot's `claude-code` default (offline-defaults.test.ts). */
export const CLAUDE_DEFAULT_MODEL: ModelOption = { id: "claude-opus-5-5", label: "Opus 5.5", ctx: "1M" };

// Kept in step with CLI_MODELS["claude-code"] in src/lib/picker-groups.ts.
const CLAUDE_MODELS: ModelOption[] = [
  { id: "claude-fable-5-2",          label: "Fable 5.2",           ctx: "1M"   },
  { id: "claude-fable-5-1",          label: "Fable 5.1",           ctx: "1M"   },
  { id: "claude-fable-5",            label: "Fable 5",             ctx: "1M"   },
  CLAUDE_DEFAULT_MODEL,
  { id: "claude-opus-5",             label: "Opus 5",              ctx: "200K" },
  { id: "claude-opus-5[1m]",         label: "Opus 5 (1M context)", ctx: "1M"   },
  { id: "claude-sonnet-5-5",         label: "Sonnet 5.5",          ctx: "1M"   },
  { id: "claude-sonnet-5",           label: "Sonnet 5",            ctx: "1M"   },
  { id: "claude-haiku-5-5",          label: "Haiku 5.5",           ctx: "1M"   },
  { id: "claude-haiku-4-5-20251001", label: "Haiku 4.5",           ctx: "200K" },
  // Older models, kept so their sessions keep their label.
  { id: "claude-opus-4-8",           label: "Opus 4.8",            ctx: "200K" },
  { id: "claude-sonnet-4-6",         label: "Sonnet 4.6",          ctx: "200K" },
];
// Codex (gpt-5.x) — keep parity with the New Agent dialog options.
const CODEX_MODELS: ModelOption[] = [
  { id: "gpt-5.2", label: "GPT-5.2", ctx: "200K" },
  { id: "gpt-5.4", label: "GPT-5.4", ctx: "200K" },
  { id: "gpt-5.5", label: "GPT-5.5", ctx: "200K" },
];
// The Antigravity CLI's real lineup is discovered live (ACP `session/new`);
// this is only the placeholder for "whatever agy is set up with".
const AGY_MODELS: ModelOption[] = [
  { id: "default", label: "Antigravity (configured model)", ctx: "1M" },
];
// Antigravity SDK exposes full per-(model × effort) selection because
// `LocalAgentConfig(model=...)` accepts the id at construction. List
// mirrors agy's `/model` TUI output verbatim.
const AGY_SDK_MODELS: ModelOption[] = [
  { id: "gemini-3.5-flash-medium",     label: "Gemini 3.5 Flash (Medium)",   ctx: "1M"   },
  { id: "gemini-3.5-flash-high",       label: "Gemini 3.5 Flash (High)",     ctx: "1M"   },
  { id: "gemini-3.1-pro-low",          label: "Gemini 3.1 Pro (Low)",        ctx: "1M"   },
  { id: "gemini-3.1-pro-high",         label: "Gemini 3.1 Pro (High)",       ctx: "1M"   },
  { id: "claude-sonnet-4-6-thinking",  label: "Claude Sonnet 4.6 (Thinking)", ctx: "200K" },
  { id: "claude-opus-4-6-thinking",    label: "Claude Opus 4.6 (Thinking)",   ctx: "200K" },
  { id: "gpt-oss-120b-medium",         label: "GPT-OSS 120B (Medium)",        ctx: "128K" },
];
const OPENAI_MODELS: ModelOption[] = [
  { id: "gpt-4o",      label: "GPT-4o",  ctx: "128K" },
  { id: "gpt-4o-mini", label: "4o mini", ctx: "128K" },
  { id: "o3",          label: "o3",      ctx: "200K" },
];

function modelsFor(tool: string | null | undefined): ModelOption[] {
  if (tool === "codex-cli")  return CODEX_MODELS;
  if (tool === "antigravity-cli")    return AGY_MODELS;
  if (tool === "antigravity-sdk") return AGY_SDK_MODELS;
  if (tool === "openai") return OPENAI_MODELS;
  return CLAUDE_MODELS;
}


type Effort = "low" | "medium" | "high" | "extra_high" | "max" | "ultra_code";
const EFFORTS: { id: Effort; label: string }[] = [
  { id: "low",        label: "Low"        },
  { id: "medium",     label: "Medium"     },
  { id: "high",       label: "High"       },
  { id: "extra_high", label: "Extra high" },
  { id: "max",        label: "Max"        },
  { id: "ultra_code", label: "Ultracode" },
];


// Built-in slash commands now come from the provider-aware registry in
// `@/lib/slash-commands`. The registry returns fleet-domain commands plus the
// session-domain commands native to the current provider (so a Gemini session
// sees `/compress` instead of `/compact`, etc.). Plugin-contributed commands
// are still merged in via `slashAll`; on `cmd` collisions plugins win.

function fmtModel(id: string | null | undefined, tool?: string | null): string {
  // Look up the label from the provider's model list first.
  const list = modelsFor(tool);
  const exact = list.find(m => m.id === id);
  if (exact) return exact.label;
  // For codex, fall back to the dialog default rather than the legacy GPT-4o.
  if (!id) {
    if (tool === "codex-cli") return "GPT-5.4";
    if (tool === "antigravity-cli") return "Auto";
    if (tool === "antigravity-sdk") return "Gemini 3.5 Flash (Medium)";
    return list[0]?.label ?? "Model";
  }
  // Fallback: best-effort label inference from the id substring.
  const m = id.toLowerCase();
  if (m.includes("fable"))   return "Fable 5";
  if (m.includes("opus"))    return "Opus";
  if (m.includes("sonnet"))  return "Sonnet 4.6";
  if (m.includes("haiku"))   return "Haiku 4.5";
  if (m.includes("3.1-pro")) return "3.1 Pro";
  if (m.includes("3-flash")) return "3 Flash";
  if (m.includes("3.1-flash-lite")) return "3.1 Lite";
  if (m.startsWith("gpt-5.")) return `GPT-${id.slice(4)}`;  // gpt-5.2 → GPT-5.2
  return id;
}

/* ─────────────────── tiny components ─────────────────── */



/** Toolbar icon button: 30×30, ghosted at rest, a soft fill on hover
 *  (.cz-icon in globals.css). */
/** How a message goes out: its element chips, and whether the box is left as it is. */
type SendOpts = { refs?: ElementRef[]; keepDraft?: boolean };

function ToolBtn({ children, title, onClick, disabled, active }: {
  children: React.ReactNode; title?: string; onClick?: () => void; disabled?: boolean;
  /** Its menu is open. */
  active?: boolean;
}) {
  const btn = (
    <button onClick={disabled ? undefined : onClick} title={title} disabled={disabled}
      aria-label={title}
      onMouseDown={e => e.preventDefault()}
      className={`cz-icon${active ? " is-open" : ""}`}
    >{children}</button>
  );
  // A disabled <button> takes no mouse events, so its own `title` tooltip
  // never shows — precisely when the user most needs to be told why the
  // control is dead. Park the title on a wrapper that still hit-tests.
  if (!disabled) return btn;
  return (
    <span title={title} style={{
      display: "inline-flex", flexShrink: 0, cursor: "not-allowed",
    }}>{btn}</span>
  );
}

/** Mic button with a device picker. The user wanted the mic icon
 *  to open a small menu listing the system's input devices so they
 *  can choose which mic the dictation flow will use, rather than
 *  the icon being a no-op affordance. We persist the selected
 *  deviceId in localStorage so it sticks across sessions. */
/** The composer's one main button. It does what the moment needs: with an
 *  empty box it is the mic (click to dictate, again to stop and insert, the
 *  caret picks the input device); with something written it sends; while the
 *  agent works it stops the turn, or queues what is written. */
type PrimaryMode = "send" | "queue" | "stop" | "empty";
function PrimaryButton({ onTranscript, mode, onSubmit, disabled }: {
  onTranscript: (text: string) => void;
  mode: PrimaryMode;
  onSubmit: () => void;
  /** Nothing can go now (the composer is locked or disabled). */
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [devices, setDevices] = useState<{ id: string; name: string; is_default?: boolean }[]>([]);
  const [selected, setSelected] = useState<string | null>(() => {
    try { return localStorage.getItem("fleet.mic.deviceId"); } catch { return null; }
  });
  const wrapRef = useRef<HTMLDivElement>(null);
  // Mic icon = record toggle (start → stop & transcribe → insert at caret);
  // the chevron still opens the device picker below.
  const dict = useVoiceDictation(onTranscript);
  // On-device engine with no Whisper model on disk → the mic can only ever
  // error, so it goes inert and says why on hover. Stays live while Settings
  // is open on top of us, so a finished download re-enables it in place.
  const voiceReady = useVoiceReady();

  // Lazy-load device list from Rust (cpal) — no getUserMedia needed.
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    voice.listDevices().then((r) => {
      if (cancelled) return;
      const list = r.devices ?? [];
      setDevices(list);
      // A pinned mic that no longer exists (unplugged, or a pin left from
      // another machine) is dropped, so the menu shows System Default as
      // what recording really uses. Rust falls back to the default too.
      setSelected((cur) => {
        if (cur === null || list.length === 0 || list.some((d) => d.id === cur)) return cur;
        try { localStorage.removeItem("fleet.mic.deviceId"); } catch { /* ignore */ }
        return null;
      });
    }).catch(() => { if (!cancelled) setDevices([]); });
    return () => { cancelled = true; };
  }, [open]);
  const defaultDevice = devices.find((d) => d.is_default);

  // The mic while the box is empty (and dictation works), and for as long as
  // a dictation runs; otherwise Send / Queue / Stop.
  const micMode = dict.recording || dict.busy || (mode === "empty" && voiceReady.ready && !disabled);
  const state = dict.recording ? "listen" : dict.busy ? "busy" : micMode ? "mic"
    : mode === "stop" ? "stop" : mode === "send" || mode === "queue" ? "ready" : "idle";
  const label = state === "listen" ? "Stop dictating" : state === "busy" ? "Transcribing" : state === "mic" ? "Dictate"
    : mode === "queue" ? "Queue" : mode === "stop" ? "Stop" : "Send";
  const title = state === "listen" ? "Stop and insert what you said"
    : state === "busy" ? "Transcribing…"
    : state === "mic" ? (dict.error ?? "Dictate: click to start, again to insert")
    : mode === "queue" ? "Queue (Enter): sends when this turn ends"
    : mode === "stop" ? "Stop (Esc)"
    : mode === "send" ? "Send (Enter)"
    : "Send (Enter)";

  // Outside-click closes the popover.
  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  // `id === null` means "System Default" — clear the pin so the renderer
  // sends a null deviceId and Rust (cpal) resolves the OS default at record
  // time. A specific id pins that device across sessions.
  const pick = (id: string | null) => {
    setSelected(id);
    try {
      if (id === null) localStorage.removeItem("fleet.mic.deviceId");
      else localStorage.setItem("fleet.mic.deviceId", id);
    } catch { /* ignore */ }
    setOpen(false);
  };

  return (
    // The mic and its device caret, one split button; the caret shows on
    // hover (.cz-mic in globals.css).
    <div ref={wrapRef} className={`cz-mic cz-prim${micMode ? " is-mic" : ""}${open ? " is-open" : ""}`}>
      <button
        type="button"
        onClick={micMode ? (dict.busy ? undefined : dict.toggle) : onSubmit}
        onMouseDown={e => e.preventDefault()}
        disabled={state === "idle"}
        title={title}
        aria-label={label}
        className="ci-send"
        data-state={state}
      >
        {state === "busy" ? <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
          : state === "listen" ? <span className="cz-wave" aria-hidden><i /><i /><i /><i /></span>
          : state === "mic" ? <Mic size={16} strokeWidth={1.9} />
          : state === "stop" ? <Square size={10} strokeWidth={0} style={{ fill: "currentColor" }} />
          : mode === "queue" ? <Clock3 size={15} strokeWidth={2.2} />
          : <ArrowUp size={15} strokeWidth={2.4} />}
      </button>
      {micMode && !dict.recording && <button
        onClick={() => setOpen(o => !o)}
        onMouseDown={e => e.preventDefault()}
        title="Choose input device"
        aria-label="Choose input device"
        className={`cz-mic-caret${open ? " is-open" : ""}`}
      >
        <ChevronDown size={9} strokeWidth={2.25} style={{
          transform: open ? "rotate(180deg)" : "none",
          transition: "transform 0.15s",
        }} />
      </button>}
      {open && (
        <div className="fz-menu" style={{
          position: "absolute", bottom: "calc(100% + 6px)", right: 0,
          minWidth: 220, maxWidth: 280,
          background: "var(--popover, #161616)",
          border: "1px solid var(--c-brd, rgba(255,255,255,0.08))",
          borderRadius: 8,
          padding: 4,
          boxShadow: "0 -8px 28px rgba(0,0,0,0.42)",
          zIndex: 60,
          fontFamily: "var(--font-sans)",
          animation: "fleet-popover-up 0.14s ease-out both",
        }}>
          <div className="fz-head" style={{
            padding: "4px 8px 6px",
            fontSize: 9.5, fontWeight: 600,
            letterSpacing: 0.6, textTransform: "uppercase",
            color: "var(--c-dim)",
          }}>Input device</div>
          {/* System Default — always first. Active on a fresh install (no
              pinned deviceId → selected === null), so the menu reflects that
              recording follows the OS's chosen mic until the user pins one. */}
          <button
            className={`fz-item${selected === null ? " is-current" : ""}`}
            onClick={() => pick(null)}
            onMouseDown={e => e.preventDefault()}
            style={{
              width: "100%", textAlign: "left",
              display: "flex", alignItems: "center", gap: 7,
              padding: "5px 8px",
              background: "transparent", border: "none", outline: "none",
              color: "var(--c-fg)",
              cursor: "pointer", borderRadius: 5,
              fontFamily: "inherit",
            }}
            onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf)"; }}
            onMouseLeave={e => { e.currentTarget.style.background = "transparent"; }}
          >
            {selected === null
              ? <Check size={11} strokeWidth={2.5} style={{ color: "var(--c-fg)", flexShrink: 0 }} />
              : <span style={{ width: 11, flexShrink: 0 }} />
            }
            <span style={{
              flex: 1, minWidth: 0, fontSize: 11.5,
              overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
            }}>
              System Default
              {defaultDevice && (
                <span style={{ color: "var(--c-dim)" }}> · {defaultDevice.name}</span>
              )}
            </span>
          </button>
          {devices.length === 0 && (
            <div style={{ padding: "8px 10px", fontSize: 11.5, color: "var(--c-dim)" }}>
              No input devices found.
            </div>
          )}
          {devices.map(d => {
            const active = selected === d.id;
            return (
              <button
                key={d.id}
                className={`fz-item${active ? " is-current" : ""}`}
                onClick={() => pick(d.id)}
                onMouseDown={e => e.preventDefault()}
                style={{
                  width: "100%", textAlign: "left",
                  display: "flex", alignItems: "center", gap: 7,
                  padding: "5px 8px",
                  background: "transparent", border: "none", outline: "none",
                  color: "var(--c-fg)",
                  cursor: "pointer", borderRadius: 5,
                  fontFamily: "inherit",
                }}
                onMouseEnter={e => { e.currentTarget.style.background = "var(--c-srf)"; }}
                onMouseLeave={e => { e.currentTarget.style.background = "transparent"; }}
              >
                {active
                  ? <Check size={11} strokeWidth={2.5} style={{ color: "var(--c-fg)", flexShrink: 0 }} />
                  : <span style={{ width: 11, flexShrink: 0 }} />
                }
                <span style={{
                  flex: 1, fontSize: 11.5,
                  overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
                }}>{d.name}</span>
              </button>
            );
          })}
        </div>
      )}
      {/* The dictation error, shown where the user is looking instead of only
          in the mic's hover title. Clears itself after a few seconds; a click
          dismisses it now. */}
      {dict.error && !open && (
        <div
          role="alert"
          onClick={dict.clearError}
          title="Dismiss"
          style={{
            position: "absolute", bottom: "calc(100% + 6px)", left: 0,
            width: 280,
            padding: "7px 10px",
            background: "var(--popover, #161616)",
            border: "1px solid rgba(250,204,21,0.35)",
            borderRadius: 8,
            boxShadow: "0 -8px 28px rgba(0,0,0,0.42)",
            zIndex: 60,
            fontFamily: "var(--font-sans)",
            fontSize: 11.5, lineHeight: 1.45,
            color: "var(--c-fg)",
            cursor: "pointer",
            animation: "fleet-popover-up 0.14s ease-out both",
          }}
        >
          {dict.error}
        </div>
      )}
    </div>
  );
}

/** Transcript view button + popover — sits in the chat-input
 *  toolbar to the LEFT of the Mic button. Mirrors Claude Code's
 *  reference popover (the user wanted SAME feature):
 *
 *    ┌──────────────────────────────────┐
 *    │  Transcript view         [^] [○] │
 *    │  Normal                          │
 *    │  Thinking                        │
 *    │  Verbose                       ✓ │
 *    │  Summary                         │
 *    │  ─────────────────               │
 *    │  [Aa]   [Aa]   [Aa]              │
 *    └──────────────────────────────────┘
 *
 *  Mode + font scale persist via app-store actions which write to
 *  localStorage. Application of the modes lives in the message
 *  renderer (filters thinking / tool blocks etc.); font scale
 *  applies via a CSS variable on the chat surface.
 */

/** "More" popover that collapses two secondary input affordances — Enhance
 *  prompt (⌘I) and Transcript view (Normal / Thinking / Verbose / Summary) —
 *  behind a single horizontal-dots button. Keeps the footer row scannable:
 *  the frequent actions (Attach, Mic) stay visible, the rest tucks away.
 *  Enhance still has its full lifecycle inside the menu row: dim/disabled
 *  when there's no prompt to enhance, vibrant + "Enhancing…" while in flight. */
function MoreActionsMenu({
  onEnhance, enhancing, canEnhance, enhanceLock, showEnhance = true,
}: {
  onEnhance: () => void;
  enhancing: boolean;
  canEnhance: boolean;
  /** Why the session has no Enhance at all, when it has none: the row is
   *  off and says so. */
  enhanceLock?: string;
  /** False when the backend has no prompt enhancer: the row isn't shown. */
  showEnhance?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);
  // MCP servers that need you (failed, or waiting for a sign-in): a dot on
  // the button, and a row each at the top of the menu that opens their page.
  const mcpServers = useMCPStore((s) => s.servers);
  // Nothing else may have loaded them yet on a cold start into a chat.
  useEffect(() => { void useMCPStore.getState().fetchAll().catch(() => {}); }, []);
  const mcpIssues = mcpServers.filter((x) => x.status?.status === "failed" || x.status?.status === "auth_needed");
  const view  = useAppStore(s => s.transcriptView);
  const setView = useAppStore(s => s.setTranscriptView);
  const chatStyle = useAppStore(s => s.chatStyle);
  const setChatStyle = useAppStore(s => s.setChatStyle);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // Claim the key so closing the menu does nothing else: no stop, no
      // back to Fleet, no permission deny. This document listener runs
      // before those window ones.
      claimEscape(e);
      setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDoc);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const modes = [
    { id: "normal",   label: "Normal" },
    { id: "thinking", label: "Thinking" },
    { id: "verbose",  label: "Verbose" },
    { id: "summary",  label: "Summary" },
  ] as const;

  // Enhance prompt — keeps its disabled state + ⌘I shortcut.
  const enhanceRow = (
    <button
      className="fz-item"
      onClick={() => { onEnhance(); setOpen(false); }}
      onMouseDown={e => e.preventDefault()}
      disabled={enhanceLock !== undefined || (!canEnhance && !enhancing)}
      style={{
        display: "flex", alignItems: "center", justifyContent: "space-between",
        gap: 8, width: "100%", padding: "4px 8px",
        background: "transparent", border: "none", outline: "none",
        cursor: canEnhance ? "pointer" : "default",
        color: enhancing ? "rgba(96,165,250,0.95)" : canEnhance ? "var(--c-med)" : "var(--c-dim)",
        borderRadius: 4,
        textAlign: "left", fontFamily: "inherit",
        // Locked: hand hit-testing to the wrapper below so the tooltip works.
        pointerEvents: enhanceLock !== undefined ? "none" : undefined,
      }}
      onMouseEnter={e => { if (canEnhance) (e.currentTarget as HTMLButtonElement).style.background = "rgba(var(--fg-rgb),0.04)"; }}
      onMouseLeave={e => { (e.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
    >
      <span style={{ display: "inline-flex", alignItems: "center", gap: 8, fontSize: 12, fontWeight: 500 }}>
        <Wand2 size={12} strokeWidth={1.75} />
        {enhancing ? "Enhancing…" : "Enhance prompt"}
      </span>
      <span style={{ fontSize: 10, fontFamily: "var(--font-mono)", color: "var(--c-dim)" }}>{formatShortcut(["Mod", "I"])}</span>
    </button>
  );

  return (
    <div ref={wrapRef} style={{ position: "relative", flexShrink: 0 }}>
      <ToolBtn title="More actions" onClick={() => setOpen(o => !o)} active={open}>
        <MoreHorizontal size={17} strokeWidth={1.75} />
        {mcpIssues.length > 0 && <span className={`cz-mcp__dot${mcpIssues.some((x) => x.status?.status === "failed") ? " is-high" : ""}`} />}
      </ToolBtn>
      {open && (
        <div className="fz-menu" style={{
          position: "absolute", bottom: "calc(100% + 6px)", right: 0,
          minWidth: 194,
          background: "var(--popover, #161616)",
          border: "1px solid var(--c-brd)",
          borderRadius: 7,
          padding: 3,
          boxShadow: "0 -8px 28px rgba(0,0,0,0.42)",
          zIndex: 60,
          fontFamily: "var(--font-sans)",
          animation: "fleet-popover-up 0.14s ease-out both",
        }}>
          {/* A disabled <button> takes no mouse events, so its own `title`
              tooltip never shows (as in ToolBtn): the reason a session has
              no Enhance sits on a wrapper that still hit-tests. */}
          {mcpIssues.map((x) => {
            // The server by its brand when it has one ("GitHub", not "github").
            const look = connectorLook(x.name, x.config);
            const known = "brand" in look ? look.brand.title : look.title !== x.name ? look.title : null;
            const label = known ?? x.name;
            const failed = x.status?.status === "failed";
            return (
              <button
                key={x.name}
                onClick={() => { setOpen(false); window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "Tools & MCPs" } })); }}
                onMouseDown={e => e.preventDefault()}
                className="cz-menu-issue"
                title={known && known.toLowerCase() !== x.name.toLowerCase() ? `${x.name} (${known})` : x.name}
              >
                <span className="cz-menu-issue__mark">
                  <ConnectorLogo name={x.name} config={x.config} size={14} />
                  <span className={`cz-menu-issue__dot${failed ? " is-high" : ""}`} />
                </span>
                <span className="cz-menu-issue__text">{failed ? `${label} isn't connected` : `${label} needs sign-in`}</span>
                <span className="cz-menu-issue__act">{failed ? "Fix" : "Sign in"}</span>
              </button>
            );
          })}
          {mcpIssues.length > 0 && <div className="fz-sep" style={{ height: 1, background: "var(--c-brd)", margin: "3px 8px" }} />}
          {showEnhance && (enhanceLock !== undefined ? (
            <span title={enhanceLock} style={{ display: "block", cursor: "not-allowed" }}>{enhanceRow}</span>
          ) : enhanceRow)}

          {/* How the chat reads: the transcript view and the chat style, each
              one compact segment instead of a list. */}
          <div className="fz-segrow">
            <div className="fz-segrow__label">Transcript view</div>
            <Seg label="Transcript view" value={view}
              options={modes.map((m) => ({ id: m.id, label: m.label }))}
              onPick={(id) => setView(id)} />
          </div>
          <div className="fz-segrow">
            <div className="fz-segrow__label">Chat style</div>
            <Seg label="Chat style" value={chatStyle}
              options={CHAT_STYLES.map((id) => ({ id, label: CHAT_STYLE_INFO[id].label }))}
              onPick={(id) => setChatStyle(id)} />
          </div>
        </div>
      )}
    </div>
  );
}

const attachItemStyle: React.CSSProperties = {
  display: "block", width: "100%", textAlign: "left",
  padding: "5px 9px", borderRadius: 4,
  background: "transparent", border: "none", outline: "none",
  color: "var(--c-med)", fontSize: 12.5, fontFamily: "inherit", cursor: "pointer",
};

/** The `+` button. Always offers "Attach file" (the prior sole behavior).
 *  On the Fleet hub (controlCenter) it also lists the 4 source kinds —
 *  the entry points the deleted welcome-card grid used to host. Each
 *  source entry calls onNewSource(tab); the toolbar already listens for
 *  the resulting `fleet:open-source-tab` event. */
function AttachMenu({
  onAttachFile, onNewSource, showSources, onMention, onCommand,
}: {
  onAttachFile: () => void;
  onNewSource?: (tab: "local" | "git" | "remote" | "container") => void;
  showSources: boolean;
  /** Types an @ at the caret: the file picker opens. */
  onMention?: () => void;
  /** Starts a / command: the command list opens. */
  onCommand?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  const sources = showSources && !!onNewSource;
  // Nothing but a file to offer → a plain Attach button.
  if (!sources && !onMention && !onCommand) {
    return (
      <ToolBtn title="Attach file (or drag & drop)" onClick={onAttachFile}>
        <Plus size={17} strokeWidth={1.75} />
      </ToolBtn>
    );
  }

  return (
    <div ref={wrapRef} style={{ position: "relative", flexShrink: 0 }}>
      <ToolBtn title={sources ? "Attach or start from a source" : "Attach, mention a file, run a command"} onClick={() => setOpen((v) => !v)} active={open}>
        <Plus size={17} strokeWidth={1.75} />
      </ToolBtn>
      {open && (
        <div className="fz-menu" style={{
          position: "absolute", bottom: "calc(100% + 6px)", left: 0,
          minWidth: 194,
          background: "var(--popover, #161616)",
          border: "1px solid var(--c-brd, rgba(255,255,255,0.08))",
          borderRadius: 7, padding: 3,
          boxShadow: "0 -8px 28px rgba(0,0,0,0.42)", zIndex: 60,
          fontFamily: "var(--font-sans)",
          animation: "fleet-popover-up 0.14s ease-out both",
        }}>
          <button
            onClick={() => { onAttachFile(); setOpen(false); }}
            onMouseDown={(e) => e.preventDefault()}
            className="fz-item"
            style={attachItemStyle}
            onMouseEnter={(e) => { (e.currentTarget as HTMLButtonElement).style.background = "rgba(var(--fg-rgb),0.06)"; }}
            onMouseLeave={(e) => { (e.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
          >Attach a file or image…</button>
          {onMention && (
            <button
              onClick={() => { onMention(); setOpen(false); }}
              onMouseDown={(e) => e.preventDefault()}
              className="fz-item fz-item--split"
              style={{ ...attachItemStyle, display: "flex", justifyContent: "space-between" }}
              onMouseEnter={(e) => { (e.currentTarget as HTMLButtonElement).style.background = "rgba(var(--fg-rgb),0.06)"; }}
              onMouseLeave={(e) => { (e.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
            >Mention a file<span style={{ color: "var(--c-dim)" }}>@</span></button>
          )}
          {onCommand && (
            <button
              onClick={() => { onCommand(); setOpen(false); }}
              onMouseDown={(e) => e.preventDefault()}
              className="fz-item fz-item--split"
              style={{ ...attachItemStyle, display: "flex", justifyContent: "space-between" }}
              onMouseEnter={(e) => { (e.currentTarget as HTMLButtonElement).style.background = "rgba(var(--fg-rgb),0.06)"; }}
              onMouseLeave={(e) => { (e.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
            >Run a command<span style={{ color: "var(--c-dim)" }}>/</span></button>
          )}
          {sources && <div className="fz-sep" style={{ height: 1, background: "var(--c-brd)", margin: "3px 8px" }} />}
          {sources && onNewSource && SOURCE_KINDS.map((s) => (
            <button
              key={s.tab}
              onClick={() => { onNewSource(s.tab); setOpen(false); }}
              onMouseDown={(e) => e.preventDefault()}
              className="fz-item"
              style={attachItemStyle}
              onMouseEnter={(e) => { (e.currentTarget as HTMLButtonElement).style.background = "rgba(var(--fg-rgb),0.06)"; }}
              onMouseLeave={(e) => { (e.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
            >{s.label}</button>
          ))}
        </div>
      )}
    </div>
  );
}

/** Permission-mode picker — clickable label that opens a dropdown
 *  mirroring Claude Code's mode menu (Ask / Accept / Plan / Auto /
 *  Bypass). The label colour shifts with the active mode so the
 *  toolbar reads as a status flag at a glance:
 *    • Ask         — neutral
 *    • Accept      — neutral (less loud than the unsafe modes)
 *    • Plan        — blue (read-only, exploration tone)
 *    • Auto        — yellow (auto-accept everything; warning tone)
 *    • Bypass      — yellow (no confirmation; warning tone)
 */
/* ─────────────────── types ─────────────────── */

export interface Attachment {
  id: string; name: string; mimeType: string; data: string; preview?: string;
}

export interface AgentMention {
  id: string;
  name: string;
  status: string;
  project_path?: string;
  /** "agent" = a session, "folder" = a project directory */
  kind?: "agent" | "folder";
}

// fleetModeMeta is now exported from ./fleet-mode-meta (shared with FleetModeChip)

interface ChatInputProps {
  onSend: (msg: string, attachments?: Attachment[]) => void;
  /** A place at the top of the composer box, for a strip that belongs to it (Fleet: who the message goes to). */
  headSlot?: (el: HTMLDivElement | null) => void;
  /** The message goes to another agent (named in the head strip): this composer's own model and Fleet mode do not apply, so they hide. */
  hideModel?: boolean;
  onStop?: () => void;
  onModelChange?: (modelId: string) => void;
  onEffortChange?: (effort: Effort) => void;
  disabled?: boolean;
  streaming?: boolean;
  /** Fully locks typing & send — used while a permission prompt is waiting. */
  locked?: boolean;
  placeholder?: string;
  model?: string | null;
  effort?: Effort;
  /** 0–1 fraction of context window consumed */
  contextPercent?: number;
  /** Raw token usage for the latest assistant turn — drives the
   *  ContextArc popover so it can show "262.9k / 1.0M" alongside
   *  the percent. When absent we just hide the numeric breakdown
   *  and keep the percent. */
  contextUsedTokens?: number;
  /** Model's max context window (e.g. 200_000, 1_000_000). Used
   *  in the popover label as the divisor next to "/". Caller
   *  picks this off the model id. */
  contextMaxTokens?: number;
  /** Aggregate session usage so the popover can render the
   *  per-session breakdown (input / output / cache / turns / cost
   *  / duration) below the context-window bar. The shape mirrors
   *  what chat-view computes from the in-store messages array. */
  sessionUsage?: {
    inputTotal: number;
    outputTotal: number;
    cacheReadTotal: number;
    cacheWriteTotal: number;
    turns: number;
    /** USD cost — pulled from Session.budget_used. */
    costUsd?: number;
    /** ISO timestamp the session was created at — drives the
     *  "Active 2m 14s" duration row. */
    startedAt?: string;
  };
  projectPath?: string | null;
  /** Path of the per-session git worktree (under
   *  <project>/.fleetify-worktrees/<sid>/). When non-null we point
   *  BranchStrip's git-context probe at the WORKTREE rather than
   *  the source repo, so the strip shows the agent's actual feature
   *  branch (fleet/<slug>-<id>) instead of the source repo's HEAD. */
  worktreePath?: string | null;
  branch?: string | null;
  /** Provider/tool of the current agent ("claude-code" | "codex-cli" | ...). Drives the model dropdown. */
  tool?: string | null;
  /** Session ID — used to scope plugin slash commands. Optional (no plugin commands when absent). */
  sessionId?: string | null;
  /** The split-view pane this composer is in; undefined in the single view.
   *  Its permission shortcuts, and the broadcast `fleet:focus-input` /
   *  `fleet:add-element-ref` events, act only in the pane that owns input
   *  (`paneOwnsInput`). */
  paneIdx?: number;
  /** Fleet auto mode toggle — when provided, shows the Auto button in the toolbar */
  autoMode?: boolean;
  onToggleAutoMode?: () => void;
  /** When provided, @ shows an agent picker instead of file search */
  agentMentions?: AgentMention[];
  /** Optional content rendered ABOVE the BranchStrip and input box.
   *  Used by chat-view to attach the permission card to the input
   *  cluster instead of floating it as a separate element above. */
  slotAbove?: React.ReactNode;
  /** Active interactive question (AskUserQuestion). When set, the composer
   *  GROWS to render the options inline above the textarea — the box itself
   *  becomes the answer surface (pick an option, or type a custom answer and
   *  Send). Cleared by the parent once answered → the box shrinks back. */
  askQuestion?: import("@/stores/chat-store").AskQuestion | null;
  onAnswerQuestion?: (id: string, answers: Array<{ header?: string; question: string; selected: string[] }>) => void;
  onSkipQuestion?: (id: string) => void;
  /** Active permission request (Bash / Edit / Read / … tool gate). When
   *  set, the composer GROWS to host the permission card inline above the
   *  textarea — same animated open/close as AskUserQuestion, so the box
   *  itself becomes the approval surface. Cleared by the parent once the
   *  user allows/denies → the box shrinks back. */
  permissionRequest?: import("@/stores/chat-store").PermissionRequest | null;
  onPermissionAllow?: (id: string, toolName: string) => void;
  onPermissionAllowAlways?: (id: string, toolName: string) => void;
  onPermissionDeny?: (id: string, toolName: string) => void;
  /** True on the Fleet / staff / control-center chat. Suppresses the
   *  BranchStrip — PR/branch context doesn't apply to the orchestrator
   *  conversation, only to agent sessions bound to a worktree. */
  controlCenter?: boolean;
  /** Session permission mode ("default" | "acceptEdits" | "bypassPermissions" | "plan").
   *  Drives the Permissions chip in the SessionSetupStrip. */
  permissionMode?: string;
  /** Session sandbox value (provider-specific string or null). Passed
   *  as a prop so draft/Local sessions show and can edit their own value. */
  sandbox?: string | null;
  /** Session tool_overrides JSON string or null. Passed as a prop so
   *  draft/Local sessions show and can edit their own overrides. */
  toolOverridesRaw?: string | null;
  /** Hide the BranchStrip (base ← branch / +X-Y / Create PR). Set
   *  while the SessionToolbar is rendered, so the user sees the
   *  setup chip row INSTEAD of git/PR state during pre-deploy. */
  hideBranchStrip?: boolean;
  /** Session title — fed to BranchStrip's auto-PR effect so the
   *  draft PR opens with a real human title instead of just the
   *  branch slug. */
  sessionTitle?: string | null;
  /** Fleet hub only: start a new agent pointed at a source kind. Wired to
   *  the `+` menu's Local/Git/Remote/Container entries. */
  onNewSource?: (tab: "local" | "git" | "remote" | "container") => void;
}

/** Builds innerHTML for the @mention highlight mirror.
 *  Mirror sits BEHIND the textarea (lower z-index). Marks provide background only —
 *  their text is transparent so the textarea's own text renders on top without doubling.
 *
 *  A token only gets the chip background if it's a recognized mention —
 *  either a name the user picked from the popover (tracked in
 *  `validated`) or a currently-known agent name. This stops nonsense
 *  like `@gochecker'asdadsads` from rendering as a styled chip when
 *  the popover itself is reporting "No matches".
 *
 *  A name may hold spaces ("@Weekly changelog"): the known names are tried
 *  first, the longest first (`knownMentionAt`). Otherwise the token is one
 *  word, and trailing punctuation (`.`, `,`, `!`, `?`, `:`, `;`) is
 *  stripped before lookup so `@alice.` matches `alice` — a comma/period
 *  after a mention is part of the surrounding prose, not the token. */
function buildMentionHtml(text: string, valid: Set<string>): string {
  const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const names = mentionNames(valid);
  let html = "";
  let from = 0;
  for (let at = text.indexOf("@"); at >= 0; at = text.indexOf("@", at + 1)) {
    if (at < from || (at > 0 && !/\s/.test(text.charAt(at - 1)))) continue;
    let end = at + 1 + knownMentionAt(text, at, names);
    if (end === at + 1) {
      const tag = /\S+/y;
      tag.lastIndex = at + 1;
      const word = tag.exec(text)?.[0] ?? "";
      const inner = word.replace(/[.,!?:;]+$/, "");
      if (!inner || !valid.has(inner)) continue;
      end = at + 1 + word.length;
    }
    html += escape(text.slice(from, at))
      + `<mark style="background:rgba(96,165,250,0.18);color:transparent;border-radius:3px;padding:0 2px;">${escape(text.slice(at, end))}</mark>`;
    from = end;
  }
  return html + escape(text.slice(from));
}



/* ─────────────────── ModelChip ─────────────────── */

export function ModelChip({
  modelLabel, effort, tool, open, onToggle, effortText, title, onEffortStep, mode, modeLabel, usage,
}: {
  /** The permission mode, shown as its icon ahead of the model (one chip for how a message runs). */
  mode?: string;
  modeLabel?: string;
  /** The tightest usage limit, shown as a small ring at the chip's end. */
  usage?: { peak: number; limited: boolean; known: boolean };
  /** Scrolling over the chip steps the effort: +1 up, -1 down. */
  onEffortStep?: (dir: 1 | -1) => void;
  modelLabel: string; effort: Effort; tool: string;
  open: boolean; onToggle: () => void;
  /** Shown instead of the effort's label (Auto: the effort the turn really ran with). */
  effortText?: string;
  title?: string;
}) {
  return (
    <button
      data-model-trigger="1"
      title={title ?? (mode ? `${modeLabel ?? ""}${modeLabel ? " · " : ""}model, effort and usage. Shift+Tab switches the mode, scrolling the effort` : onEffortStep ? "Scroll to change the effort" : undefined)}
      onWheel={onEffortStep ? (e) => {
        // A trackpad sends many small deltas: step once per notch's worth.
        const el = e.currentTarget as HTMLButtonElement & { _acc?: number };
        el._acc = (el._acc ?? 0) + e.deltaY;
        if (Math.abs(el._acc) < 40) return;
        onEffortStep(el._acc < 0 ? 1 : -1);
        el._acc = 0;
      } : undefined}
      onClick={onToggle}
      onMouseDown={e => e.preventDefault()}
      className={`cz-pill cz-model${open ? " is-open" : ""}`}
    >
      {mode && (() => { const L = modeLook(mode); return <span className={`cz-model__mode tone-${L.tone}`} aria-label={modeLabel}><L.Icon size={13} strokeWidth={2} /></span>; })()}
      <ProviderLogo tool={tool} size={14} />
      <span className="cz-model__label">
        <span className="cz-model__name">{modelLabel}</span>
        <span
          className={`cz-model__effort${effort === "ultra_code" ? " effort-ultra" : ""}`}
        >{effortText ?? effortLabel(effort)}</span>
      </span>
      {usage?.known && <span className="cz-model__ring"><UsageRing peak={usage.peak} limited={usage.limited} size={13} /></span>}
      <ChevronDown className="cz-caret" size={11} strokeWidth={2} />
    </button>
  );
}

/** Whether this composer takes a broadcast composer event (`fleet:focus-input`,
 *  `fleet:add-element-ref`). Every mounted composer hears it, one per pane in
 *  a split view, but only one may act. An event that names a session goes to
 *  that session's composer. One that names none goes to the pane that owns
 *  input: the focused pane, or the single view's composer. A named event
 *  whose session has no mounted composer is dropped; it never falls back to
 *  the focused pane, which is a different chat. */
function takesComposerEvent(target: unknown, sessionId: string | null | undefined, paneIdx: number | undefined): boolean {
  if (typeof target === "string") return target === sessionId;
  return paneOwnsInput(paneIdx, useAppStore.getState().focusedPaneIdx);
}

/* ─────────────────── main component ─────────────────── */

export function ChatInput({
  onSend, onStop, onModelChange, onEffortChange,
  disabled, streaming, locked,
  placeholder, model,
  effort: effortProp,
  contextPercent = 0,
  contextUsedTokens,
  contextMaxTokens,
  sessionUsage: _sessionUsage,
  projectPath, worktreePath, tool, sessionId, paneIdx,
  autoMode: _autoMode, onToggleAutoMode: _onToggleAutoMode,
  agentMentions,
  slotAbove,
  askQuestion,
  onAnswerQuestion,
  onSkipQuestion,
  permissionRequest,
  onPermissionAllow,
  onPermissionAllowAlways,
  onPermissionDeny,
  controlCenter,
  onNewSource,
  permissionMode,
  sandbox,
  toolOverridesRaw,
  hideBranchStrip,
  headSlot,
  hideModel,
  sessionTitle,
}: ChatInputProps) {
  // the session's details panel shows how full the context is, as this reads it
  useEffect(() => {
    if (sessionId) useChatInfo.getState().setContext(sessionId, { percent: contextPercent, used: contextUsedTokens, max: contextMaxTokens });
  }, [sessionId, contextPercent, contextUsedTokens, contextMaxTokens]);
  useEffect(() => {
    if (sessionId && _sessionUsage) useChatInfo.getState().setUsage(sessionId, _sessionUsage);
  }, [sessionId, _sessionUsage]);
  const [value, setValue]       = useState("");
  // A session (or draft) that runs on a server: the modes its server's
  // policy allows, and why the others are off. Null for one that runs here.
  const runSession = useAppStore((s) => (sessionId ? s.sessions.find((x) => x.id === sessionId) : undefined));
  const composerRunServer = useAppStore((s) => (s.composer.execMode === "ssh" ? s.composer.remoteConnectionId : null));
  const composerTool = useAppStore((s) => s.composer.tool);
  const remoteConnections = useRemoteStore((s) => s.connections);
  const runCap = useMemo(() => {
    const target = sessionId
      ? runSession
      : composerRunServer ? { exec_mode: "ssh" as const, remote_connection_id: composerRunServer } : null;
    const server = serverOf(target, remoteConnections);
    // Each agent's own modes: Copilot asks in `ask`, OpenCode in `build`.
    const tool = sessionId ? runSession?.tool : composerTool;
    return server ? modeCap(server.policy, server.name, tool) : null;
  }, [sessionId, runSession, composerRunServer, composerTool, remoteConnections]);
  // Inline AskUserQuestion selection — per-question chosen option labels.
  // Reset whenever a new question arrives (keyed on its id).
  const [askSelected, setAskSelected] = useState<Record<number, string[]>>({});
  // Wizard step — multi-question asks show ONE question at a time, so the
  // composer doesn't balloon into a wall of options. Next/Submit advances.
  const [askStep, setAskStep] = useState(0);
  // Each step's answer in the user's own words: the card's own-answer field,
  // or what they typed in the composer while on that step.
  const [askOther, setAskOther] = useState<Record<number, string>>({});
  const askId = askQuestion?.id ?? null;
  useEffect(() => {
    setAskSelected({});
    setAskStep(0);
    // A question may start its field with text for the user to edit.
    const prefills: Record<number, string> = {};
    (askQuestion?.questions ?? []).forEach((q, i) => { if (q.prefill) prefills[i] = q.prefill; });
    setAskOther(prefills);
    // Only a new question resets the card.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [askId]);
  const askCount = askQuestion?.questions.length ?? 0;
  const askIsLast = askStep >= askCount - 1;
  const askOwnNow = (askOther[askStep] ?? "").trim();
  const askStepAnswered = (askSelected[askStep] ?? []).length > 0 || askOwnNow.length > 0 || value.trim().length > 0;
  const askActive = !!askQuestion;

  /* ── Inline permission gate ── mirrors the AskUserQuestion pattern: the
   *  composer grows to host the Allow/Deny card above the textarea. */
  const permActive = !!permissionRequest;
  const permTool = permissionRequest?.tool_name ?? "";
  const permIsPlan = permTool === "ExitPlanMode" || permTool === "EnterPlanMode";
  const PERM_VERB: Record<string, string> = useMemo(() => ({
    Bash: "run a shell command", PowerShell: "run a shell command",
    Read: "read a file", Write: "create a new file", Edit: "edit a file",
    MultiEdit: "edit multiple files", Glob: "search for files", Grep: "search the code",
    Agent: "dispatch a subagent", WebFetch: "fetch a URL", WebSearch: "search the web",
    TodoWrite: "update the task list", NotebookEdit: "edit a notebook", NotebookRead: "read a notebook",
    EnterPlanMode: "switch to planning mode", ExitPlanMode: "exit planning mode and begin execution",
  }), []);
  // An attached server's tool names its server: the request's own name for
  // it, else this session's attachment's, else the slug.
  const serverName = useServerNames(sessionId);
  const permServer = permissionRequest ? parseServerTool(permTool) : null;
  const permServerName = permServer ? (permissionRequest?.server?.name ?? serverName(permServer.slug)) : null;
  const permLabel = permissionRequest
    ? humanizeToolName(permTool, permServerName ? () => permServerName : undefined)
    : "";
  const permVerb = permissionRequest
    ? (permServer && permServerName
        ? serverToolAction(permServer.tool, permServerName)
        : (permissionRequest.tool_description ?? PERM_VERB[permTool] ?? humanizeToolName(permTool).toLowerCase()))
    : "";
  // Keyboard: Esc → deny, Mod+Enter → allow, Mod+Shift+Enter → always
  // allow, with Mod as the labels show it: ⌘ on macOS, Ctrl elsewhere
  // (`cardShortcut`). Pane guarded: a split view shows every pane's card at
  // once, so only the pane that owns input answers (the focused pane, the
  // same rule as Escape-to-stop). On-screen guarded so closing Settings /
  // Library with Esc doesn't deny a request on the chat parked underneath.
  // A key that belongs elsewhere answers nothing
  // (`cardShortcutOwnedElsewhere`): one a popover or modal claimed to close
  // itself, one typed in a field outside this chat, any key while a modal is
  // open, and a Mod+Enter typed in any field or already acted on.
  useEffect(() => {
    if (!permissionRequest) return;
    const platform = getPlatform();
    const handler = (e: KeyboardEvent) => {
      // Other keys return first, so typing never pays for the style walk.
      const shortcut = cardShortcut(e, platform);
      if (!shortcut) return;
      if (shortcut === "allowAlways" && permissionRequest.can_always_allow === false) return;
      if (cardShortcutOwnedElsewhere(e, shortcut, wrapperRef.current)) return;
      if (!paneOwnsInput(paneIdx, useAppStore.getState().focusedPaneIdx)) return;
      if (!isOnScreen(wrapperRef.current)) return;
      e.preventDefault();
      if (shortcut === "deny") onPermissionDeny?.(permissionRequest.id, permissionRequest.tool_name);
      // A call the backend says can't be always-allowed: Mod+Shift+Enter
      // allows it once (canAlwaysAllow).
      else if (shortcut === "allowAlways" && canAlwaysAllow(permissionRequest)) onPermissionAllowAlways?.(permissionRequest.id, permissionRequest.tool_name);
      else onPermissionAllow?.(permissionRequest.id, permissionRequest.tool_name);
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [permissionRequest, paneIdx, onPermissionAllow, onPermissionAllowAlways, onPermissionDeny]);
  const askAnyPicked = askActive && (askQuestion?.questions ?? []).some((_, i) => (askSelected[i] ?? []).length > 0 || (askOther[i] ?? "").trim().length > 0);
  const toggleAskOption = useCallback((qIdx: number, label: string, multi: boolean) => {
    setAskSelected(prev => {
      const cur = prev[qIdx] ?? [];
      if (multi) {
        return { ...prev, [qIdx]: cur.includes(label) ? cur.filter(x => x !== label) : [...cur, label] };
      }
      return { ...prev, [qIdx]: [label] };
    });
  }, []);
  // Every question's answer: the options picked, or the user's own words,
  // which replace the pick of a single-choice question and join the picks of
  // a multi-choice one. `typedNow`: what the composer holds, the current
  // step's own words when its field is empty.
  const askAnswers = useCallback((picks: Record<number, string[]>, own: Record<number, string>, typedNow: string) => {
    if (!askQuestion) return [];
    return askQuestion.questions.map((q, i) => {
      const words = ((own[i] ?? "").trim() || (i === askStep ? typedNow.trim() : ""));
      const picked = picks[i] ?? [];
      const selected = words ? ((q.multiSelect ?? false) ? [...picked, words] : [words]) : picked;
      return { header: q.header, question: q.question, selected };
    });
  }, [askQuestion, askStep]);
  const submitAsk = useCallback((typedNow: string) => {
    if (!askQuestion || !onAnswerQuestion) return;
    const answers = askAnswers(askSelected, askOther, typedNow);
    if (!answers.some(a => a.selected.length > 0)) return;
    onAnswerQuestion(askQuestion.id, answers);
    setAskSelected({});
    setAskOther({});
    setValue("");
  }, [askQuestion, onAnswerQuestion, askAnswers, askSelected, askOther]);
  // Advance the wizard: not last → next question, keeping what the composer
  // held as this step's own words; last → submit all answers.
  const advanceAsk = useCallback(() => {
    if (!askQuestion) return;
    if (askStep < askQuestion.questions.length - 1) {
      const typed = value.trim();
      if (typed && !(askOther[askStep] ?? "").trim()) setAskOther(o => ({ ...o, [askStep]: typed }));
      setValue("");
      setAskStep(s => s + 1);
    } else {
      submitAsk(value);
    }
  }, [askQuestion, askStep, submitAsk, value, askOther]);
  const [focused, setFocused]   = useState(false);
  // Prompt-enhance state — Sparkles button's lifecycle. While
  // `enhancing` is true the icon flips to a spinner and the click is
  // gated; on success we stash the original in `enhanceUndo` so the
  // user can press Undo (visible for ~6 s after) to restore it.
  const [enhancing, setEnhancing] = useState(false);
  const [enhanceUndo, setEnhanceUndo] = useState<string | null>(null);
  const [enhanceToast, setEnhanceToast] = useState<string | null>(null);
  // A backend without the prompt enhancer: no Enhance row, no ⌘I.
  const enhanceAvailable = useServerFeature("prompt_enhancer");

  // Fleet co-pilot state — intercepts the chat submit on agent
  // sessions (not the control-center) and runs the prompt through
  // the Haiku-tier refiner BEFORE handing it to the agent. The
  // resulting refine card replaces the textarea momentarily with
  // {original, refined, [Send refined / Original / Edit]}. Fleet
  // off ⇒ submit goes straight to the agent like before. Per-
  // session mode comes from fleet-store (manual / refine-only /
  // copilot / auto). Mode determines whether submit goes through
  // the Haiku refiner first.
  const [refining, setRefining] = useState(false);
  const [pendingRefine, setPendingRefine] = useState<{
    original: string;
    refined: string;
    rationale: string | null;
    attachments: Attachment[];
    /** How the refined message goes out (a queued message keeps the draft). */
    opts?: SendOpts;
  } | null>(null);
  // Provider tiles flow from the registry. We build the picker groups ONCE
  // here (the same way SessionToolbar does — providerTiles + connected CLI
  // agents + the live session models from the store) and reuse them for both
  // the model chip face and the dropdown, so the composer chip resolves the
  // current model to the exact same provider icon + label as the toolbar chip.
  const { tiles: providerTiles } = useProvidersConfig();
  const sessionDynModels = useChatStore((s) => (sessionId ? s.dynamicModels[sessionId] : undefined));
  // Discovered model catalogs — app-wide store, hydrated eagerly on mount (and
  // refreshed when the picker opens, below). Previously component-local state
  // populated only while the picker was open, so a remount dropped the remote
  // catalog and the model chip showed the raw id for any model the static
  // tables don't know (e.g. "claude-fable-5" instead of "Fable 5").
  const discoveredModels = useDiscoveredModelsStore((s) => s.models);
  useEffect(() => {
    void useDiscoveredModelsStore.getState().hydrate(providerTiles);
  }, [providerTiles]);
  const pickerGroups = useMemo(() => {
    const enabledAgentIds = providerTiles
      .filter((t) => t.spec.kind === "cli" && t.connected)
      .map((t) => t.spec.id);
    // Merge the HTTP-discovered catalog (keyed by agent id) with the live bridge
    // models (keyed under the session's own tool) — same precedence as
    // SessionToolbar, so a model id resolves to the same group in both places.
    const merged: Record<string, PickerModel[]> = { ...discoveredModels };
    if (sessionDynModels && sessionDynModels.models.length > 0) {
      // Union live session models with the discovered catalog rather than
      // replacing it — for Hermes the catalog spans every authenticated
      // provider while the live list is only the active provider's subset, and
      // replacing would collapse the provider chip-row to one provider.
      const key = tool ?? "claude-code";
      const base = merged[key] ?? [];
      const seen = new Set(base.map((m) => m.id));
      const live = sessionDynModels.models
        .filter((m) => !seen.has(m.id))
        .map((m) => {
          const eff = effortForDiscoveredModel(key, m.id, providerTiles);
          return { id: m.id, label: m.label, effort: eff, supports_effort: eff.kind !== "none" };
        });
      merged[key] = [...base, ...live];
    }
    const dyn = Object.keys(merged).length > 0 ? merged : undefined;
    return buildPickerGroups(providerTiles, enabledAgentIds, dyn);
  }, [providerTiles, sessionDynModels, tool, discoveredModels]);

  const fleetMode = useFleetStore(s => sessionId ? s.getSession(sessionId).mode : "manual");
  const fleetPaused = useFleetStore(s => sessionId ? s.getSession(sessionId).status === "paused" : false);
  const recordCost = useFleetStore(s => s.recordCost);
  // Fleet hub-only global mode is now read inside FleetModeChip — not needed here.
  // sandbox and toolOverridesRaw are now passed as props from chat-view
  // (which reads them from activeSession, covering both real sessions and
  // the composer's synthetic draft session). Using props means drafts
  // are no longer frozen — the composer's ComposerState is the source of
  // truth and updates reactively when the user picks.
  // Refine fires whenever mode is anything except "manual" — refine-only,
  // copilot, and auto all share the refine-on-send behaviour.
  const fleetActive = !controlCenter && !!sessionId && fleetMode !== "manual" && !fleetPaused;

  // Message history (up/down arrow navigation, terminal-style)
  const historyRef    = useRef<string[]>([]);
  const historyIdxRef = useRef(-1);   // -1 = not navigating
  const draftRef      = useRef("");   // saved draft before navigating
  const [dragging, setDragging] = useState(false);
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  // A message written while the agent works: it waits here and goes the
  // moment the turn ends (the effect below), through the normal send path.
  /** A message written during a turn, sent when it ends, with the element chips it was written with. */
  const [queued, setQueued] = useState<{ text: string; attachments: Attachment[]; refs: ElementRef[] } | null>(null);
  // Element references picked from the in-panel browser ("Select" tool). Shown
  // as removable chips and prepended as context when the message is sent.
  const [elementRefs, setElementRefs] = useState<ElementRef[]>([]);
  const elementRefsRef = useRef<ElementRef[]>([]);
  useEffect(() => { elementRefsRef.current = elementRefs; }, [elementRefs]);
  // Latest-value mirrors for the window-event handler below (registered once,
  // so its closure would otherwise go stale).
  const valueRef = useRef("");
  useEffect(() => { valueRef.current = value; }, [value]);
  const attachmentsRef = useRef<Attachment[]>([]);
  useEffect(() => { attachmentsRef.current = attachments; }, [attachments]);
  // A send the backend refused comes back here (`external_open` in
  // ws-manager): its text returns to the input, above whatever was typed
  // since, and its files to the attachment row. Taking the draft empties its
  // slot, so it lands once, in the composer of the session it was sent to:
  // at once when that composer is on screen, else when it next mounts.
  useEffect(() => {
    if (!sessionId) return;
    const take = () => {
      const draft = useChatStore.getState().takeRestoreDraft(sessionId);
      if (!draft) return;
      setValue((typed) => [draft.text, typed].filter(Boolean).join("\n"));
      const files = draft.attachments;
      if (files?.length) setAttachments((added) => [...files, ...added].slice(0, 10));
    };
    take();
    return useChatStore.subscribe(take);
  }, [sessionId]);
  // A browser pick: the element becomes a chip and its prompt is staged in
  // the input. It never sends the turn: the page in the browser panel can
  // write and post a pick itself, so the user always presses Send here.
  useEffect(() => {
    const handler = (e: Event) => {
      const d = (e as CustomEvent<Omit<ElementRef, "id"> & { prompt?: unknown; sessionId?: string | null }>).detail;
      if (!d) return;
      const { prompt: promptRaw, sessionId: target, ...fields } = d;
      if (!takesComposerEvent(target, sessionId, paneIdx)) return;
      const typed = (typeof promptRaw === "string" ? promptRaw : "").trim();
      // Sync the ref by hand so an immediate dispatch below sees the new chip
      // without waiting for React to flush state.
      const cur = elementRefsRef.current;
      const next = cur.length >= 8
        ? cur
        : [...cur, { ...fields, id: crypto.randomUUID(), selector: fields.selector || "element", text: fields.text || "", url: fields.url || "" }];
      elementRefsRef.current = next;
      setElementRefs(next);
      // The typed question lands in the input rather than making the user
      // retype it; append so picking a second element keeps the first.
      if (typed) setValue(mergePromptIntoDraft(valueRef.current, typed));
      requestAnimationFrame(() => ref.current?.focus());
    };
    window.addEventListener("fleet:add-element-ref", handler);
    return () => window.removeEventListener("fleet:add-element-ref", handler);
  }, [sessionId, paneIdx]);
  // A marked-up screenshot from the browser panel: it joins the attachments, and like a pick it never sends
  // the turn on its own.
  useEffect(() => {
    const handler = (e: Event) => {
      const d = (e as CustomEvent<{ name?: string; dataUrl?: string; sessionId?: string | null }>).detail;
      if (!d?.dataUrl || !d.dataUrl.startsWith("data:image/png;base64,")) return;
      if (!takesComposerEvent(d.sessionId, sessionId, paneIdx)) return;
      setAttachments(prev => [...prev, {
        id: crypto.randomUUID(), name: d.name || "screenshot.png", mimeType: "image/png",
        data: d.dataUrl!.split(",")[1] ?? "", preview: d.dataUrl,
      }].slice(0, 10));
      requestAnimationFrame(() => ref.current?.focus());
    };
    window.addEventListener("fleet:add-image", handler);
    return () => window.removeEventListener("fleet:add-image", handler);
  }, [sessionId, paneIdx]);

  // Names the user has actually picked from a @mention popover this
  // session. Used by buildMentionHtml to decide whether a token earns
  // the chip background — typed-but-unmatched tokens stay as plain text.
  const [pickedMentions, setPickedMentions] = useState<Set<string>>(() => new Set());

  const [openDrop, setOpenDrop] = useState<"model" | null>(null);
  // The presence card (what opens from the Fleetify mark).
  const [presenceOpen, setPresenceOpen] = useState(false);
  // A terminal-linked session stays on its CLI conversation: the backend
  // refuses to move it to another provider, so the picker doesn't offer one.
  // And its folder is the user's own, where Fleetify carves no branch: the
  // strip above the input plans none (`plannedBranch`) and shows only what
  // the folder is.
  const terminalLinked = useAppStore((s) => {
    const row = sessionId ? s.sessions.find((x) => x.id === sessionId) : undefined;
    return !!row && isTerminalLinked(row);
  });

  // Refresh the discovered catalogs when the model picker opens — adds the
  // live-probe agents (opencode/grok-build/github-copilot/hermes, a local CLI/ACP
  // probe each) on top of the eager mount hydrate. Same fan-out SessionToolbar
  // runs; results land in the shared store. Empty results keep the static
  // fallback; the backend caches per agent (TTL).
  useEffect(() => {
    if (openDrop !== "model") return;
    void useDiscoveredModelsStore.getState().discoverLive(providerTiles, projectPath ?? "");
  }, [openDrop, projectPath, providerTiles]);

  // Controlled-or-local effort
  const [effortLocal, setEffortLocal] = useState<Effort>("high");
  const effort = effortProp ?? effortLocal;
  const setEffort = useCallback((e: Effort) => { setEffortLocal(e); onEffortChange?.(e); }, [onEffortChange]);

  // Typing the magic word "ultracode" anywhere in the draft flips the session
  // to the ULTRA CODE effort tier (Claude's purple max+ mode). Case-insensitive;
  // only ever upgrades — deleting the word leaves the tier set (change it back
  // via the model picker). This is the keyword activation the user asked for.
  useEffect(() => {
    if (effort !== "ultra_code" && /ultracode/i.test(value)) setEffort("ultra_code");
  }, [value, effort, setEffort]);

  // @ mention state (file search)
  const [mentionOpen,    setMentionOpen]    = useState(false);
  const [mentionQuery,   setMentionQuery]   = useState("");
  const [mentionResults, setMentionResults] = useState<FileSearchEntry[]>([]);
  const [mentionLoading, setMentionLoading] = useState(false);
  const [mentionIndex,   setMentionIndex]   = useState(0);
  const mentionStartRef  = useRef<number>(-1);
  const mentionReqRef    = useRef(0);
  const dismissedAtRef   = useRef<number>(-1);

  // @ mention state (agent picker)
  const [agentMentionOpen,  setAgentMentionOpen]  = useState(false);
  const [agentMentionQuery, setAgentMentionQuery] = useState("");
  const [agentMentionIndex, setAgentMentionIndex] = useState(0);

  // Slash command state
  const [slashOpen,  setSlashOpen]  = useState(false);
  const [slashQuery, setSlashQuery] = useState("");
  const [slashIndex, setSlashIndex] = useState(0);
  const [pluginCmds, setPluginCmds] = useState<Array<{ cmd: string; desc: string; body: string | null; args: string[] }>>([]);
  // /prompts picker open state (the no-arg `/prompts` dialog).
  const [promptsOpen, setPromptsOpen] = useState(false);
  // /help dialog open state (the `/help` command surface).
  const [helpOpen, setHelpOpen] = useState(false);
  // Fetch plugin slash commands for the active session
  useEffect(() => {
    if (!sessionId) { setPluginCmds([]); return; }
    const u = new URLSearchParams({ session_id: sessionId });
    if (projectPath) u.set("project_path", projectPath);
    if (tool) u.set("tool", tool);
    apiFetch(`/api/runtime/commands?${u}`)
      .then(r => r.ok ? r.json() : [])
      .then((cmds: Array<{ name: string; description: string; body: string; args: string[] }>) => {
        setPluginCmds(cmds.map(c => ({
          cmd: "/" + c.name,
          desc: c.description || `From ${c.name}`,
          body: c.body, args: c.args || [],
        })));
      })
      .catch(() => setPluginCmds([]));
  }, [sessionId, projectPath, tool]);

  const ref        = useRef<HTMLTextAreaElement>(null);
  const mirrorRef  = useRef<HTMLDivElement>(null);
  const fileRef    = useRef<HTMLInputElement>(null);
  const wrapperRef = useRef<HTMLDivElement>(null);
  // Slash popup scroll container + currently-highlighted row, so ArrowUp/
  // ArrowDown can keep the selection scrolled into view.
  const slashListRef = useRef<HTMLDivElement>(null);
  const activeSlashItemRef = useRef<HTMLButtonElement | null>(null);

  /* close dropdowns on outside click */
  useEffect(() => {
    if (!openDrop) return;
    const h = (e: MouseEvent) => {
      if (wrapperRef.current && !wrapperRef.current.contains(e.target as Node))
        setOpenDrop(null);
    };
    document.addEventListener("mousedown", h);
    return () => document.removeEventListener("mousedown", h);
  }, [openDrop]);

  // Keep the highlighted slash command visible while navigating with the
  // arrow keys: scroll the active row into view within the capped-height
  // command list. Runs on selection move and when the filter changes.
  useEffect(() => {
    if (!slashOpen) return;
    const item = activeSlashItemRef.current;
    const list = slashListRef.current;
    if (!item || !list) return;
    const top = item.offsetTop;
    const bottom = top + item.offsetHeight;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight;
  }, [slashIndex, slashOpen, slashQuery]);

  // Escape → stop streaming is registered once, by ChatView, on the surface
  // that contains this composer (usePaneEscapeToStop).

  /* auto-resize textarea */
  const adjust = useCallback(() => {
    const t = ref.current;
    if (!t) return;
    // Empty composer → collapse to the CSS single-line height instead of
    // measuring scrollHeight. On a cold app open the textarea mounts before
    // the app font (Geist) has loaded, and a scrollHeight read taken with
    // fallback-font metrics can overshoot — which locked the EMPTY input to
    // an oversized height on first open until the next keystroke re-measured
    // it. With rows=1 + the CSS minHeight, `height: auto` is exactly one line
    // and never overshoots, independent of font-load timing.
    if (t.value === "") { t.style.height = "auto"; return; }
    // Measure against `auto`, NOT `0px`. Collapsing to 0 first made the
    // textarea visibly flash shut → reopen on every keystroke; during a
    // stream (frequent re-renders around the composer) that flash read as
    // the whole bar jumping up/down. `auto` sizes to content without the
    // collapse, so the height only changes when a line is genuinely
    // added/removed — and `scrollHeight` read under `auto` still shrinks
    // correctly when text is deleted.
    t.style.height = "auto";
    t.style.height = Math.min(t.scrollHeight, 200) + "px";
  }, []);
  useEffect(() => { adjust(); }, [value, adjust]);

  /* ── file handling ──
     Text files are read as PLAIN TEXT (utf-8), not base64. Older
     versions of this component DataURL'd every file regardless of
     type — a 16 KB .txt then landed at the provider as a 22 KB
     base64 string (tokenises poorly: ~1 token per char ≈ 22k
     tokens for what should have been 4-5k of plain text). The
     same 16 KB file attached 3 times then ate the whole 200k
     context window in a single turn. Now:
       text/* / source-code-extensions → readAsText (utf-8 string)
       everything else (image / pdf / bin)  → readAsDataURL (base64)
     The backend branches on mimeType to embed text inline as a
     text block instead of treating it like an image. */
  const isTextLike = (file: File): boolean => {
    if (file.type.startsWith("text/")) return true;
    if (/^(application\/json|application\/xml|application\/yaml|application\/x-yaml)$/.test(file.type)) return true;
    return /\.(txt|md|markdown|json|ya?ml|toml|csv|tsv|log|env|sh|bash|zsh|fish|js|jsx|ts|tsx|mjs|cjs|py|rb|go|rs|java|kt|swift|c|cc|cpp|cxx|h|hh|hpp|hxx|cs|m|mm|css|scss|sass|less|html?|xml|svg|sql|graphql|gql|conf|cfg|ini|dockerfile)$/i.test(file.name);
  };
  const readFile = useCallback((file: File): Promise<Attachment> =>
    new Promise((resolve, reject) => {
      const reader = new FileReader();
      const textMode = isTextLike(file);
      reader.onload = () => {
        if (textMode) {
          // Plain-text path: data is the raw utf-8 string. Backend
          // embeds it as an inline text block (no base64, no image
          // block), so tokenisation stays at the natural ~4 chars
          // per token rate.
          resolve({
            id: crypto.randomUUID(), name: file.name,
            mimeType: file.type || "text/plain",
            data: String(reader.result ?? ""),
            preview: undefined,
          });
        } else {
          const dataUrl = reader.result as string;
          const mimeType = file.type || "application/octet-stream";
          resolve({
            id: crypto.randomUUID(), name: file.name,
            mimeType,
            data: dataUrl.split(",")[1] ?? "",
            preview: mimeType.startsWith("image/") ? dataUrl : undefined,
          });
        }
      };
      reader.onerror = reject;
      if (textMode) reader.readAsText(file);
      else reader.readAsDataURL(file);
    }), []);

  const addFiles = useCallback(async (files: FileList | File[]) => {
    const results = await Promise.all(Array.from(files).slice(0, 5).map(readFile));
    setAttachments(prev => [...prev, ...results].slice(0, 10));
  }, [readFile]);

  const removeAttachment = useCallback((id: string) => {
    setAttachments(prev => prev.filter(a => a.id !== id));
  }, []);

  /* ── @ mention detection ── */
  const detectMention = useCallback((text: string, caret: number): { query: string; start: number } | null => {
    if (caret <= 0) return null;
    let i = caret - 1;
    while (i >= 0) {
      const ch = text[i] ?? "";
      if (ch === "@") {
        const before = i > 0 ? (text[i - 1] ?? "") : "";
        if (i === 0 || /\s/.test(before)) return { query: text.slice(i + 1, caret), start: i + 1 };
        return null;
      }
      if (/\s/.test(ch)) return null;
      i--;
    }
    return null;
  }, []);

  const closeMention = useCallback(() => {
    setMentionOpen(false); setMentionQuery(""); setMentionResults([]); setMentionIndex(0);
    mentionStartRef.current = -1;
  }, []);

  const closeAgentMention = useCallback(() => {
    setAgentMentionOpen(false); setAgentMentionQuery(""); setAgentMentionIndex(0);
    mentionStartRef.current = -1;
  }, []);

  const checkMentionState = useCallback((text: string, caret: number) => {
    const hit = detectMention(text, caret);
    if (!hit) {
      dismissedAtRef.current = -1;
      if (mentionOpen) closeMention();
      if (agentMentionOpen) closeAgentMention();
      return;
    }
    // Agent mention takes priority when agentMentions list is provided
    if (agentMentions && agentMentions.length > 0) {
      if (dismissedAtRef.current === hit.start) return; // stay closed after Escape at same @
      const tokenChanged = mentionStartRef.current !== hit.start;
      mentionStartRef.current = hit.start;
      setAgentMentionQuery(hit.query);
      setAgentMentionOpen(true);
      if (tokenChanged) setAgentMentionIndex(0); // only reset when @ token changes
      return;
    }
    // File mention fallback
    if (!projectPath) return;
    if (dismissedAtRef.current === hit.start) return;
    const tokenChanged = mentionStartRef.current !== hit.start;
    mentionStartRef.current = hit.start;
    setMentionQuery(hit.query); setMentionOpen(true);
    if (tokenChanged) setMentionIndex(0);
  }, [projectPath, agentMentions, detectMention, mentionOpen, agentMentionOpen, closeMention, closeAgentMention]);

  // A session that runs on a server finds its `@` mentions in its folder
  // there; its project path is only the server's marker. A draft has no
  // row, so it searches here as before.
  const mentionSession = runSession?.exec_mode === "ssh" ? runSession.id : undefined;
  const mentionServerRoot = mentionSession ? (runSession?.remote_workdir ?? "") : "";
  useEffect(() => {
    if (!mentionOpen || !projectPath) return;
    const reqId = ++mentionReqRef.current;
    setMentionLoading(true);
    const t = setTimeout(async () => {
      try {
        const res = mentionSession
          ? await searchProjectFiles(mentionServerRoot, mentionQuery, 50, mentionSession)
          : await searchProjectFiles(projectPath, mentionQuery, 50);
        if (reqId !== mentionReqRef.current) return;
        setMentionResults(res);
      } catch {
        if (reqId !== mentionReqRef.current) return;
        setMentionResults([]);
      } finally {
        if (reqId === mentionReqRef.current) setMentionLoading(false);
      }
    }, 120);
    return () => clearTimeout(t);
  }, [mentionOpen, mentionQuery, projectPath, mentionSession, mentionServerRoot]);

  useEffect(() => {
    if (mentionIndex >= mentionResults.length)
      setMentionIndex(Math.max(0, mentionResults.length - 1));
  }, [mentionResults, mentionIndex]);

  // Insert a voice transcript at the composer caret (space-padded so it
  // doesn't glue onto existing text), then restore focus + caret.
  const insertVoiceText = useCallback((text: string) => {
    const t = text.trim();
    if (!t) return;
    const caret = ref.current?.selectionStart ?? value.length;
    const before = value.slice(0, caret);
    const after = value.slice(caret);
    const pad = before && !/\s$/.test(before) ? " " : "";
    const insert = pad + t;
    setValue(before + insert + after);
    requestAnimationFrame(() => {
      const el = ref.current;
      if (!el) return;
      const pos = caret + insert.length;
      el.focus();
      el.setSelectionRange(pos, pos);
    });
  }, [value]);

  const pickMention = useCallback((entry: FileSearchEntry) => {
    const start = mentionStartRef.current;
    if (start < 0) { closeMention(); return; }
    const caret = ref.current?.selectionStart ?? value.length;
    const insert = entry.relative + " ";
    const next = value.slice(0, start) + insert + value.slice(caret);
    setValue(next); closeMention();
    setPickedMentions(prev => {
      if (prev.has(entry.relative)) return prev;
      const n = new Set(prev); n.add(entry.relative); return n;
    });
    requestAnimationFrame(() => {
      const t = ref.current;
      if (!t) return;
      const pos = start + insert.length;
      t.focus(); t.setSelectionRange(pos, pos);
    });
  }, [value, closeMention]);

  const pickAgentMention = useCallback((agent: AgentMention) => {
    const start = mentionStartRef.current;
    if (start < 0) { closeAgentMention(); return; }
    const caret = ref.current?.selectionStart ?? value.length;
    // start points to char after @, so value.slice(0, start) includes the @
    const insert = agent.name + " ";
    const next = value.slice(0, start) + insert + value.slice(caret);
    setValue(next); closeAgentMention();
    setPickedMentions(prev => {
      if (prev.has(agent.name)) return prev;
      const n = new Set(prev); n.add(agent.name); return n;
    });
    requestAnimationFrame(() => {
      const t = ref.current;
      if (!t) return;
      const pos = start + insert.length;
      t.focus(); t.setSelectionRange(pos, pos);
    });
  }, [value, closeAgentMention]);

  // Filtered agent list based on current query
  const filteredAgents = agentMentions
    ? (agentMentionQuery
        ? agentMentions.filter(a => a.name.toLowerCase().includes(agentMentionQuery.toLowerCase()))
        : agentMentions)
    : [];

  // Set of names eligible for the @mention chip background — picked
  // tokens (committed via the popover) plus any currently-known agent
  // name (so the chip survives a re-render even when the user didn't
  // pick the token in *this* mount; e.g. drafts restored from storage).
  const validMentionsSet = useMemo(() => {
    const s = new Set(pickedMentions);
    if (agentMentions) for (const a of agentMentions) s.add(a.name);
    return s;
  }, [pickedMentions, agentMentions]);

  // Clamp agentMentionIndex when filtered list shrinks (e.g. user types more chars)
  useEffect(() => {
    if (filteredAgents.length > 0 && agentMentionIndex >= filteredAgents.length)
      setAgentMentionIndex(filteredAgents.length - 1);
  }, [filteredAgents.length, agentMentionIndex]);

  /* ── slash command detection ── */
  const detectSlash = useCallback((text: string, caret: number): string | null => {
    const before = text.slice(0, caret);
    const m = before.match(/(^|\n)(\/\S*)$/);
    return m ? (m[2] ?? null) : null;
  }, []);

  // Merge built-in commands (from the provider-aware registry) with
  // plugin-contributed ones; dedupe by cmd. Plugins appear first so a plugin
  // can override a builtin if it ships the same name.
  const builtinCmds = useMemo<Array<{ cmd: string; desc: string; body: null; intent: string; providerCmd?: string }>>(
    // No active session → this is the Fleet composer / command center, which
    // surfaces ONLY provider-agnostic fleet commands. Session-only commands
    // (/review, /plan, /yolo, …) are meaningless without a session, so
    // they must not leak here even though a default `tool` is selected.
    () => {
      const cmds = commandsForContext(sessionId ? "session-chat" : "fleet", tool);
      // The Fleet hub chats with the orchestrator over the staff session, so
      // `sessionId` is set and the session-domain set applies — but the hub
      // executes no tools, so the tool-execution commands (/plan,
      // /permissions) are meaningless there. Drop them on the hub; agent
      // sessions still surface them.
      const surfaced = controlCenter
        ? cmds.filter((c) => c.intent !== "session.plan" && c.intent !== "session.permissions")
        : cmds;
      return surfaced.map((c: SlashCmdDef) => ({
        cmd: c.cmd,
        desc: c.desc,
        body: null,
        intent: c.intent,
        providerCmd: c.providerCmd,
      }));
    },
    [tool, sessionId, controlCenter],
  );
  // ACP agents advertise their slash commands at runtime over ACP
  // (`available_commands_update` — OpenCode, Grok, Hermes today); ws-manager
  // stores them per session. Surface them for ANY provider that advertised (the
  // store is only populated for those that do) as plain insert-the-text commands
  // (body: null) so the CLI receives `/<name>` as prompt text.
  const dynCmds = useChatStore((s) => (sessionId ? s.dynamicCommands[sessionId] : undefined));
  const agentCmds = useMemo<Array<{ cmd: string; desc: string; body: null }>>(
    () =>
      dynCmds
        ? dynCmds.map((c) => ({ cmd: `/${c.name}`, desc: c.description, body: null }))
        : [],
    [dynCmds],
  );
  const slashAll = (() => {
    const seen = new Set<string>();
    const out: Array<{ cmd: string; desc: string; body: string | null; args?: string[]; intent?: string; providerCmd?: string }> = [];
    for (const c of [...pluginCmds, ...builtinCmds, ...agentCmds]) {
      if (seen.has(c.cmd)) continue;
      seen.add(c.cmd); out.push(c);
    }
    return out;
  })();
  const slashFiltered = slashQuery
    ? slashAll.filter(c => c.cmd.startsWith(slashQuery))
    : slashAll;

  const checkSlashState = useCallback((text: string, caret: number) => {
    const hit = detectSlash(text, caret);
    if (!hit) { if (slashOpen) setSlashOpen(false); return; }
    // Reset the highlighted row only when the menu is (re)opening or the
    // filter text changes. Without this guard the keyup that fires right
    // after an Arrow keydown (same query + caret) would snap the selection
    // back to the first command — Arrow-down looked like it moved down then
    // jumped straight back to the top.
    if (!slashOpen || hit !== slashQuery) setSlashIndex(0);
    setSlashOpen(true);
    setSlashQuery(hit);
  }, [detectSlash, slashOpen, slashQuery]);

  const pickSlash = useCallback((cmd: string) => {
    // Plugin-contributed commands have a non-null body — expand it (replacing
    // the entire input contents, preserving any trailing args after the
    // typed `/cmd <args>`). Built-in commands keep the prior behavior of
    // simply inserting the command text.
    const plugin = pluginCmds.find(c => c.cmd === cmd);
    if (plugin && plugin.body) {
      // Capture args typed after the slash command (positional, space-separated)
      const caret = ref.current?.selectionStart ?? value.length;
      const before = value.slice(0, caret);
      const m = before.match(/(^|\n)(\/\S+)(\s+(.*))?$/);
      const argsText = (m && m[4]) ? m[4] : "";
      const argsArr = argsText.length > 0 ? argsText.split(/\s+/) : [];
      let body = plugin.body;
      // Substitute {{argName}} from frontmatter args list, in order.
      (plugin.args || []).forEach((argName, i) => {
        body = body!.replaceAll(`{{${argName}}}`, argsArr[i] ?? "");
      });
      // Also support {{args}} → all args joined.
      body = body.replaceAll("{{args}}", argsText);
      setValue(body);
      setSlashOpen(false);
      requestAnimationFrame(() => ref.current?.focus());
      return;
    }
    const caret = ref.current?.selectionStart ?? value.length;
    const before = value.slice(0, caret);
    const next = before.replace(/(^|\n)(\/\S*)$/, `$1${cmd} `) + value.slice(caret);
    setValue(next); setSlashOpen(false);
    requestAnimationFrame(() => ref.current?.focus());
  }, [value, pluginCmds]);

  /** Tries to intercept a Fleetify-side slash command before it reaches
   *  the underlying CLI. Returns true if the command was handled (and
   *  the caller must skip onSend), false otherwise. Handlers fire-and-
   *  forget their async API calls and push their result into the chat
   *  transcript as a ResourceCardBlock — see message-content's
   *  renderResourceCard for the dispatch. */
  const handleSlashIntent = useCallback((t: string): boolean => {
    if (!t.startsWith("/")) return false;
    const head = t.split(/\s+/)[0] ?? "";

    // /model opens the existing model picker. Handle it BEFORE the session
    // gate so it also works in the Fleet control-center, where no session
    // exists yet (sessionId === null) but a tool/default is set.
    if (head === "/model") {
      if (!tool) return false;
      setOpenDrop("model");
      return true;
    }

    if (!sessionId || !tool) return false;

    const push = (
      role: "user" | "assistant",
      content: Array<{ type: string;[k: string]: unknown }>,
    ) => {
      useChatStore.getState().addMessage(sessionId, {
        id: crypto.randomUUID(),
        role,
        content: content as unknown as Parameters<ReturnType<typeof useChatStore.getState>["addMessage"]>[1]["content"],
        timestamp: new Date().toISOString(),
      });
    };
    const echoUser = () => push("user", [{ type: "text", text: t }]);
    const pushCard = (card_kind: string, data: unknown) =>
      push("assistant", [{ type: "resource_card", card_kind, data }]);
    const pushInfo = (title: string, message: string, tone: "info" | "warn" | "error" = "info") =>
      pushCard("info", { title, message, tone });

    const fetchAndPushCard = (path: string, cardKind: string, extra: Record<string, unknown> = {}) => {
      apiFetch(path)
        .then(async (r) => {
          if (!r.ok) throw new Error(`HTTP ${r.status}: ${await r.text().catch(() => "")}`);
          return r.json();
        })
        .then((data) => pushCard(cardKind, { ...data, provider: tool, ...extra }))
        .catch((e) => pushInfo("Request failed", String(e instanceof Error ? e.message : e), "error"));
    };

    /* /skills, /hooks, /commands, /prompts ─ inspector endpoints */
    if (head === "/skills") {
      echoUser();
      fetchAndPushCard(`/api/sessions/${sessionId}/skills`, "skills");
      return true;
    }
    if (head === "/hooks") {
      echoUser();
      fetchAndPushCard(`/api/sessions/${sessionId}/hooks`, "hooks");
      return true;
    }
    if (head === "/commands" || head === "/prompts") {
      echoUser();
      const cardKind = head === "/prompts" ? "prompts" : "commands";
      fetchAndPushCard(`/api/sessions/${sessionId}/commands`, cardKind);
      return true;
    }

    /* /context ─ render this session's context-window usage as a card from the
       token figures chat-view already computes (latest-turn input view vs. the
       model's cap). Fleetify-side — never forwarded to the CLI. */
    if (head === "/context") {
      echoUser();
      const used = contextUsedTokens ?? 0;
      const max = contextMaxTokens ?? 0;
      const pct = max > 0 ? Math.round((used / max) * 100) : Math.round((contextPercent ?? 0) * 100);
      pushCard("context", { used_tokens: used, max_tokens: max, percent: pct });
      return true;
    }

    /* /usage ─ combines account overview with this session's bulk row */
    if (head === "/usage") {
      echoUser();
      Promise.all([
        apiFetch("/api/sessions/stats/overview").then((r) => r.ok ? r.json() : null).catch(() => null),
        apiFetch(`/api/sessions/stats/bulk?ids=${encodeURIComponent(sessionId)}`).then((r) => r.ok ? r.json() : null).catch(() => null),
      ]).then(([overview, bulk]) => {
        const bulkRow = bulk && typeof bulk === "object" && (bulk as Record<string, unknown>)[sessionId];
        const br = (bulkRow ?? {}) as Record<string, unknown>;
        const ov = (overview ?? {}) as Record<string, unknown>;
        pushCard("usage", {
          session_cost_usd: typeof br.cost_usd === "number" ? br.cost_usd : (typeof br.total_cost_usd === "number" ? br.total_cost_usd : undefined),
          session_input_tokens: typeof br.input_tokens === "number" ? br.input_tokens : undefined,
          session_output_tokens: typeof br.output_tokens === "number" ? br.output_tokens : undefined,
          account_cost_usd: typeof ov.total_cost_usd === "number" ? ov.total_cost_usd : undefined,
          account_messages: typeof ov.total_messages === "number" ? ov.total_messages : undefined,
          account_sessions: typeof ov.total_sessions === "number" ? ov.total_sessions : undefined,
          model: typeof br.last_model === "string" ? br.last_model : undefined,
        });
      });
      return true;
    }

    /* /mcp ─ reads the in-memory MCP store; triggers a refresh in the
       background so the next /mcp call has fresh probe results */
    if (head === "/mcp") {
      echoUser();
      const servers = useMCPStore.getState().servers;
      const mapped = servers.map((s) => ({
        name: s.name,
        status: s.status?.status,
        tool_count: s.status?.tool_count,
        error: s.status?.error ?? undefined,
      }));
      pushCard("mcp", { servers: mapped });
      useMCPStore.getState().refresh().catch(() => {});
      return true;
    }

    /* /effort [level] ─ persisted via PATCH; bridges read it on next
       spawn. No-arg form prints usage. */
    if (head === "/effort") {
      echoUser();
      const arg = t.slice(head.length).trim().toLowerCase();
      const validEfforts = new Set<Effort>(EFFORTS.map((e) => e.id));
      if (!arg) {
        pushInfo("Effort", `Usage: /effort <${EFFORTS.join("|")}>. Current: ${effort}.`);
        return true;
      }
      if (!validEfforts.has(arg as Effort)) {
        pushInfo("Unknown effort", `Pick one of: ${EFFORTS.join(", ")}.`, "warn");
        return true;
      }
      const next = arg as Effort;
      apiUpdateSession(sessionId, { effort: next })
        .then(() => {
          setEffortLocal(next);
          onEffortChange?.(next);
          pushInfo("Effort updated", `Reasoning effort set to ${next}. Takes effect on the next turn.`);
        })
        .catch((e) => pushInfo("Update failed", String(e instanceof Error ? e.message : e), "error"));
      return true;
    }

    /* /permissions [mode] ─ same PATCH path the bottom-left picker uses.
       Codex/Gemini bridges respawn on next turn, so warn the user. */
    if (head === "/permissions") {
      echoUser();
      const arg = t.slice(head.length).trim();
      const VALID = new Set(["default", "acceptEdits", "plan", "auto", "bypassPermissions"]);
      if (!arg) {
        pushInfo("Permissions", "Usage: /permissions <default|acceptEdits|plan|auto|bypassPermissions>.");
        return true;
      }
      if (!VALID.has(arg)) {
        pushInfo("Unknown mode", "Pick one of: default, acceptEdits, plan, auto, bypassPermissions.", "warn");
        return true;
      }
      if (runCap && !runCap.allowed(arg)) {
        pushInfo("Permissions", runCap.reason ?? "", "warn");
        return true;
      }
      if (!modeAllowed(arg, useBypassPermissions.getState().allowed)) {
        pushInfo(
          "Bypass permissions is off",
          "Allow it in Settings → General → Permissions first. In that mode the agent runs commands without asking.",
          "warn",
        );
        return true;
      }
      apiUpdateSession(sessionId, { permission_mode: arg })
        .then(() => {
          const respawnHint = tool === "codex-cli"
            ? " Codex picks this up on the next spawn — stop and restart the session to apply now."
            : "";
          pushInfo("Permissions updated", `Mode set to ${arg}.${respawnHint}`);
          // mirror to local store so the bottom-left picker reflects it
          useAppStore.getState().updateSession?.(sessionId, { permission_mode: arg });
        })
        .catch((e) => pushInfo("Update failed", String(e instanceof Error ? e.message : e), "error"));
      return true;
    }

    /* /plan, /yolo ─ provider-aware permission-mode switch. Resolves the
       semantic mode to THIS provider's native id and persists it via the same
       PATCH path the bottom-left picker uses — never sends "/plan" to the CLI. */
    if (head === "/plan" || head === "/yolo") {
      echoUser();
      const semantic = head === "/plan" ? "plan" : "yolo";
      const cap = permissionCapabilityFor(providerTiles, tool ?? null);
      if (semantic === "yolo" && !useBypassPermissions.getState().allowed) {
        pushInfo(
          "Bypass permissions is off",
          "Allow it in Settings → General → Permissions first. In that mode the agent runs commands without asking.",
          "warn",
        );
        return true;
      }
      const outcome = decideModeCommand(semantic, cap, tool ?? null);
      if (outcome.kind === "info") {
        pushInfo(outcome.title, outcome.message, outcome.tone);
        return true;
      }
      registerConfigPatch(sessionId, apiUpdateSession(sessionId, outcome.patch));
      useAppStore.getState().updateSession?.(sessionId, outcome.patch);
      // Plain inline confirmation (not a boxed card): "✓ Session mode switched
      // to <b>Plan</b> mode." — see ModeNoticeCard.
      pushCard("mode_notice", { mode: outcome.mode, note: outcome.note });
      return true;
    }

    /* /diff ─ working-tree git diff for this session's cwd (worktree-aware),
       rendered as a card. Claude's native /diff is an interactive viewer
       ("not available" over `claude -p`), so Fleetify renders it. */
    if (head === "/diff") {
      echoUser();
      fetchAndPushCard(`/api/sessions/${sessionId}/diff`, "diff");
      return true;
    }

    /* /memory ─ the CLAUDE.md memory files governing this session (project +
       user-global), rendered as a card. Claude's native /memory is an
       interactive editor ("not available" over `claude -p`). Distinct from
       Fleetify's session_memory at /api/sessions/{id}/memory. */
    if (head === "/memory") {
      echoUser();
      fetchAndPushCard(`/api/sessions/${sessionId}/memory-files`, "memory");
      return true;
    }

    return false;
  }, [sessionId, tool, effort, setEffortLocal, onEffortChange, contextUsedTokens, contextMaxTokens, contextPercent, providerTiles, setOpenDrop, runCap]);

  /** `/prompts` — app-owned. No argument opens the picker; `/prompts <slug>`
   *  resolves and sends the prompt's body, or toasts on an unknown slug. Works
   *  in both a session and the Fleet composer (no provider needed) and runs
   *  before Fleet refine so the command itself is never rewritten. */
  const handlePromptsCommand = useCallback((t: string) => {
    const arg = t.slice("/prompts".length).trim();
    setValue(""); setAttachments([]);
    if (ref.current) ref.current.style.height = "0px";
    if (!arg) { setPromptsOpen(true); return; }
    void (async () => {
      try {
        const list = await listPrompts();
        const hit = resolvePromptArg(list, arg);
        if (hit) onSend(hit.body);
        else setEnhanceToast(`No prompt matches "${arg}"`);
      } catch (e) {
        setEnhanceToast(`Couldn't load prompts: ${e instanceof Error ? e.message : String(e)}`);
      }
    })();
  }, [onSend]);

  /** `/help` — app-owned. Opens the help dialog (shortcuts + command reference)
   *  and clears the composer; never forwarded to the CLI. Works in both the
   *  Fleet composer and a session. */
  const handleHelpCommand = useCallback(() => {
    setValue(""); setAttachments([]);
    if (ref.current) ref.current.style.height = "0px";
    setHelpOpen(true);
  }, []);

  /** Dispatches the actual send. Bypasses Fleet refine — used both
   *  by the post-refine "Send refined" / "Send original" buttons and
   *  by the direct submit path when Fleet is off / control-center /
   *  the refine call no-op'd. */
  // `refs`: the element chips to send (default: the box's). `keepDraft`: leave
  // the box as it is (a queued message going out while a new draft waits).
  // True when the message went out or a command took it, false when it was
  // held back (nothing to send, a retired model).
  const dispatchSend = useCallback((text: string, atts: Attachment[], opts?: SendOpts): boolean => {
    const t = text.trim();
    const refsIn = opts?.refs ?? elementRefsRef.current;
    const clearBox = () => { if (!opts?.keepDraft) { setValue(""); setAttachments([]); } };
    if (!t && atts.length === 0 && refsIn.length === 0) return false;
    // App-owned slash commands intercepted before they hit the CLI.
    // handleSlashIntent returns true when it handled the command — we
    // clear the input and exit without invoking onSend.
    if (handleSlashIntent(t)) {
      clearBox();
      setPendingRefine(null);
      setEnhanceUndo(null); setEnhanceToast(null);
      if (ref.current && !opts?.keepDraft) ref.current.style.height = "0px";
      return true;
    }
    // A catalog-retired model (active=false) can't run a turn. The picker hides
    // such models, but a session pinned to one before it was retired would
    // otherwise dispatch into a dead model — block it with the same in-chat
    // error surface and keep the composer contents.
    if (sessionId && model && tool) {
      const picked = useDiscoveredModelsStore.getState().models[tool]?.find((m) => m.id === model);
      if (picked?.active === false) {
        pushChatError(sessionId, `"${picked.label}" is no longer available — pick another model.`);
        return false;
      }
    }
    if (t && historyRef.current[0] !== t) historyRef.current.unshift(t);
    historyIdxRef.current = -1;
    draftRef.current = "";
    // Compaction routing. The compactor is now app-owned and provider-
    // agnostic — `/compact` (and the Gemini-flavour alias `/compress`)
    // route through the same backend service that summarises the
    // transcript with the staff session's model and hard-deletes the
    // pre-compact messages. Tagging the wire payload with
    // [fleet:compaction] flags it for the chat router's short-circuit.
    const isCompactionCmd = t === "/compact" || t === "/compress";
    if (isCompactionCmd && sessionId) {
      // ── Pre-flight threshold check ──
      // Mirrors the backend floor (services/compactor.py MIN_MESSAGE_COUNT /
      // MIN_CHAR_COUNT). The backend is authoritative — but rejecting here
      // skips a wasted WS round-trip and gives instant feedback instead of
      // a 1-2s "Compacting…" flash followed by an error.
      const COMPACT_MIN_MESSAGES = 6;
      const COMPACT_MIN_CHARS = 4000;
      const cs = useChatStore.getState().sessions[sessionId];
      const msgs = cs?.messages ?? [];
      const totalChars = msgs.reduce((sum, m) => {
        return sum + m.content.reduce((s, b) => {
          if ((b as { type: string }).type === "text") {
            return s + ((b as { text?: string }).text?.length ?? 0);
          }
          return s;
        }, 0);
      }, 0);
      if (msgs.length < COMPACT_MIN_MESSAGES || totalChars < COMPACT_MIN_CHARS) {
        const reason = msgs.length < COMPACT_MIN_MESSAGES
          ? `Need at least ${COMPACT_MIN_MESSAGES} messages — have ${msgs.length}.`
          : `Need at least ${COMPACT_MIN_CHARS} chars of conversation — have ${totalChars}.`;
        // Push an optimistic "/compact" row so the chat behaves like a
        // normal send: messages array grows → chat-view's "scroll on
        // new message" effect runs → the rejection feedback ends up
        // in view instead of off-screen above the input. Local-only;
        // on next reload it vanishes (the backend never saw this turn).
        useChatStore.getState().addMessage(sessionId, {
          id: crypto.randomUUID(),
          role: "user",
          content: [{ type: "text", text: t }],
          timestamp: new Date().toISOString(),
        });
        // Surface the rejection through the shared in-chat error surface —
        // the same <ChatError> a real backend compaction failure routes to,
        // so command errors look like every other error (and there's no
        // transient "Compacting…" pill flash for an instant rejection).
        pushChatError(sessionId, reason);
        clearBox();
        setPendingRefine(null);
        setEnhanceUndo(null); setEnhanceToast(null);
        if (ref.current && !opts?.keepDraft) ref.current.style.height = "0px";
        return true;
      }
      // Clear any stale finished pill so the new pill starts cleanly.
      useChatStore.getState().clearCompactionPill(sessionId);
      onSend(`[fleet:compaction]${t}`, undefined);
    } else {
      // A fresh non-compaction message dismisses a lingering done/failed
      // pill — the result was visible long enough to read; now make
      // room for the new turn.
      if (sessionId) {
        const pill = useChatStore.getState().sessions[sessionId]?.compactionPill;
        if (pill && pill.state !== "running") {
          useChatStore.getState().clearCompactionPill(sessionId);
        }
      }
      const refs = refsIn;
      let outText = t;
      if (refs.length) {
        const block = buildElementContextBlock(refs);
        outText = t ? `${block}\n\n${t}` : block;
      }
      onSend(outText, atts.length > 0 ? atts : undefined);
    }
    if (!opts?.keepDraft) {
      setValue(""); setAttachments([]); setElementRefs([]);
      if (ref.current) ref.current.style.height = "0px";
    }
    setPendingRefine(null);
    setEnhanceUndo(null); setEnhanceToast(null);
    return true;
  }, [onSend, tool, sessionId, model]);

  /* A typed message on its way out: app-owned commands, then the Fleet
   * refiner, then the send. The box's own message, or a queued one (`opts`)
   * which leaves the draft alone. False when it was held back. */
  // A queued message that didn't go out (held back, or its refine card
  // dismissed) goes back into the box, ahead of whatever was written since.
  const putBack = useCallback((text: string, atts: Attachment[], refs: ElementRef[] = []) => {
    setValue((v) => [text.trim(), v.trim()].filter(Boolean).join("\n\n"));
    setAttachments((a) => [...atts, ...a]);
    if (refs.length) setElementRefs((r) => [...refs, ...r]);
  }, []);

  const sendTyped = useCallback((text: string, atts: Attachment[], opts?: SendOpts): boolean => {
    const t = text.trim();
    if (!t && atts.length === 0 && (opts?.refs ?? elementRefsRef.current).length === 0) return false;
    if (disabled) return false;

    // /prompts is app-owned — open the picker or send a named prompt. Handled
    // before the Fleet refine branch so the command is never rewritten.
    if (t.split(/\s+/)[0] === "/prompts") {
      handlePromptsCommand(t);
      return true;
    }

    // /help is app-owned — open the help dialog. Handled before the Fleet
    // refine branch so it is never rewritten or sent to the agent.
    if (t.split(/\s+/)[0] === "/help") {
      handleHelpCommand();
      return true;
    }

    // Every other slash command bypasses the Fleet refiner: a command must
    // reach the CLI (passthrough) or its app-owned handler verbatim — never be
    // rewritten into prose. dispatchSend → handleSlashIntent decides local vs
    // passthrough. (Without this, "/code-review high --fix" — >8 chars with
    // whitespace — would be sent to enhancePrompt when Fleet is active.)
    if (t.startsWith("/")) return dispatchSend(t, atts, opts);

    if (!fleetActive) return dispatchSend(t, atts, opts);

    // Fleet path — refine, then either auto-send (no-op) or surface
    // the refine card. Short prompts (< 8 chars or one word) skip
    // the refine — they're commands like "ok", "stop", "y", "go on"
    // that the refiner would either no-op or over-engineer.
    const trivialPrompt = t.length < 8 || !/\s/.test(t);
    if (trivialPrompt) return dispatchSend(t, atts, opts);

    const snapshotAtts = atts;
    // Sent once the refiner answers. A queued message held back then goes
    // back into the box rather than being lost.
    const sendLater = (msg: string, msgAtts: Attachment[]) => {
      if (!dispatchSend(msg, msgAtts, opts) && opts?.keepDraft) putBack(msg, msgAtts, opts.refs);
    };
    setRefining(true);
    enhancePrompt(t, {
      sessionId: sessionId ?? null,
      projectPath: projectPath ?? undefined,
      tool: tool ?? null,
      model: model ?? null,
    })
      .then(result => {
        // Approximate per-call cost — Haiku one-shot ~$0.0005. Real
        // accounting can come from backend cost_usd later.
        if (sessionId) recordCost(sessionId, 0.0005);
        const refined = (result.enhanced || "").trim();
        if (result.no_op || !refined || refined === t) {
          // Refiner had nothing to add — send the original as-is.
          sendLater(t, snapshotAtts);
          return;
        }
        setPendingRefine({
          original: t,
          refined,
          rationale: result.rationale ?? null,
          attachments: snapshotAtts,
          opts,
        });
      })
      .catch(() => {
        // Refiner unreachable / errored — fail-soft: send original
        // so the user is never blocked by Fleet on a transient.
        sendLater(t, snapshotAtts);
      })
      .finally(() => setRefining(false));
    return true;
  }, [disabled, fleetActive, dispatchSend, putBack, projectPath, tool, model, sessionId, recordCost, handlePromptsCommand, handleHelpCommand]);

  /* ── submit ──
   * When Fleet co-pilot is active (agent session, not turned off),
   * the submit first runs the prompt through the Haiku-tier refiner.
   * If the refiner returns a meaningfully different version we stash
   * it in pendingRefine and the input slot flips to the refine card
   * — the user picks Send refined / Send original / Edit. On no_op
   * or any failure we fall straight through to the legacy send path
   * so Fleet is never in the way of getting a message out. */
  const submit = useCallback(() => {
    // Interactive question active → the composer answers it instead of
    // sending a chat message. Enter / Send submits the typed custom answer
    // (if any) or the picked option(s).
    if (askQuestion) {
      advanceAsk();
      return;
    }
    if (locked) return;
    if (streaming) {
      // Text while the agent works queues it; an empty box stops the turn.
      if (!askActive && !disabled && (value.trim() || attachments.length > 0 || elementRefs.length > 0)) {
        // A second message while one waits joins it, rather than replacing it.
        const refs = elementRefsRef.current;
        setQueued((q) => (q
          ? { text: [q.text.trim(), value.trim()].filter(Boolean).join("\n\n"), attachments: [...q.attachments, ...attachments], refs: [...q.refs, ...refs] }
          : { text: value, attachments, refs }));
        setValue("");
        setAttachments([]);
        elementRefsRef.current = [];
        setElementRefs([]);
        return;
      }
      onStop?.();
      return;
    }
    if (refining) return; // Already refining — ignore double-Enter
    if (pendingRefine) {
      // Refine card is on screen; treat Enter as "Send refined".
      dispatchSend(pendingRefine.refined, pendingRefine.attachments, pendingRefine.opts);
      return;
    }
    sendTyped(value, attachments);
  }, [value, disabled, streaming, locked, onStop, attachments, elementRefs, refining, pendingRefine, dispatchSend, askQuestion, askActive, advanceAsk, sendTyped]);



  /* Refine-card actions */
  const confirmRefined = useCallback(() => {
    if (!pendingRefine) return;
    dispatchSend(pendingRefine.refined, pendingRefine.attachments, pendingRefine.opts);
  }, [pendingRefine, dispatchSend]);

  const sendOriginal = useCallback(() => {
    if (!pendingRefine) return;
    dispatchSend(pendingRefine.original, pendingRefine.attachments, pendingRefine.opts);
  }, [pendingRefine, dispatchSend]);

  const editRefined = useCallback(() => {
    if (!pendingRefine) return;
    // A queued message being edited goes back into the box ahead of the draft
    // that was waiting there.
    if (pendingRefine.opts?.keepDraft) putBack(pendingRefine.refined, pendingRefine.attachments, pendingRefine.opts.refs);
    else {
      setValue(pendingRefine.refined);
      setAttachments(pendingRefine.attachments);
    }
    setPendingRefine(null);
    requestAnimationFrame(() => {
      ref.current?.focus();
      if (ref.current) {
        ref.current.style.height = "0px";
        ref.current.style.height = `${Math.min(220, ref.current.scrollHeight)}px`;
      }
    });
  }, [pendingRefine, putBack]);

  const cancelRefine = useCallback(() => {
    if (!pendingRefine) return;
    // Restore the user's draft so they can keep editing. Refine
    // ditched without sending. A queued message's refine goes back ahead of
    // the draft written since, with its chips.
    if (pendingRefine.opts?.keepDraft) putBack(pendingRefine.original, pendingRefine.attachments, pendingRefine.opts.refs);
    else {
      setValue(pendingRefine.original);
      setAttachments(pendingRefine.attachments);
    }
    setPendingRefine(null);
    requestAnimationFrame(() => {
      ref.current?.focus();
      if (ref.current) {
        ref.current.style.height = "0px";
        ref.current.style.height = `${Math.min(220, ref.current.scrollHeight)}px`;
      }
    });
  }, [pendingRefine, putBack]);

  // ── Fleet decision card → "Answer below" ──
  // The decision card (ask kind) dispatches a `fleet:focus-input`
  // event with the question text. We pre-fill the textarea with it
  // so the user can edit / append before sending. Same channel the
  // EmptyFleetWelcome cards use to deep-link into the input.
  // One composer takes it (takesComposerEvent): every pane's composer
  // listens, and each one that took it would focus itself and so move the
  // focused pane to whichever focused last.
  useEffect(() => {
    const handler = (e: Event) => {
      const detail = (e as CustomEvent<{ text?: string; sessionId?: string | null }>).detail;
      const text = detail?.text;
      if (typeof text !== "string") return;
      if (!takesComposerEvent(detail.sessionId, sessionId, paneIdx)) return;
      setValue(prev => prev ? `${prev}\n${text}` : text);
      requestAnimationFrame(() => {
        if (ref.current) {
          ref.current.focus();
          ref.current.style.height = "0px";
          ref.current.style.height = `${Math.min(220, ref.current.scrollHeight)}px`;
        }
      });
    };
    window.addEventListener("fleet:focus-input", handler);
    return () => window.removeEventListener("fleet:focus-input", handler);
  }, [sessionId, paneIdx]);

  /** Wand button handler — routes through the SAME WS bridge the
   *  chat itself uses, so the rewrite is produced by whatever CLI
   *  the session is wired to (Claude / Codex / Gemini). The flow:
   *
   *  1. wsManager.enhance() sends `[fleet:enhance-prompt]\n…` via WS
   *  2. backend strips the marker, runs the agent normally, but
   *     skips DB persist on both user prompt and assistant reply
   *  3. backend emits `enhance_done` with the rewrite text on stop
   *  4. ws-manager swallows the streaming events for the duration
   *     so they never appear in chat history; resolves a promise
   *     with the final text
   *
   *  Fail-soft: any error path keeps the user's draft intact and
   *  surfaces a "try again" toast.
   *
   *  None on a terminal-linked session: the rewrite would be an exchange in
   *  the user's own CLI conversation, which the terminal shows from then on.
   *  The menu row is off there and says why (`ENHANCE_UNAVAILABLE`), the
   *  shortcut does nothing, and the backend refuses one that comes all the
   *  same, in those words. */
  const handleEnhance = useCallback(async () => {
    const t = value.trim();
    if (!t || enhancing || disabled || streaming || locked || terminalLinked) return;
    if (!sessionId) {
      setEnhanceToast("No active session");
      return;
    }
    setEnhancing(true);
    setEnhanceToast(null);
    try {
      const rewrite = await wsManager.enhance(sessionId, t);
      const cleaned = rewrite.trim().replace(/^["'`]|["'`]$/g, "").trim();
      if (!cleaned || cleaned === "__NOOP__" || cleaned.toUpperCase() === "NO-OP") {
        setEnhanceToast("Looks good as is");
      } else if (cleaned === t) {
        setEnhanceToast("Looks good as is");
      } else {
        setEnhanceUndo(t);
        setValue(cleaned);
        // Re-grow the textarea to fit the rewrite.
        requestAnimationFrame(() => {
          if (ref.current) {
            ref.current.style.height = "0px";
            ref.current.style.height = `${Math.min(220, ref.current.scrollHeight)}px`;
          }
        });
      }
    } catch (err) {
      // Surface the actual failure rather than the misleading
      // "Looks good as is" — the user wants to know when the
      // CLI couldn't be reached or the request timed out. A refusal for a
      // terminal-linked session, whose row this composer still showed as
      // Fleetify's own, says why in the menu row's words: trying again
      // won't help.
      const msg = err instanceof Error ? err.message : "Enhance failed";
      setEnhanceToast(msg === ENHANCE_UNAVAILABLE
        ? ENHANCE_UNAVAILABLE
        : msg.includes("timed out") ? "Enhance timed out" : "Enhance unavailable, try again");
    } finally {
      setEnhancing(false);
    }
  }, [value, enhancing, disabled, streaming, locked, terminalLinked, sessionId]);

  /** Undo restores the pre-enhance draft. The chip auto-hides after
   *  6 s; the keyboard shortcut (⌘Z while focused on input) hits
   *  the same handler. */
  const handleUndoEnhance = useCallback(() => {
    if (!enhanceUndo) return;
    setValue(enhanceUndo);
    setEnhanceUndo(null);
    setEnhanceToast(null);
    requestAnimationFrame(() => {
      if (ref.current) {
        ref.current.style.height = "0px";
        ref.current.style.height = `${Math.min(220, ref.current.scrollHeight)}px`;
      }
    });
  }, [enhanceUndo]);

  // Auto-hide the Undo chip + toast after 6 s.
  useEffect(() => {
    if (!enhanceUndo && !enhanceToast) return;
    const t = setTimeout(() => {
      setEnhanceUndo(null);
      setEnhanceToast(null);
    }, 6000);
    return () => clearTimeout(t);
  }, [enhanceUndo, enhanceToast]);

  // Heal a stale permission_mode: if the session (or draft) is carrying a
  // mode id that doesn't exist for its current provider, snap it to the
  // provider's default. Covers existing sessions whose provider was switched
  // elsewhere and draft composers opened before this fix landed.
  // Uses `tool` (from props) directly so this effect can live before
  // chipDispatchTool's declaration. The `modes.some(...)` guard makes this
  // idempotent — no render loop.
  useEffect(() => {
    if (controlCenter) return;
    const cap = permissionCapabilityFor(providerTiles, tool ?? null);
    const modes = permissionModesFor(cap);
    if (modes.length === 0) return; // None capability (Perplexity) — leave as-is
    const current = permissionMode ?? "default";
    if (modes.some((m) => m.id === current)) return; // already valid — no-op
    const defaultMode = modes.find((m) => m.id === "default");
    const def = defaultMode ? defaultMode.id : modes[0]!.id;
    const store = useAppStore.getState();
    // Compose mode: effectiveSessionId is null and the "__composer__" virtual
    // session isn't in sessions[], so heal the composer field directly.
    if (!sessionId) {
      store.setComposerField({ permissionMode: def });
      return;
    }
    const sess = store.sessions.find((s) => s.id === sessionId);
    if (sess?.local_only) {
      store.setDraftField({ permission_mode: def });
      return;
    }
    store.updateSession(sessionId, { permission_mode: def });
    apiUpdateSession(sessionId, { permission_mode: def }).catch(() => {});
  }, [sessionId, tool, permissionMode, providerTiles, controlCenter]);

  /* ── drag & drop ── */
  const onDragOver  = useCallback((e: React.DragEvent) => { e.preventDefault(); setDragging(true); }, []);
  const onDragLeave = useCallback(() => setDragging(false), []);
  const onDrop      = useCallback((e: React.DragEvent) => {
    e.preventDefault(); setDragging(false);
    if (e.dataTransfer.files.length > 0) addFiles(e.dataTransfer.files);
  }, [addFiles]);

  // The turn ended with a message queued: it goes out through the usual path
  // (app commands, the Fleet refiner, the send) with its own chips, and
  // whatever was written since stays in the box. If it is held back (a
  // retired model), it goes back into the box, ahead of that draft.
  useEffect(() => {
    if (streaming || !queued) return;
    setQueued(null);
    const draft = valueRef.current;
    const draftAtts = attachmentsRef.current;
    const draftRefs = elementRefsRef.current;
    const sent = sendTyped(queued.text, queued.attachments, { refs: queued.refs, keepDraft: true });
    if (sent) {
      // an app command clears the box as it runs: the draft comes back
      setValue(draft); setAttachments(draftAtts); setElementRefs(draftRefs);
      return;
    }
    putBack(queued.text, queued.attachments, queued.refs);
  }, [streaming, queued, sendTyped, putBack]);

  /* ── derived ── */
  const hasText    = value.trim().length > 0;
  // While a question is active the Send button answers it: enabled when an
  // option is picked OR the user typed a custom answer.
  const canSend    = askActive
    ? (askAnyPicked || hasText) && !streaming
    : (hasText || attachments.length > 0 || elementRefs.length > 0) && !disabled && !streaming && !locked;
  // Something written while the agent works: Send queues it.
  const canQueue   = streaming && !askActive && !disabled && !locked && (hasText || attachments.length > 0 || elementRefs.length > 0);
  const chipsShown = !askActive && (attachments.length > 0 || elementRefs.length > 0 || !!queued);
  // Resolve the chip face (provider icon + label) via the shared resolver
  // against the SAME groups the dropdown uses — identical logic to the
  // SessionToolbar chip, so the two never disagree. `fmtModel` remains the
  // last-resort label for ids not present in any group (rare cold-start).
  const { dispatchTool: chipDispatchTool, label: chipLabel } = resolveModelChip(
    pickerGroups,
    tool ?? "claude-code",
    model ?? null,
  );
  // The permission modes this agent has, and switching between them (the
  // picker, and Shift+Tab in the text field, which skips modes still turned
  // off in Settings).
  const permModes = controlCenter ? [] : permissionModesFor(permissionCapabilityFor(providerTiles, chipDispatchTool));
  const currentMode = permModes.some((m) => m.id === permissionMode)
    ? (permissionMode as string)
    : (permModes.find((m) => m.id === "default")?.id ?? permModes[0]?.id ?? "");
  const pickMode = (m: string) => {
    const store = useAppStore.getState();
    // Compose mode: sessionId is null + the virtual session isn't
    // in sessions[], so write straight to the composer.
    if (!sessionId) { store.setComposerField({ permissionMode: m }); return; }
    const session = store.sessions.find(s => s.id === sessionId);
    if (session?.local_only) {
      store.setDraftField({ permission_mode: m });
      return;
    }
    store.updateSession(sessionId, { permission_mode: m });
    apiUpdateSession(sessionId, { permission_mode: m }).catch(() => {});
  };
  // The current model's effort ladder (the catalog's levels; `xhigh` is the
  // session's `extra_high`), for stepping it with the scroll wheel.
  const effortLadder = useMemo<Effort[]>(() => {
    if (!model) return [];
    const groups = pickerGroups as Array<{ id: string; models: Array<{ id: string; effort?: { kind: string; levels?: string[] } }> }>;
    const own = groups.find((g) => resolveDispatchTool(g.id) === tool && g.models.some((m) => m.id === model));
    const found = (own ?? groups.find((g) => g.models.some((m) => m.id === model)))?.models.find((m) => m.id === model);
    const eff = found?.effort;
    const levels = eff && (eff.kind === "levels" || eff.kind === "thinking_level") ? eff.levels ?? [] : [];
    return levels.map((l) => (l === "xhigh" ? "extra_high" : l)).filter((l): l is Effort => l !== "ultra_code" && EFFORTS.some((e) => e.id === l));
  }, [pickerGroups, model, tool]);
  const stepEffort = (dir: 1 | -1) => {
    if (effortLadder.length < 2) return;
    const at = effortLadder.indexOf(effort);
    const next = effortLadder[Math.max(0, Math.min(effortLadder.length - 1, (at < 0 ? 0 : at) + dir))]!;
    if (next !== effort) setEffort(next);
  };
  // From the + menu: type an @ at the caret (the file picker opens), or
  // start a / command (the command list opens).
  const mentionFile = () => {
    const ta = ref.current;
    const caret = ta?.selectionStart ?? value.length;
    const before = value.slice(0, caret);
    const pad = before && !/\s$/.test(before) ? " " : "";
    const next = `${before}${pad}@${value.slice(caret)}`;
    const pos = caret + pad.length + 1;
    setValue(next);
    requestAnimationFrame(() => {
      if (!ref.current) return;
      ref.current.focus();
      ref.current.setSelectionRange(pos, pos);
      checkMentionState(next, pos);
    });
  };
  const startCommand = () => {
    const next = value.trim() ? value : "/";
    setValue(next);
    requestAnimationFrame(() => {
      if (!ref.current) return;
      ref.current.focus();
      ref.current.setSelectionRange(next.length, next.length);
      checkSlashState(next, next.length);
    });
  };
  const cycleMode = () => {
    const allowed = useBypassPermissions.getState().allowed;
    // A server's policy caps it too: the modes it doesn't allow are skipped.
    const usable = permModes.filter((m) => modeAllowed(m.id, allowed) && (runCap?.allowed(m.id) ?? true));
    if (usable.length < 2) return;
    const at = usable.findIndex((m) => m.id === currentMode);
    pickMode(usable[(at + 1) % usable.length]!.id);
  };
  // Running out of room: offer to compact, the one thing that helps.
  const usage = useUsage(sessionId ?? null, contextUsedTokens, contextMaxTokens, contextPercent);

  // ── The presence: what the agent is doing, said in its own short words ──
  // While a turn runs: the tool it is on (or thinking / writing). A string,
  // so the store selector stays stable.
  const liveLine = useChatStore((st) => {
    const ses = sessionId ? st.sessions[sessionId] : undefined;
    if (!ses || !ses.isStreaming) return null;
    const done = new Set(ses.contentSoFar.filter((b) => b.type === "tool_use").map((b) => (b as { tool_id: string }).tool_id));
    const running = Object.entries(ses.activeToolCalls).filter(([id]) => !done.has(id));
    const cur = running.at(-1)?.[1] as { name: string; input?: Record<string, unknown> } | undefined;
    if (cur) {
      // An attached server's tool names the server, whatever it runs there.
      const cmd = typeof cur.input?.command === "string" && !parseServerTool(cur.name) ? shellCommandLine(cur.input.command) : "";
      if (cmd) return `work|Running ${cmd}`;
      const v = liveVerb(cur.name, cur.input, serverName);
      return `work|${v.charAt(0).toUpperCase()}${v.slice(1)}`;
    }
    return ses.contentSoFar.some((b) => b.type === "text") ? "think|Writing the answer…" : "think|Thinking…";
  });
  // Each key the user presses stirs it.
  const [presencePulse, setPresencePulse] = useState(0);
  useEffect(() => { if (value) setPresencePulse((n) => n + 1); }, [value]);
  // A turn that just ended: it says how long it took, for a little while.
  const [doneLine, setDoneLine] = useState<string | null>(null);
  const turnStartRef = useRef<number | null>(null);
  useEffect(() => {
    if (streaming) { turnStartRef.current = Date.now(); setDoneLine(null); return; }
    if (turnStartRef.current == null) return;
    const ms = Date.now() - turnStartRef.current;
    turnStartRef.current = null;
    setDoneLine(`Done in ${fmtDuration(ms)}`);
    const t = window.setTimeout(() => setDoneLine(null), 5000);
    return () => window.clearTimeout(t);
  }, [streaming]);
  const workFolder = projectPath ? folderName(projectPath) : null;
  // After a turn it says something about that turn (its question, a failure,
  // the files it changed); before any turn, it asks what we're working on.
  const sessionMsgs = useChatStore((st) => (sessionId ? st.sessions[sessionId]?.messages : undefined));
  const followUp = useMemo(() => followUpLine(sessionMsgs as unknown as Parameters<typeof followUpLine>[0]), [sessionMsgs]);
  let presenceState: PresenceState = "idle";
  let voice = followUp ?? (controlCenter ? "What should the fleet work on?" : workFolder ? `What are we working on in ${workFolder}?` : "What are we working on?");
  if (permissionRequest) {
    presenceState = "ask";
    voice = "Or tell me what to do instead";
  } else if (askActive) {
    presenceState = "ask"; voice = "I have a question for you.";
  } else if (streaming) {
    const [k, t] = (liveLine ?? "think|Thinking…").split("|") as [PresenceState, string];
    presenceState = k;
    voice = t;
  } else if (hasText) {
    presenceState = "listen";
  } else if (doneLine) {
    presenceState = "done"; voice = followUp ? `${doneLine} · ${followUp}` : `${doneLine}. What's next?`;
  }
  // It speaks where you write: the field's placeholder is its line, unless the
  // parent has something more specific to say (another agent to message).
  const speaksInField = !placeholder || /^(Send a message|Describe a task|Approve or deny|Respond above|Review the plan)/.test(placeholder);
  const presenceNode = (
    <Presence
      state={presenceState}
      pulse={presencePulse}
      open={presenceOpen}
      onClick={() => { setOpenDrop(null); setPresenceOpen((v) => !v); }}
      label="The agent: what it's doing and has done"
    />
  );
  // Compact goes out as the command itself, at once; what the user was
  // writing stays in the box.
  const compactNow = () => {
    const draft = value;
    const atts = attachments;
    const refs = elementRefsRef.current;
    // the element chips stay with the draft, not with the command
    elementRefsRef.current = [];
    dispatchSend("/compact", []);
    elementRefsRef.current = refs;
    setValue(draft); setAttachments(atts); setElementRefs(refs);
  };
  const baseModelLabel = model && chipLabel === model ? fmtModel(model, tool) : chipLabel;
  // Auto: show what the last turn was routed to and the effort it really ran
  // with, which can be below the one picked (Haiku takes none, Codex tops out
  // at High, Claude runs Ultracode as Max).
  const routed = useUsageStore((s) => (sessionId && tool === "auto" ? s.routed[sessionId] : undefined));
  const routedChip = routed ? resolveModelChip(pickerGroups, routed.agent, routed.model) : null;
  const routedModelLabel = routed && routedChip
    ? (routedChip.label === routed.model ? fmtModel(routed.model, routed.agent) : routedChip.label)
    : null;
  const routedEffortText = routed ? (routed.effort ? effortLabel(routed.effort as Effort) : "Default") : undefined;
  const modelLabel = routedModelLabel ? `Auto → ${routedModelLabel}` : baseModelLabel;
  const routedTitle = routed && routedModelLabel
    ? `Auto routed the last message to ${routedModelLabel} (${routed.agent}), effort ${routedEffortText}` +
      (routed.requested && routed.requested !== routed.effort ? ` (asked: ${effortLabel(routed.requested as Effort)})` : "")
    : undefined;

  // The branch strip: one quiet line under the box — where the message runs
  // (branch, worktree, changes) and what to do with it (Review, Create PR).
  // The identity line's left part: who it is and how it runs.
  const identity = hideModel ? null : (
    <button
      type="button"
      data-model-trigger="1"
      className="cz-who"
      onMouseDown={(e) => e.preventDefault()}
      onClick={() => { setPresenceOpen(false); setOpenDrop((d) => (d === "model" ? null : "model")); }}
      title="Model, effort, permissions and usage"
    >
      <span className="cz-who__strong">{modelLabel}</span>
      <span>{routedEffortText ?? effortLabel(effort)}</span>
      {!controlCenter && permModes.length > 1 && <><span className="cz-who__dot">·</span><span>{MODE_WORD[currentMode] ?? permModes.find((m) => m.id === currentMode)?.label}</span></>}
      {!controlCenter && usage.known && <><span className="cz-who__dot">·</span><UsageRing peak={usage.peak} limited={usage.limited} size={11} /><span>{usage.peak}%</span></>}
    </button>
  );
  const branchStrip = hideBranchStrip ? null : (
    <BranchStrip
      projectPath={worktreePath || projectPath}
      sourcePath={projectPath}
      tool={tool}
      controlCenter={controlCenter}
      sessionId={sessionId}
      sessionTitle={sessionTitle}
      plannedBranch={sessionId && !terminalLinked ? computeBranchName(sessionTitle, sessionId, projectPath) : null}
      terminalLinked={terminalLinked}
      isWorktree={!!worktreePath}
      onResolveConflicts={(p) => onSend(p)}
      permissionMode={permissionMode}
    />
  );

  return (
    <div style={{ flexShrink: 0, padding: "0 16px 16px" }} ref={wrapperRef}>
      <div data-tour="chat-input" data-composer-surface="" style={{ maxWidth: "var(--chat-col, 900px)", margin: "0 auto", position: "relative" }}>

        {/* @ mention popup — file search */}
        {mentionOpen && projectPath && (
          <FileMentionPopup
            query={mentionQuery} results={mentionResults}
            loading={mentionLoading} activeIndex={mentionIndex}
            onHover={setMentionIndex} onPick={pickMention}
          />
        )}

        {/* @ mention popup — agent + folder picker */}
        {agentMentionOpen && filteredAgents.length > 0 && (
          <div style={{
            position: "absolute", bottom: "calc(100% + 6px)", left: 0,
            minWidth: 260, maxWidth: 340, zIndex: 50,
            background: "var(--popover)", border: "1px solid var(--c-brd)",
            borderRadius: 9, padding: "3px 0",
            boxShadow: "0 16px 40px rgba(0,0,0,0.55)",
          }}>
            {/* ── Agents section ── */}
            {filteredAgents.some(a => (a.kind ?? "agent") === "agent") && (
              <>
                <div style={{ padding: "5px 10px 3px", fontSize: 10.5, color: "var(--c-dim)", fontWeight: 500 }}>
                  Agents
                </div>
                {filteredAgents.filter(a => (a.kind ?? "agent") === "agent").map((agent) => {
                  const globalIdx = filteredAgents.indexOf(agent);
                  const st = agent.status;
                  const isRunning  = st === "running";
                  const isWaiting  = st === "waiting";
                  const isStarting = st === "starting";
                  const isSelected = globalIdx === agentMentionIndex;
                  const projectFolder = folderName(agent.project_path) ?? "";
                  return (
                    <button key={agent.id}
                      onClick={() => pickAgentMention(agent)}
                      onMouseEnter={() => setAgentMentionIndex(globalIdx)}
                      style={{
                        display: "flex", alignItems: "center", gap: 8, width: "100%",
                        padding: "5px 10px", border: "none", cursor: "pointer", textAlign: "left",
                        background: isSelected ? "var(--c-srf)" : "none",
                      }}
                    >
                      {/* Status indicator */}
                      <span style={{ width: 14, height: 14, flexShrink: 0, display: "flex", alignItems: "center", justifyContent: "center" }}>
                        {isRunning ? (
                          <span style={{ display: "flex", gap: 2 }}>
                            {[0,1,2].map(j => (
                              <span key={j} style={{ width: 3, height: 3, borderRadius: "50%", background: "var(--c-high)", display: "block", animation: `dot-seq 1.4s ease-in-out ${j*0.22}s infinite` }} />
                            ))}
                          </span>
                        ) : isWaiting ? (
                          <span style={{ display: "flex", gap: 2 }}>
                            {[0,1].map(j => (
                              <span key={j} style={{ width: 2.5, height: 7, borderRadius: 2, background: "#fb923c", display: "block", animation: `pause-bar 1.8s ease-in-out ${j*0.25}s infinite`, transformOrigin: "center" }} />
                            ))}
                          </span>
                        ) : isStarting ? (
                          <svg width="10" height="10" viewBox="0 0 10 10" fill="none" style={{ flexShrink: 0 }}>
                            <circle cx="5" cy="5" r="3.5" stroke="rgba(var(--fg-rgb),0.45)" strokeWidth="1.5" strokeDasharray="3 2" strokeLinecap="round" style={{ transformOrigin: "5px 5px", animation: "ring-spin 1.2s linear infinite" }} />
                          </svg>
                        ) : (
                          <svg width="10" height="10" viewBox="0 0 10 10" fill="none" style={{ flexShrink: 0 }}>
                            <circle cx="5" cy="5" r="3.5" stroke="rgba(var(--fg-rgb),0.22)" strokeWidth="1.4" strokeDasharray="2.5 2.5" strokeLinecap="round" style={{ transform: "rotate(-90deg)", transformOrigin: "5px 5px" }} />
                          </svg>
                        )}
                      </span>

                      {/* Agent name */}
                      <span style={{ flex: 1, fontSize: 12.5, fontWeight: 500, color: "var(--c-high)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {agent.name}
                      </span>

                      {/* Right: folder name OR enter hint */}
                      {isSelected ? (
                        <span style={{ fontSize: 9, color: "var(--c-dim)", flexShrink: 0, opacity: 0.7 }}>↵</span>
                      ) : projectFolder ? (
                        <span style={{ fontSize: 10.5, color: "var(--c-ghost)", flexShrink: 0, maxWidth: 80, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {projectFolder}
                        </span>
                      ) : (
                        <span style={{ fontSize: 11, color: "var(--c-ghost)", flexShrink: 0 }}>
                          {isRunning ? "running" : isWaiting ? "waiting" : isStarting ? "starting" : "idle"}
                        </span>
                      )}
                    </button>
                  );
                })}
              </>
            )}

            {/* ── Folders section ── */}
            {filteredAgents.some(a => a.kind === "folder") && (
              <>
                {filteredAgents.some(a => (a.kind ?? "agent") === "agent") && (
                  <div style={{ height: 1, background: "var(--c-brd)", margin: "3px 0", opacity: 0.6 }} />
                )}
                <div style={{ padding: "5px 10px 3px", fontSize: 10.5, color: "var(--c-dim)", fontWeight: 500 }}>
                  Folders
                </div>
                {filteredAgents.filter(a => a.kind === "folder").map((folder) => {
                  const globalIdx = filteredAgents.indexOf(folder);
                  const isSelected = globalIdx === agentMentionIndex;
                  return (
                    <button key={folder.id}
                      onClick={() => pickAgentMention(folder)}
                      onMouseEnter={() => setAgentMentionIndex(globalIdx)}
                      style={{
                        display: "flex", alignItems: "center", gap: 8, width: "100%",
                        padding: "5px 10px", border: "none", cursor: "pointer", textAlign: "left",
                        background: isSelected ? "var(--c-srf)" : "none",
                      }}
                    >
                      <span style={{ width: 14, height: 14, flexShrink: 0, display: "flex", alignItems: "center", justifyContent: "center", color: "var(--c-ghost)" }}>
                        <FolderOpen size={11} />
                      </span>
                      <span style={{ flex: 1, fontSize: 12.5, fontWeight: 500, color: "var(--c-high)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {folder.name}
                      </span>
                      {isSelected ? (
                        <span style={{ fontSize: 9, color: "var(--c-dim)", flexShrink: 0, opacity: 0.7 }}>↵</span>
                      ) : (
                        <span style={{ fontSize: 10.5, color: "var(--c-ghost)", flexShrink: 0, maxWidth: 140, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {folder.project_path}
                        </span>
                      )}
                    </button>
                  );
                })}
              </>
            )}

            <div style={{ height: 3 }} />
          </div>
        )}

        {/* / slash command popup */}
        {slashOpen && slashFiltered.length > 0 && (
          <div style={{
            position: "absolute", bottom: "calc(100% + 6px)", left: 0,
            minWidth: 270, zIndex: 50,
            background: "var(--popover)", border: "1px solid var(--c-brd)",
            borderRadius: 9, padding: "3px 0",
            boxShadow: "0 16px 40px rgba(0,0,0,0.5)",
          }}>
            <div style={{ padding: "5px 10px 3px", fontSize: 10.5, color: "var(--c-dim)", fontWeight: 500 }}>
              Commands
            </div>
            {/* Scrollable list — capped height so a long command list stays
                on-screen; the active row is scrolled into view by the effect
                above as ArrowUp/ArrowDown move the selection. */}
            <div ref={slashListRef} style={{ maxHeight: 264, overflowY: "auto", position: "relative" }}>
              {slashFiltered.map((c, i) => (
                <button key={c.cmd} onClick={() => pickSlash(c.cmd)}
                  ref={i === slashIndex ? activeSlashItemRef : undefined}
                  onMouseEnter={() => setSlashIndex(i)}
                  style={{
                    display: "flex", alignItems: "baseline", gap: 10, width: "100%",
                    padding: "5px 10px", border: "none", cursor: "pointer", textAlign: "left",
                    background: i === slashIndex ? "var(--c-srf)" : "none",
                  }}>
                  <span style={{ fontSize: 12.5, fontWeight: 500, color: "var(--c-high)", fontFamily: "'SF Mono','Menlo','Consolas',monospace", flexShrink: 0 }}>
                    {c.cmd}
                  </span>
                  <span style={{ fontSize: 11.5, color: "var(--c-dim)" }}>{c.desc}</span>
                </button>
              ))}
              <div style={{ height: 3 }} />
            </div>
          </div>
        )}

        {/* Model + Effort dropdown — the shared three-column
            UnifiedModelPicker. Rendered HERE as a child of the compose
            wrapper (the maxWidth:900, position:relative box) — NOT next to
            the model button — so it opens far-LEFT and ABOVE the textarea,
            using the same `left:0; bottom:calc(100%+6px)` anchor as the
            @mention / slash popups above. Picking a cross-provider model
            PATCHes the session's tool so the toolbar logo flips to match. */}
        {presenceOpen && (
          <PresenceCard
            sessionId={sessionId ?? null}
            state={presenceState}
            status={voice}
            who={modelLabel}
            where={workFolder}
            ctxPct={usage.hasCtx ? usage.ctxPct : null}
            totals={_sessionUsage}
            onAsk={(t) => { setValue(t); requestAnimationFrame(() => { ref.current?.focus(); const n = t.length; ref.current?.setSelectionRange(n, n); }); }}
            onClose={() => setPresenceOpen(false)}
          />
        )}
        {openDrop === "model" && (
          <RunPanel
            tool={tool ?? "claude-code"}
            model={model ?? null}
            effort={effort as UMEffort}
            groups={pickerGroups}
            providerLock={terminalLinked ? PROVIDER_LOCKED : undefined}
            onPickModel={(groupId, modelId) => {
              trackModelSelected(sessionId, {
                provider: groupId === "auto" ? "auto" : resolveDispatchTool(groupId),
                model: modelId,
                previousProvider: tool ?? null,
                previousModel: model ?? null,
              });
              if (groupId === "auto") {
                // Auto is Fleet-owned: the backend routes via Fleet's own Not
                // Diamond key (.env), independent of the user's Settings →
                // Routers config. Just pin the routing sentinel.
                if (sessionId) {
                  registerConfigPatch(sessionId, apiUpdateSession(sessionId, { tool: "auto", model_name: "auto" }));
                  useAppStore.getState().updateSession(sessionId, { tool: "auto", model_name: "auto" });
                } else {
                  useAppStore.getState().setComposerField({ tool: "auto", modelName: "auto" });
                }
                return;
              }
              const dispatchTool = resolveDispatchTool(groupId);
              const tid = dispatchTool as import("@/types/session").AgentTool;
              if (sessionId) {
                // Active session: change tool + model (cross-provider) or
                // just model (same-provider). `onModelChange` covers the
                // same-provider path via the parent's handleModelChange.
                if (dispatchTool !== tool) {
                  // Cross-provider: snap permission_mode to the new provider's
                  // default and clear sandbox so stale values from the old
                  // provider don't leak through.
                  const cap = permissionCapabilityFor(providerTiles, dispatchTool);
                  const patch = { tool: tid, model_name: modelId, permission_mode: defaultPermissionMode(cap), sandbox: null as string | null };
                  registerConfigPatch(sessionId, apiUpdateSession(sessionId, patch));
                  useAppStore.getState().updateSession(sessionId, patch);
                } else {
                  onModelChange?.(modelId);
                }
              } else {
                // Composer / Control Center — no session row exists yet.
                // Write the pick into the open composer so `commitComposer`
                // creates the new session with the right (tool, model)
                // pair. Snap permission + clear sandbox for the new provider.
                const cap = permissionCapabilityFor(providerTiles, dispatchTool);
                useAppStore.getState().setComposerField({ tool: tid, modelName: modelId, permissionMode: defaultPermissionMode(cap), sandbox: null });
              }
            }}
            onPickEffort={(e) => setEffort(e)}
            onClose={() => setOpenDrop(null)}
            modes={!controlCenter ? permModes : undefined}
            mode={currentMode}
            onPickMode={pickMode}
            modeCap={runCap}
            usageInfo={!controlCenter ? usage : undefined}
            usage={!controlCenter && usage.known ? (
              <UsageRows sessionId={sessionId ?? null} used={contextUsedTokens} max={contextMaxTokens} fraction={contextPercent}
                onCompact={sessionId && !streaming && !askActive ? () => { compactNow(); setOpenDrop(null); } : undefined} />
            ) : undefined}
          />
        )}


        {/* Hidden file input */}
        <input ref={fileRef} type="file" multiple
          accept="image/*,.pdf,.txt,.md,.json,.csv,.py,.js,.ts,.jsx,.tsx,.html,.css,.yaml,.yml"
          style={{ display: "none" }}
          onChange={e => { if (e.target.files) addFiles(e.target.files); e.target.value = ""; }}
        />

        {/* ── Slot above ──
            Caller-provided content (e.g. permission card) rendered as
            part of the input cluster so it visually attaches to the
            box below. */}
        <PromptsPicker
          open={promptsOpen}
          onClose={() => setPromptsOpen(false)}
          onPick={(p) => { setPromptsOpen(false); onSend(p.body); }}
        />

        <HelpDialog open={helpOpen} onClose={() => setHelpOpen(false)} tool={tool} sessionId={sessionId} />

        {slotAbove}

        {/* ── Fleet refine card ──
            Shown after the Haiku-tier refiner has rewritten the
            user's prompt and we're waiting for the user to choose
            Send refined / Send original / Edit. The original card
            visually attaches to the chat input below by sharing the
            same width + sitting flush. */}
        {pendingRefine && (
          <div style={{
            marginBottom: 8,
            padding: "10px 12px",
            background: "var(--c-srf)",
            border: "1px solid var(--c-brd)",
            borderRadius: 9,
            display: "flex", flexDirection: "column", gap: 8,
            animation: "fleet-pane-in 0.18s cubic-bezier(0.22, 1, 0.36, 1) both",
          }}>
            {/* Header row */}
            <div style={{
              display: "flex", alignItems: "center", gap: 6,
              fontSize: 11.5, fontWeight: 600,
              color: "var(--c-low)",
            }}>
              <span style={{
                fontFamily: "'Geist Variable', 'Geist', system-ui, sans-serif",
                fontSize: 11, fontWeight: 700,
                letterSpacing: "-0.005em",
                color: "var(--c-high)",
              }}>Fleet</span>
              <span style={{ color: "var(--c-dim)" }}>refined your prompt</span>
              <div style={{ flex: 1 }} />
              <button
                onClick={cancelRefine}
                title="Discard refine"
                style={{
                  width: 18, height: 18, borderRadius: 4,
                  display: "inline-flex", alignItems: "center", justifyContent: "center",
                  background: "none", border: "none", cursor: "pointer",
                  color: "var(--c-ghost)",
                }}
                onMouseEnter={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-med)"; }}
                onMouseLeave={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-ghost)"; }}
              >
                <X size={11} />
              </button>
            </div>

            {/* Original */}
            <div style={{ display: "flex", flexDirection: "column", gap: 3 }}>
              <span style={{
                fontSize: 10, fontWeight: 600,
                color: "var(--c-ghost)",
                letterSpacing: "0.05em", textTransform: "uppercase",
              }}>Original</span>
              <div style={{
                fontSize: 12.5, lineHeight: 1.45,
                color: "var(--c-dim)",
                whiteSpace: "pre-wrap", wordBreak: "break-word",
              }}>
                {pendingRefine.original}
              </div>
            </div>

            {/* Refined */}
            <div style={{ display: "flex", flexDirection: "column", gap: 3 }}>
              <span style={{
                fontSize: 10, fontWeight: 600,
                color: "var(--c-ghost)",
                letterSpacing: "0.05em", textTransform: "uppercase",
              }}>Refined</span>
              <div style={{
                fontSize: 13, lineHeight: 1.5,
                color: "var(--c-high)",
                whiteSpace: "pre-wrap", wordBreak: "break-word",
              }}>
                {pendingRefine.refined}
              </div>
              {pendingRefine.rationale && (
                <span style={{
                  fontSize: 11, color: "var(--c-ghost)",
                  marginTop: 2,
                }}>
                  ↳ {pendingRefine.rationale}
                </span>
              )}
            </div>

            {/* Actions */}
            <div style={{
              display: "flex", alignItems: "center", gap: 6,
              marginTop: 2,
            }}>
              <button
                onClick={confirmRefined}
                style={{
                  padding: "5px 11px", borderRadius: 6,
                  fontSize: 12, fontWeight: 600,
                  color: "var(--c-high)",
                  background: "var(--c-srf2)",
                  border: "1px solid var(--c-brd2)",
                  cursor: "pointer", fontFamily: "inherit",
                  transition: "background 0.1s, border-color 0.1s",
                }}
                onMouseEnter={e => {
                  (e.currentTarget as HTMLElement).style.background = "var(--c-brd)";
                }}
                onMouseLeave={e => {
                  (e.currentTarget as HTMLElement).style.background = "var(--c-srf2)";
                }}
              >
                Send refined
              </button>
              <button
                onClick={sendOriginal}
                style={{
                  padding: "5px 11px", borderRadius: 6,
                  fontSize: 12, fontWeight: 500,
                  color: "var(--c-med)",
                  background: "transparent",
                  border: "1px solid var(--c-brd)",
                  cursor: "pointer", fontFamily: "inherit",
                  transition: "background 0.1s, color 0.1s",
                }}
                onMouseEnter={e => {
                  (e.currentTarget as HTMLElement).style.color = "var(--c-high)";
                  (e.currentTarget as HTMLElement).style.background = "var(--c-srf)";
                }}
                onMouseLeave={e => {
                  (e.currentTarget as HTMLElement).style.color = "var(--c-med)";
                  (e.currentTarget as HTMLElement).style.background = "transparent";
                }}
              >
                Send original
              </button>
              <button
                onClick={editRefined}
                style={{
                  padding: "5px 11px", borderRadius: 6,
                  fontSize: 12, fontWeight: 500,
                  color: "var(--c-med)",
                  background: "transparent",
                  border: "1px solid var(--c-brd)",
                  cursor: "pointer", fontFamily: "inherit",
                  transition: "background 0.1s, color 0.1s",
                }}
                onMouseEnter={e => {
                  (e.currentTarget as HTMLElement).style.color = "var(--c-high)";
                  (e.currentTarget as HTMLElement).style.background = "var(--c-srf)";
                }}
                onMouseLeave={e => {
                  (e.currentTarget as HTMLElement).style.color = "var(--c-med)";
                  (e.currentTarget as HTMLElement).style.background = "transparent";
                }}
              >
                Edit
              </button>
              <div style={{ flex: 1 }} />
              <button
                onClick={() => { if (sessionId) useFleetStore.getState().setMode(sessionId, "manual"); cancelRefine(); }}
                title="Turn Fleet off for this session"
                style={{
                  padding: "4px 9px", borderRadius: 5,
                  fontSize: 11, fontWeight: 500,
                  color: "var(--c-ghost)",
                  background: "transparent",
                  border: "none",
                  cursor: "pointer", fontFamily: "inherit",
                  transition: "color 0.1s",
                }}
                onMouseEnter={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-med)"; }}
                onMouseLeave={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-ghost)"; }}
              >
                Turn off for this session
              </button>
            </div>
          </div>
        )}

        {/* SessionSetupStrip removed — config now lives in the
            SessionBriefing canvas (chat-view) shown for new sessions
            instead of an empty chat with chips above. */}

        {/* ── Branch strip — sits above the input when we're on a
              feature branch. Prefers the worktree path so we read
              the agent's fleet/<slug>-<id> branch, not the source
              repo's HEAD. The wrapper adds breathing room between
              the strip and the textarea — without it the strip's
              border kissed the input's top edge and the two read
              as one cramped block. */}


        {/* ── One card ── the box, and under it in the same frame the tray
            with where the work runs (branch, changes) and what to do with it.
            The tray sits outside .ci-box on purpose: the box's frosted glass
            (backdrop-filter) would trap the tray's fixed-position dialogs. */}
        <div className={`ci-unit${branchStrip || identity ? " has-tray" : ""}`} data-presence={presenceState}>
        {/* ── Main box ── */}
        <div
          onDragOver={onDragOver} onDragLeave={onDragLeave} onDrop={onDrop}
          className="ci-box" /* frosted glass over the app's light (globals.css); the ultracode rainbow border was removed */
          data-focused={focused ? "" : undefined}
          data-live={streaming && !askActive ? "" : undefined}
          data-dragging={dragging ? "" : undefined}
          style={{
            // Corners, border and depth: .ci-box in globals.css (rest, hover,
            // focused, dragging).
            position: "relative",
            // While enhancing, the animated stroke is the SVG overlay rendered
            // as the box's last child.
            background: "var(--chat-input-bg)",
            // visible (was hidden) — the toolbar now lives INSIDE this card,
            // and its model / permission / MCP popovers open UPWARD. With
            // overflow:hidden they'd be clipped by the card's top edge. The
            // rounded corners are still clipped by border-radius on the
            // background itself; only the escaping popovers need to overflow.
            overflow: "visible",
            // No opacity dim when locked — that made the input look
            // visually disconnected from the permission card stacked
            // above it (one bright, one washed out). The placeholder
            // text + textarea disabled attribute already communicate
            // "you can't type now"; we don't need a global dim.
            pointerEvents: locked ? "none" : undefined,
          }}
        >
          {headSlot && <div ref={headSlot} className="ci-head-slot" />}

          {/* Context: what goes with the message (files, pictures, page
              elements), each a chip you can take back out. */}
          {chipsShown && (
            <div className="cz-chips">
              {attachments.map(att => att.preview ? (
                <span key={att.id} className="cz-chip cz-chip--image" title={att.name}>
                  <img src={att.preview} alt={att.name} />
                  <button type="button" className="cz-chip__x" aria-label={`Remove ${att.name}`} onClick={() => removeAttachment(att.id)}>
                    <X size={10} strokeWidth={2.2} />
                  </button>
                </span>
              ) : (
                <span key={att.id} className="cz-chip" title={att.name}>
                  <FileText size={13} strokeWidth={1.8} className="cz-chip__icon" />
                  <span className="cz-chip__name">{att.name}</span>
                  <button type="button" className="cz-chip__x" aria-label={`Remove ${att.name}`} onClick={() => removeAttachment(att.id)}>
                    <X size={11} strokeWidth={2} />
                  </button>
                </span>
              ))}
              {queued && (
                <span className="cz-chip cz-chip--queued">
                  <Clock3 size={12} strokeWidth={2} className="cz-chip__icon" />
                  <button
                    type="button"
                    className="cz-chip__name cz-chip__btn"
                    title={`Queued, sends when this turn ends:\n${queued.text}\n\nClick to edit`}
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => {
                      setValue((v) => (v.trim() ? `${queued.text}\n${v}` : queued.text));
                      setAttachments((a) => [...queued.attachments, ...a]);
                      setElementRefs((r) => [...queued.refs, ...r]);
                      setQueued(null);
                      ref.current?.focus();
                    }}
                  >
                    <span className="cz-chip__tag">Queued</span>{queued.text.trim().replace(/\s+/g, " ") || `${queued.attachments.length} file${queued.attachments.length === 1 ? "" : "s"}`}
                  </button>
                  <button type="button" className="cz-chip__x" aria-label="Drop the queued message" onClick={() => setQueued(null)}>
                    <X size={11} strokeWidth={2} />
                  </button>
                </span>
              )}
              {elementRefs.map((r) => (
                <span key={r.id} className="cz-chip" title={elementRefTitle(r)}>
                  <SquareMousePointer size={13} strokeWidth={1.8} className="cz-chip__icon" />
                  <span className={`cz-chip__name${r.component ? " is-mono" : ""}`}>{elementRefLabel(r)}</span>
                  <button type="button" className="cz-chip__x" aria-label="Remove this element" onClick={() => setElementRefs((prev) => prev.filter((x) => x.id !== r.id))}>
                    <X size={11} strokeWidth={2} />
                  </button>
                </span>
              ))}
            </div>
          )}

          {/* Drag overlay */}
          {dragging && (
            <div style={{ padding: "16px", textAlign: "center", fontSize: 13, color: "var(--c-low)", borderRadius: 9, margin: "8px", border: `1.5px dashed rgba(var(--fg-rgb),0.18)` }}>
              Drop files here
            </div>
          )}

          {/* ── Inline AskUserQuestion ── The composer GROWS to host the
              question: header + options render here, the textarea below
              becomes the custom-answer field, and Send submits the pick or
              the typed text. Animated open/close so the box grows then
              shrinks. Fully monochrome — composer design language. */}
          <div style={{
            display: "grid",
            gridTemplateRows: askActive ? "1fr" : "0fr",
            transition: "grid-template-rows 0.24s cubic-bezier(0.22,1,0.36,1)",
          }}>
            <div style={{ overflow: "hidden" }}>
              {askQuestion && (() => {
                const q = askQuestion.questions[askStep];
                if (!q) return null;
                const multi = q.multiSelect ?? false;
                const chosen = askSelected[askStep] ?? [];
                return (
                <div style={{ padding: "12px 13px 4px" }}>
                  {/* Header — eyebrow + step counter (only when multi-question) */}
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 7 }}>
                    <span style={{ fontSize: 10, fontWeight: 600, letterSpacing: "0.3px", textTransform: "uppercase", color: "var(--c-dim)" }}>
                      Question
                    </span>
                    {askCount > 1 && (
                      <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                        {askQuestion.questions.map((_, i) => (
                          <span key={i} aria-hidden style={{
                            width: i === askStep ? 14 : 5, height: 5, borderRadius: 3,
                            background: i < askStep ? "var(--c-low)" : i === askStep ? "var(--c-high)" : "rgba(var(--fg-rgb),0.18)",
                            transition: "width 0.2s, background 0.2s",
                          }}/>
                        ))}
                        <span style={{ fontSize: 10.5, color: "var(--c-dim)", fontFamily: "var(--font-mono)", marginLeft: 4 }}>
                          {askStep + 1}/{askCount}
                        </span>
                      </span>
                    )}
                  </div>

                  <div style={{ fontSize: 13.5, fontWeight: 600, color: "var(--c-high)", lineHeight: 1.4, marginBottom: 9 }}>
                    {q.question}
                  </div>

                  <div style={{ display: "flex", flexDirection: "column", gap: 5 }}>
                    {q.options.map(opt => {
                      const isOn = chosen.includes(opt.label);
                      return (
                        <button
                          key={opt.label}
                          onClick={() => {
                            if (multi) { toggleAskOption(askStep, opt.label, true); return; }
                            // Single-select → record + auto-advance (or submit
                            // if last). Build the answer from the clicked label
                            // directly so we don't depend on async state.
                            const next = { ...askSelected, [askStep]: [opt.label] };
                            const own = { ...askOther, [askStep]: "" };
                            setAskSelected(next);
                            setAskOther(own);
                            setValue("");
                            if (askIsLast && onAnswerQuestion && askQuestion) {
                              onAnswerQuestion(askQuestion.id, askAnswers(next, own, ""));
                              setAskSelected({}); setAskOther({}); setAskStep(0);
                            } else {
                              setAskStep(s => s + 1);
                            }
                          }}
                          onMouseDown={e => e.preventDefault()}
                          onMouseEnter={e => { if (!isOn) (e.currentTarget as HTMLButtonElement).style.background = "rgba(var(--fg-rgb),0.04)"; }}
                          onMouseLeave={e => { if (!isOn) (e.currentTarget as HTMLButtonElement).style.background = "transparent"; }}
                          style={{
                            display: "flex", alignItems: "flex-start", gap: 10,
                            width: "100%", textAlign: "left", padding: "9px 11px",
                            borderRadius: 7,
                            border: `1px solid ${isOn ? "var(--c-brd2)" : "var(--c-brd)"}`,
                            background: isOn ? "rgba(var(--fg-rgb),0.07)" : "transparent",
                            color: "var(--c-high)", fontSize: 12.5, fontFamily: "inherit",
                            cursor: "pointer", transition: "border-color 0.12s, background 0.12s",
                          }}
                        >
                          {/* Tick — filled accent with a crisp check when on;
                              clean hollow ring/box when off. */}
                          <span aria-hidden style={{
                            width: 17, height: 17, flexShrink: 0, marginTop: 0.5,
                            borderRadius: multi ? 5 : "50%",
                            border: `1.5px solid ${isOn ? "var(--c-high)" : "rgba(var(--fg-rgb),0.28)"}`,
                            background: isOn ? "var(--c-high)" : "transparent",
                            display: "inline-flex", alignItems: "center", justifyContent: "center",
                            transition: "background 0.12s, border-color 0.12s",
                          }}>
                            {isOn && <Check size={11} strokeWidth={3} style={{ color: "var(--background)" }} />}
                          </span>
                          <span style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                            <span style={{ fontWeight: 500, lineHeight: 1.35, color: isOn ? "var(--c-high)" : "var(--c-med)" }}>{opt.label}</span>
                            {opt.description && (
                              <span style={{ fontSize: 11.5, color: "var(--c-dim)", lineHeight: 1.4 }}>{opt.description}</span>
                            )}
                          </span>
                        </button>
                      );
                    })}
                    {/* The user's own answer: on every question that takes one,
                        and the only answer of a question with no options. */}
                    {(q.allowOther !== false || q.options.length === 0) && (() => {
                      const own = askOther[askStep] ?? "";
                      const multiline = (q.prefill ?? "").includes("\n");
                      const fieldStyle: React.CSSProperties = {
                        width: "100%", padding: "8px 11px", borderRadius: 7, boxSizing: "border-box",
                        border: `1px solid ${own.trim() ? "var(--c-brd2)" : "var(--c-brd)"}`,
                        background: own.trim() ? "rgba(var(--fg-rgb),0.07)" : "transparent",
                        color: "var(--c-high)", fontSize: 12.5, fontFamily: "inherit", outline: "none",
                        resize: multiline ? "vertical" : undefined,
                      };
                      const onOwn = (text: string) => {
                        setAskOther(o => ({ ...o, [askStep]: text }));
                        // A single choice is either an option or their words.
                        if (!multi && text.trim()) setAskSelected(p => ({ ...p, [askStep]: [] }));
                      };
                      const placeholder = q.placeholder ?? (q.options.length ? "Or write your own answer…" : "Write your answer…");
                      return multiline ? (
                        <textarea
                          value={own}
                          rows={4}
                          placeholder={placeholder}
                          onChange={e => onOwn(e.target.value)}
                          onKeyDown={e => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && own.trim()) { e.preventDefault(); advanceAsk(); } }}
                          aria-label="Your own answer"
                          style={fieldStyle}
                        />
                      ) : (
                        <input
                          type="text"
                          value={own}
                          placeholder={placeholder}
                          autoComplete="off"
                          onChange={e => onOwn(e.target.value)}
                          onKeyDown={e => { if (e.key === "Enter" && own.trim()) { e.preventDefault(); advanceAsk(); } }}
                          aria-label="Your own answer"
                          style={fieldStyle}
                        />
                      );
                    })()}
                  </div>

                  {/* Action row — Skip (left), Back (when stepped), Next/Submit (right) */}
                  <div style={{ display: "flex", alignItems: "center", gap: 6, marginTop: 4 }}>
                    <button
                      onClick={() => { if (askQuestion && onSkipQuestion) onSkipQuestion(askQuestion.id); }}
                      onMouseDown={e => e.preventDefault()}
                      style={{
                        height: 26, padding: "0 9px", background: "transparent", border: "none",
                        borderRadius: 6, color: "var(--c-dim)", fontSize: 12, fontWeight: 500,
                        cursor: "pointer", fontFamily: "inherit",
                      }}
                    >Skip</button>
                    {askStep > 0 && (
                      <button
                        onClick={() => { setAskStep(s => Math.max(0, s - 1)); setValue(""); }}
                        onMouseDown={e => e.preventDefault()}
                        style={{
                          height: 26, padding: "0 9px", background: "transparent", border: "none",
                          borderRadius: 6, color: "var(--c-low)", fontSize: 12, fontWeight: 500,
                          cursor: "pointer", fontFamily: "inherit",
                        }}
                      >Back</button>
                    )}
                    <div style={{ flex: 1 }} />
                    {/* Next/Submit — for multi-select & custom answers. Single-
                        select auto-advances on click, so it only shows when
                        the current step is answerable that way. */}
                    {(multi ? askStepAnswered : false) || hasText || askOwnNow.length > 0 ? (
                      <button
                        onClick={advanceAsk}
                        onMouseDown={e => e.preventDefault()}
                        style={{
                          height: 26, padding: "0 14px",
                          background: "var(--c-high)", border: "1px solid var(--c-high)",
                          borderRadius: 6, color: "var(--background)",
                          fontSize: 12, fontWeight: 600, cursor: "pointer", fontFamily: "inherit",
                        }}
                      >{askIsLast ? "Submit" : "Next"}</button>
                    ) : null}
                  </div>
                  <div style={{ height: 1, background: "var(--c-brd)", margin: "9px -13px 0" }} />
                </div>
                );
              })()}
            </div>
          </div>

          {/* ── Inline permission gate ── Same grow/shrink the composer does
              for AskUserQuestion: the box itself expands to host the
              Allow/Deny card above the textarea. Fully monochrome — app
              design tokens, no rainbow accents. */}
          <div style={{
            display: "grid",
            gridTemplateRows: permActive ? "1fr" : "0fr",
            transition: "grid-template-rows 0.24s cubic-bezier(0.22,1,0.36,1)",
            // The composer sets pointerEvents:none on its whole body while
            // `locked` (a permission request locks it). Re-enable here so the
            // Allow/Deny controls inside actually receive clicks.
            pointerEvents: "auto",
          }}>
            <div style={{ overflow: "hidden" }}>
              {permissionRequest && (
                <div className="cz-perm">
                  {/* It asks, in its own words, with the tool named quietly. */}
                  <div className="cz-perm__q">
                    <span className="cz-perm__ask">{permIsPlan ? `Ready to ${permVerb}?` : `Can I ${permVerb}?`}</span>
                    <span className="cz-perm__tool">{permLabel}</span>
                  </div>

                  {/* What you approve, in full (expand for long text and the
                      whole input). Keyed by request so a new one starts closed. */}
                  <div className="cz-perm__detail">
                    <PermissionDetail
                      key={permissionRequest.id}
                      command={permissionRequest.command}
                      input={permissionRequest.input}
                    />
                  </div>

                  {/* Not now on the left; Allow (the one filled button) on the
                      right, Always allow beside it when the backend offers it. */}
                  <div className="cz-perm__acts">
                    <button
                      type="button"
                      className="cz-perm__btn"
                      onClick={() => onPermissionDeny?.(permissionRequest.id, permissionRequest.tool_name)}
                      onMouseDown={e => e.preventDefault()}
                    >Deny<kbd>Esc</kbd></button>
                    <span className="cz-perm__sp" />
                    {canAlwaysAllow(permissionRequest) && (
                      <button
                        type="button"
                        className="cz-perm__btn"
                        onClick={() => onPermissionAllowAlways?.(permissionRequest.id, permissionRequest.tool_name)}
                        onMouseDown={e => e.preventDefault()}
                        title="Allow this exact command or path every time for this agent"
                      >Always allow<kbd>{formatShortcut(["Mod", "Shift", "Enter"])}</kbd></button>
                    )}
                    <button
                      type="button"
                      className="cz-perm__btn is-primary"
                      onClick={() => onPermissionAllow?.(permissionRequest.id, permissionRequest.tool_name)}
                      onMouseDown={e => e.preventDefault()}
                    >Allow<kbd>{formatShortcut(["Mod", "Enter"])}</kbd></button>
                  </div>
                </div>
              )}
            </div>
          </div>

          {/* Textarea + @mention highlight mirror */}
          <div className="cz-row">
            {presenceNode}
          <div className={`cz-field${speaksInField && !value && !dragging ? " has-voice" : ""}`} style={{ position: "relative" }}>
            {/* Its sentence, drawn over the empty field so a new one can glide
                in (a placeholder can't animate); the real placeholder stays
                for screen readers and goes transparent. */}
            {speaksInField && !value && !dragging && <span key={voice} className="cz-voice-ph" aria-hidden>{voice}</span>}
            {/* CLI-style prompt chevron — sits at the left edge of the
                textarea like a shell `>` prompt. Static, dim. Reinforces
                the "issue a command" mental model without hijacking
                space (it's just an absolute-positioned glyph). Hidden
                while attachments are stacked above so it doesn't fight
                with their tighter top padding. */}
            {/* Prompt `›` chevron removed at the user's request — they
                wanted a clean text-only composer without the CLI prompt
                affordance on the left. */}
            {/* Mirror sits behind textarea (no z-index = below position:relative textarea).
                Marks paint only a background (text:transparent) — no doubling with textarea text. */}
            {value.includes("@") && (
              <div
                ref={mirrorRef}
                aria-hidden="true"
                style={{
                  position: "absolute", inset: 0, pointerEvents: "none",
                  // Keep in lockstep with the textarea padding below so the
                  // @-mention highlight overlay stays glyph-aligned.
                  padding: "5px 4px",
                  fontSize: 14, lineHeight: 1.55, fontFamily: "inherit", letterSpacing: "-0.006em",
                  whiteSpace: "pre-wrap", wordBreak: "break-word",
                  overflow: "hidden", color: "transparent",
                  boxSizing: "border-box",
                }}
                dangerouslySetInnerHTML={{ __html: buildMentionHtml(value, validMentionsSet) }}
              />
            )}
          <textarea
            ref={ref} value={value}
            onScroll={() => {
              if (mirrorRef.current && ref.current) {
                mirrorRef.current.scrollTop = ref.current.scrollTop;
                mirrorRef.current.scrollLeft = ref.current.scrollLeft;
              }
            }}
            onChange={e => {
              const next = e.target.value;
              setValue(next);
              const caret = e.target.selectionStart ?? next.length;
              checkMentionState(next, caret);
              checkSlashState(next, caret);
            }}
            onKeyUp={e => {
              const t = e.currentTarget;
              const caret = t.selectionStart ?? t.value.length;
              checkMentionState(t.value, caret);
              checkSlashState(t.value, caret);
            }}
            onClick={e => {
              const t = e.currentTarget;
              const caret = t.selectionStart ?? t.value.length;
              checkMentionState(t.value, caret);
              checkSlashState(t.value, caret);
            }}
            onKeyDown={e => {
              if (agentMentionOpen && filteredAgents.length > 0) {
                if (e.key === "ArrowDown") { e.preventDefault(); setAgentMentionIndex(i => Math.min(i + 1, filteredAgents.length - 1)); return; }
                if (e.key === "ArrowUp")   { e.preventDefault(); setAgentMentionIndex(i => Math.max(i - 1, 0)); return; }
                if (e.key === "Escape")    { e.preventDefault(); dismissedAtRef.current = mentionStartRef.current; closeAgentMention(); return; }
                if (e.key === "Enter" || e.key === "Tab") {
                  e.preventDefault();
                  const pick = filteredAgents[agentMentionIndex] ?? filteredAgents[0];
                  if (pick) pickAgentMention(pick);
                  return;
                }
              }
              if (mentionOpen) {
                if (e.key === "ArrowDown") { e.preventDefault(); setMentionIndex(i => Math.min(i + 1, Math.max(mentionResults.length - 1, 0))); return; }
                if (e.key === "ArrowUp")   { e.preventDefault(); setMentionIndex(i => Math.max(i - 1, 0)); return; }
                if (e.key === "Escape")    { e.preventDefault(); dismissedAtRef.current = mentionStartRef.current; closeMention(); return; }
                if ((e.key === "Enter" || e.key === "Tab") && mentionResults.length > 0) {
                  e.preventDefault();
                  const pick = mentionResults[mentionIndex] ?? mentionResults[0];
                  if (pick) pickMention(pick);
                  return;
                }
              }
              if (slashOpen && slashFiltered.length > 0) {
                if (e.key === "ArrowDown") { e.preventDefault(); setSlashIndex(i => Math.min(i + 1, slashFiltered.length - 1)); return; }
                if (e.key === "ArrowUp")   { e.preventDefault(); setSlashIndex(i => Math.max(i - 1, 0)); return; }
                if (e.key === "Escape")    { e.preventDefault(); setSlashOpen(false); return; }
                if (e.key === "Tab" || e.key === "Enter") {
                  const c = slashFiltered[slashIndex];
                  if (c) { e.preventDefault(); pickSlash(c.cmd); return; }
                }
              }
              // Shift+Tab: the next permission mode, as in the terminal agents.
              if (e.key === "Tab" && e.shiftKey && !mentionOpen && !slashOpen && !agentMentionOpen && permModes.length > 1) {
                e.preventDefault();
                cycleMode();
                return;
              }
              // History navigation — only when no dropdown is open and cursor is at line 0
              if (!mentionOpen && !slashOpen && !agentMentionOpen) {
                const ta = e.currentTarget;
                const atTop = ta.selectionStart === ta.selectionEnd &&
                  !ta.value.slice(0, ta.selectionStart).includes("\n");
                const atBottom = ta.selectionStart === ta.selectionEnd &&
                  !ta.value.slice(ta.selectionStart).includes("\n");
                const hist = historyRef.current;

                if (e.key === "ArrowUp" && atTop && hist.length > 0) {
                  e.preventDefault();
                  if (historyIdxRef.current === -1) draftRef.current = value;
                  const next = Math.min(historyIdxRef.current + 1, hist.length - 1);
                  historyIdxRef.current = next;
                  const msg = hist[next] ?? "";
                  setValue(msg);
                  requestAnimationFrame(() => {
                    if (ref.current) { ref.current.selectionStart = ref.current.selectionEnd = 0; }
                  });
                  return;
                }
                if (e.key === "ArrowDown" && atBottom && historyIdxRef.current >= 0) {
                  e.preventDefault();
                  const next = historyIdxRef.current - 1;
                  historyIdxRef.current = next;
                  setValue(next < 0 ? draftRef.current : (hist[next] ?? ""));
                  requestAnimationFrame(() => {
                    if (ref.current) { const l = ref.current.value.length; ref.current.selectionStart = ref.current.selectionEnd = l; }
                  });
                  return;
                }
              }
              // ⌘I / Ctrl+I — fire the prompt enhancer. Same gate as
              // the on-screen Sparkles button (text + not busy). The
              // shortcut works whether or not the icon is visible.
              if (enhanceAvailable && (e.metaKey || e.ctrlKey) && (e.key === "i" || e.key === "I")) {
                e.preventDefault();
                void handleEnhance();
                return;
              }
              if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); submit(); }
            }}
            onFocus={() => setFocused(true)}
            onBlur={() => setFocused(false)}
            onPaste={e => {
              const imgs = Array.from(e.clipboardData.items).filter(i => i.kind === "file" && i.type.startsWith("image/"));
              if (imgs.length > 0) {
                const files = imgs.map(i => i.getAsFile()).filter(Boolean) as File[];
                if (files.length > 0) { e.preventDefault(); addFiles(files); }
              }
            }}
            placeholder={dragging ? "" : speaksInField ? voice : placeholder}
            disabled={locked || (disabled && !streaming)}
            rows={1}
            style={{
              display: "block", width: "100%",
              // Tight single-line composer when empty — grows as the user
              // types. The toolbar sits right below so there's no dead
              // vertical void in the card.
              // Tighter top padding while a question is open so the custom-
              // answer line sits snug under the divider (no dead gap).
              padding: "5px 4px",
              background: "transparent", border: "none", outline: "none", resize: "none",
              fontSize: 14, lineHeight: 1.55, color: "var(--foreground)", fontFamily: "inherit", letterSpacing: "-0.006em",
              // Resting floor (empty composer) raised 22→30 for a slightly
              // taller bar. Auto-grow (rows=1 + scrollHeight→min(220,…)) and
              // maxHeight:220 are unchanged — only the floor/padding grow.
              minHeight: askActive ? 20 : 30, maxHeight: 220, overflowY: "auto", boxSizing: "border-box",
              position: "relative", /* sits above absolute mirror */
            }}
          />

          {/* Enhance button moved out of the input box and into the
              bottom toolbar — see the LEFT cluster below where it
              sits next to + / Notebook / Mic. Inside the input it
              competed with Send for visual weight; the toolbar is
              where input-actions naturally live in Fleet. */}

          {/* Undo / toast chip — fades in below the input box for
              ~6 s after a successful enhance OR a no-op toast. Never
              both at once. The Undo button restores the pre-enhance
              draft; the toast variant ("Looks good as is") is purely
              informational and dismisses on its own. */}
          {(enhanceUndo || enhanceToast) && (
            <div style={{
              position: "absolute", right: 10, bottom: -22,
              display: "inline-flex", alignItems: "center", gap: 6,
              padding: "3px 8px",
              borderRadius: 5,
              background: "var(--c-srf2, rgba(255,255,255,0.04))",
              border: "1px solid var(--c-brd, rgba(255,255,255,0.08))",
              fontSize: 10.5, color: "var(--c-dim)",
              fontFamily: "var(--font-sans)",
              pointerEvents: "auto",
              animation: "fleet-popover-up 0.15s ease-out both",
              zIndex: 5,
            }}>
              {enhanceUndo ? (
                <button
                  onClick={handleUndoEnhance}
                  onMouseDown={(e) => e.preventDefault()}
                  style={{
                    display: "inline-flex", alignItems: "center", gap: 4,
                    padding: 0, background: "transparent", border: "none",
                    color: "var(--c-fg)", cursor: "pointer", outline: "none",
                    fontSize: 10.5, fontFamily: "inherit",
                  }}
                >
                  <Undo2 size={10} strokeWidth={2} />
                  <span>Undo enhance</span>
                </button>
              ) : (
                <>
                  <Sparkles size={10} strokeWidth={1.75} />
                  <span>{enhanceToast}</span>
                </>
              )}
            </div>
          )}

          {/* (Send button lives in the in-box toolbar row below now —
              see the right cluster — so the input area stays a clean
              text field with no floating glyph.) */}

          {/* Border-trace overlay — SVG that follows the input's
              rounded perimeter with a soft white segment drifting
              slowly around the box. Tuned per user feedback:
              "daha smooth, az belirgin, beyaz olsun, çok hızlı
              dönmesin". So we use:
                • white stroke (var(--c-fg)) at 0.55 alpha — there
                  but not loud
                • 1 px stroke (was 1.5) — finer line reads as a
                  delicate cursor rather than a fat ring
                • 120-unit visible segment with a 700-unit gap —
                  longer dash than before so the bright tail is
                  always visible somewhere on the perimeter,
                  giving a continuous "drifting" feel
                • 3.2 s loop — slow ambient drift, not a frantic
                  chase */}
          {enhancing && (
            <svg
              aria-hidden
              style={{
                position: "absolute",
                inset: 0,
                width: "100%",
                height: "100%",
                pointerEvents: "none",
                zIndex: 3,
                overflow: "visible",
              }}
            >
              <rect
                x="0.5"
                y="0.5"
                width="calc(100% - 1px)"
                height="calc(100% - 1px)"
                rx="17.5"
                ry="17.5"
                fill="none"
                stroke="rgba(var(--fg-rgb), 0.55)"
                strokeWidth="1"
                strokeLinecap="round"
                strokeDasharray="120 700"
                style={{ animation: "border-trace 3.2s linear infinite" }}
              />
            </svg>
          )}
          </div>
            {!controlCenter && (
              <>
                {(() => {
                  const sandboxOpts = sandboxOptionsFor(providerTiles, chipDispatchTool);
                  if (!sandboxOpts) return null;
                  return (
                    <SandboxControl
                      options={sandboxOpts}
                      value={sandbox ?? null}
                      onChange={(v) => {
                        const st = useAppStore.getState();
                        if (!sessionId) { st.setComposerField({ sandbox: v ?? null }); return; }
                        const sess = st.sessions.find(s => s.id === sessionId);
                        if (sess?.local_only) {
                          st.setDraftField({ sandbox: v ?? undefined });
                          return;
                        }
                        st.updateSession(sessionId, { sandbox: v });
                        apiUpdateSession(sessionId, { sandbox: v }).catch(() => {});
                      }}
                    />
                  );
                })()}
                {(() => {
                  const matrix = toolMatrixFor(providerTiles, chipDispatchTool);
                  if (!matrix) return null;
                  const currentOverrides = parseToolOverrides(toolOverridesRaw);
                  return (
                    <ToolMatrixEditor
                      matrix={matrix}
                      overrides={currentOverrides}
                      onChange={(next) => {
                        const st = useAppStore.getState();
                        const serialized = Object.keys(next).length === 0 ? "{}" : JSON.stringify(next);
                        if (!sessionId) { st.setComposerField({ toolOverrides: serialized }); return; }
                        const sess = st.sessions.find(s => s.id === sessionId);
                        if (sess?.local_only) {
                          st.setDraftField({ tool_overrides: serialized });
                          return;
                        }
                        st.updateSession(sessionId, { tool_overrides: serialized });
                        apiUpdateSession(sessionId, { tool_overrides: serialized }).catch(() => {});
                      }}
                    />
                  );
                })()}
                {/* Attached servers: their tools go to this agent. Here,
                    not only in the pre-message toolbar, because they can
                    change mid-session. */}
                <ServersChip sessionId={sessionId ?? null} providerId={chipDispatchTool} />
                <RoutingChip />
                <AttachMenu
              onAttachFile={() => fileRef.current?.click()}
              onNewSource={onNewSource}
              showSources={!!controlCenter}
              onMention={projectPath && !controlCenter && !locked ? mentionFile : undefined}
              onCommand={!locked ? startCommand : undefined}
            />
                <MoreActionsMenu
              onEnhance={() => void handleEnhance()}
              enhancing={enhancing}
              canEnhance={!enhancing && !disabled && !locked && hasText && !terminalLinked}
              enhanceLock={terminalLinked ? ENHANCE_UNAVAILABLE : undefined}
              showEnhance={enhanceAvailable}
            />
              </>
            )}
            <PrimaryButton
              onTranscript={insertVoiceText}
              mode={canQueue ? "queue" : streaming ? "stop" : canSend ? "send" : "empty"}
              onSubmit={submit}
              disabled={disabled || locked || askActive}
            />
          </div>

          {/* ── In-box toolbar ── the control row lives INSIDE the input
              card (bottom bar), so the whole composer reads as ONE cohesive
              surface: text field on top, controls + Send on the bottom edge.
              Left = permission + tool actions; right = model chip + Send. */}
          {controlCenter && (<div className="cz-bar">

          {/* LEFT — flex:1 so the right cluster gets pushed to the
              right edge but only WITHIN the available row width
              (right cluster has flexShrink:0 so it never overflows).
              The user reverted: model + context belong on the right
              like a status bar's right pane, not glued to the
              toolbar buttons. */}
          <div className="cz-group cz-group--left">
            <AttachMenu
              onAttachFile={() => fileRef.current?.click()}
              onNewSource={onNewSource}
              showSources={!!controlCenter}
              onMention={projectPath && !controlCenter && !locked ? mentionFile : undefined}
              onCommand={!locked ? startCommand : undefined}
            />

            {/* Add first — files, and on Fleet's hub the sources — then a
                hairline, then how the message will run (mode, model). */}
            

            {/* Permission-mode picker — only on agent chats. The
                Fleet hub doesn't execute tools, so a permission
                policy is meaningless there. (Fleet's own policy
                lives in the Fleet mode chip below.) */}
            {!controlCenter ? (
              <>

                {(() => {
                  const sandboxOpts = sandboxOptionsFor(providerTiles, chipDispatchTool);
                  if (!sandboxOpts) return null;
                  return (
                    <SandboxControl
                      options={sandboxOpts}
                      value={sandbox ?? null}
                      onChange={(v) => {
                        const st = useAppStore.getState();
                        if (!sessionId) { st.setComposerField({ sandbox: v ?? null }); return; }
                        const sess = st.sessions.find(s => s.id === sessionId);
                        if (sess?.local_only) {
                          st.setDraftField({ sandbox: v ?? undefined });
                          return;
                        }
                        st.updateSession(sessionId, { sandbox: v });
                        apiUpdateSession(sessionId, { sandbox: v }).catch(() => {});
                      }}
                    />
                  );
                })()}
                {(() => {
                  const matrix = toolMatrixFor(providerTiles, chipDispatchTool);
                  if (!matrix) return null;
                  const currentOverrides = parseToolOverrides(toolOverridesRaw);
                  return (
                    <ToolMatrixEditor
                      matrix={matrix}
                      overrides={currentOverrides}
                      onChange={(next) => {
                        const st = useAppStore.getState();
                        const serialized = Object.keys(next).length === 0 ? "{}" : JSON.stringify(next);
                        if (!sessionId) { st.setComposerField({ toolOverrides: serialized }); return; }
                        const sess = st.sessions.find(s => s.id === sessionId);
                        if (sess?.local_only) {
                          st.setDraftField({ tool_overrides: serialized });
                          return;
                        }
                        st.updateSession(sessionId, { tool_overrides: serialized });
                        apiUpdateSession(sessionId, { tool_overrides: serialized }).catch(() => {});
                      }}
                    />
                  );
                })()}
              </>
            ) : null}

            {/* Fleet mode chip — hub only. Sits left of the model chip so
                Fleet mode + model read as one status cluster. Opens an
                upward dropdown (Manual / Refine only / Co-pilot / Auto). */}
            {controlCenter && !hideModel ? (
              <FleetModeChip sessionId={sessionId ?? null} controlCenter={!!controlCenter} />
            ) : null}

            {/* Model chip — moved left so model identity anchors the left
                status cluster alongside permissions/fleet, matching the
                design direction of Feature C. */}
            {!hideModel && <ModelChip
              modelLabel={modelLabel}
              effort={effort}
              effortText={routedEffortText}
              title={routedTitle}
              tool={routedChip?.dispatchTool ?? chipDispatchTool}
              open={openDrop === "model"}
              onToggle={() => setOpenDrop(d => d === "model" ? null : "model")}
              onEffortStep={routedEffortText ? undefined : stepEffort}
              mode={!controlCenter && permModes.length > 1 ? currentMode : undefined}
              modeLabel={permModes.find((m) => m.id === currentMode)?.label}
              usage={!controlCenter ? usage : undefined}
            />}

            {/* Tool cluster — sleeker. The frequent actions stay visible
                (Plus = attach, Mic = voice), and the secondary actions
                (Enhance + Transcript view) collapse into a single "More"
                popover so the footer reads as 3 buttons instead of 5.
                Result: same affordances, calmer row. */}
          </div>

          {/* RIGHT — Routing · Model · MCP. Plain row, no enclosing pill or
              dividers, so the right side reads the SAME way as the left
              (Bypass + tool icons). RoutingChip / MCPStatusButton self-hide
              when their service is off (lit=false / 0 servers) so the row
              stays compact when nothing's live. */}
          <div className="cz-group cz-group--right">
            {/* Where the work runs and what to do with it (Review, Create PR,
                the PR's state), in the same quiet row as the settings. */}
            
            <RoutingChip />

            <MoreActionsMenu
              onEnhance={() => void handleEnhance()}
              enhancing={enhancing}
              canEnhance={!enhancing && !disabled && !locked && hasText && !terminalLinked}
              enhanceLock={terminalLinked ? ENHANCE_UNAVAILABLE : undefined}
              showEnhance={enhanceAvailable}
            />
            
          </div>
        </div>)}
      </div>
        {/* The identity line: who you're talking to and how it runs (opens the
            run panel), then where the work runs and what to do with it. Always
            there, so the composer reads at a glance even while nothing moves. */}
        {(identity || branchStrip) && (
          <div className="ci-tray">
            {identity}
            {branchStrip && <div className="ci-tray__where">{branchStrip}</div>}
          </div>
        )}
        </div>
      </div>
    </div>
  );
}
