/**
 * Frames that put a question in front of the user: tool and dispatch
 * permission requests, Cursor's question and plan cards, AskUserQuestion.
 * Called from `WSManager.handleEvent`.
 */
import type { WSManager } from "../../ws-manager";
import type { WSServerMessage } from "@/types/chat";
import { useAppStore } from "@/stores/app-store";
import { agenticToolDescription } from "../support";
import { useChatStore } from "@/stores/chat-store";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** `tool_permission_request` */
export function onToolPermissionRequest(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "tool_permission_request" }>, store: ChatStore): void {
  mgr.noteDigest(sessionId, data.id, data.digest, data.always_key);
  store.setPermissionRequest(sessionId, {
    id: data.id,
    tool_name: data.tool_name,
    tool_description: data.tool_description ?? undefined,
    command: data.command,
    input: data.input,
    can_always_allow: typeof data.can_always_allow === "boolean" ? data.can_always_allow : undefined,
  });
  useAppStore.getState().updateSession(sessionId, { status: "waiting" });
}

/** `cursor_ask_question` */
export function onCursorAskQuestion(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "cursor_ask_question" }>, store: ChatStore): void {
  // Cursor's blocking `cursor/ask_question` — surface a multiple-choice
  // card; `sendQuestionResponse` round-trips the chosen option ids.
  mgr.noteDigest(sessionId, data.id, data.digest);
  store.setCursorQuestion(sessionId, {
    id: data.id,
    title: data.title,
    questions: data.questions,
  });
  useAppStore.getState().updateSession(sessionId, { status: "waiting" });
}

/** `cursor_create_plan` */
export function onCursorCreatePlan(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "cursor_create_plan" }>, store: ChatStore): void {
  // Cursor's blocking `cursor/create_plan` — surface a plan-approval
  // card; `sendPlanResponse` round-trips accepted/rejected.
  mgr.noteDigest(sessionId, data.id, data.digest);
  store.setCursorPlan(sessionId, {
    id: data.id,
    name: data.name,
    overview: data.overview,
    plan: data.plan,
    todos: data.todos,
    phases: data.phases,
  });
  useAppStore.getState().updateSession(sessionId, { status: "waiting" });
}

/** `ask_user_question` */
export function onAskUserQuestion(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "ask_user_question" }>, store: ChatStore): void {
  // Claude Code's built-in AskUserQuestion — surface an interactive
  // multiple-choice card; `sendAskQuestionResponse` round-trips the
  // chosen labels back as the tool result (via fleet_permission).
  mgr.noteDigest(sessionId, data.id, data.digest);
  store.setAskQuestion(sessionId, {
    id: data.id,
    questions: data.questions ?? [],
  });
  useAppStore.getState().updateSession(sessionId, { status: "waiting" });
}

/** `permission_request` */
export function onPermissionRequest(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "permission_request" }>, store: ChatStore): void {
  // Agentic loop (HTTP-provider sessions running through
  // `drive_agentic_loop`) is asking the user. Reuse the same
  // PermissionRequest store entry + dialog component the CLI MCP
  // flow uses — just synthesise the `command` and description from
  // the tool name + input. The user's reply goes back through
  // `sendPermissionResponse` with the same `id`, and the backend
  // routes it to `AgenticBridgeRunner::resolve_permission` first
  // before falling through to the CLI PermissionSession.
  const input = (data.input ?? {}) as Record<string, unknown>;
  const command =
    data.tool_name === "run_command"
      ? (typeof input.command === "string" ? input.command : "")
      : data.tool_name === "edit_file"
        ? `edit ${input.path ?? "?"}`
        : data.tool_name === "write_file"
          ? `write ${input.path ?? "?"} (${
                    typeof input.content === "string" ? (input.content as string).length : 0
                  } bytes)`
          : `${data.tool_name}(${JSON.stringify(input)})`;
  const desc = agenticToolDescription(data.tool_name as string);
  mgr.noteDigest(sessionId, data.id, data.digest);
  store.setPermissionRequest(sessionId, {
    id: data.id,
    tool_name: data.tool_name,
    tool_description: desc,
    command,
    input,
    // The agentic runner answers each request once: an "Always allow"
    // reply would record nothing.
    can_always_allow: false,
  });
  useAppStore.getState().updateSession(sessionId, { status: "waiting" });
}

/** `dispatch_permission_request` */
export function onDispatchPermissionRequest(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "dispatch_permission_request" }>, store: ChatStore): void {
  // Dispatched agent is asking the user from the staff chat. Surface
  // it as an inline card in the chat feed — the feed stays scrollable
  // and the input is never blocked.
  store.addMessage(sessionId, {
    id: crypto.randomUUID(),
    role: "system",
    content: [{
      type: "dispatch_permission",
      request_id: data.request_id,
      agent_id: data.agent_id,
      agent_name: data.agent_name,
      tool_name: data.tool_name,
      command: data.command,
      status: "pending",
    }],
    timestamp: new Date().toISOString(),
  });
}

/** `dispatch_permission_resolved` */
export function onDispatchPermissionResolved(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "dispatch_permission_resolved" }>, store: ChatStore): void {
  // Flip the staff inline card into its resolved state.
  store.resolveDispatchPermission(sessionId, data.request_id, data.approved);
  // If the same session currently has the floating dialog open for
  // this request (target agent direct-view case), clear it so the
  // user doesn't see a stale prompt after the decision landed from
  // the staff surface.
  const current = useChatStore.getState().sessions[sessionId];
  if (current?.permissionRequest?.id === data.request_id) {
    store.setPermissionRequest(sessionId, null);
    useAppStore.getState().updateSession(sessionId, { status: "running" });
  }
}
