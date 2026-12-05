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
import { useRemoteStore } from "@/stores/remote-store";
import { parseServerTool, serverNameFor } from "@/lib/tool-names";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** A frame that puts a permission prompt on the session's card. */
export type PermissionFrame = Extract<WSServerMessage, { type: "tool_permission_request" | "permission_request" }>;

/** `tool_permission_request` */
export function onToolPermissionRequest(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "tool_permission_request" }>, _store: ChatStore): void {
  // Shown, or queued behind the prompt on the card.
  offerPermissionPrompt(mgr, sessionId, data);
}

/** `WSManager.offerPermissionPrompt`: shows a permission frame, or queues
 *  it when the card shows another prompt. A frame for the prompt shown or
 *  queued already (replay sends frames again) takes its place. */
export function offerPermissionPrompt(mgr: WSManager, sid: string, data: PermissionFrame) {
  const shown = useChatStore.getState().sessions[sid]?.permissionRequest?.id;
  if (shown && shown !== data.id) {
    mgr.noteDigest(
      sid, data.id, data.digest,
      data.type === "tool_permission_request" ? data.always_key : undefined,
    );
    const queue = mgr.promptQueue.get(sid) ?? [];
    const at = queue.findIndex((f) => f.id === data.id);
    if (at >= 0) queue[at] = data;
    else queue.push(data);
    mgr.promptQueue.set(sid, queue);
    return;
  }
  dropQueuedPrompt(mgr, sid, data.id);
  showPermissionPrompt(mgr, sid, data);
}

/** `WSManager.showNextPrompt`: shows the session's next queued permission
 *  frame, if it has one. Returns whether it did. */
export function showNextPrompt(mgr: WSManager, sid: string): boolean {
  const queue = mgr.promptQueue.get(sid);
  const next = queue?.shift();
  if (!queue?.length) mgr.promptQueue.delete(sid);
  if (!next) return false;
  showPermissionPrompt(mgr, sid, next);
  return true;
}

/** `WSManager.dropQueuedPrompt`: takes prompt `id` out of the session's
 *  queue. */
export function dropQueuedPrompt(mgr: WSManager, sid: string, id: string) {
  const queue = mgr.promptQueue.get(sid);
  if (!queue) return;
  const left = queue.filter((f) => f.id !== id);
  if (left.length) mgr.promptQueue.set(sid, left);
  else mgr.promptQueue.delete(sid);
}

/** Puts a permission frame on the session's card. */
function showPermissionPrompt(mgr: WSManager, sessionId: string, data: PermissionFrame) {
  const store = useChatStore.getState();
  switch (data.type) {
    case "tool_permission_request": {
      mgr.noteDigest(sessionId, data.id, data.digest, data.always_key);
      store.setPermissionRequest(sessionId, {
        id: data.id,
        tool_name: data.tool_name,
        tool_description: data.tool_description ?? undefined,
        command: data.command,
        server: data.server,
        input: data.input,
        can_always_allow: typeof data.can_always_allow === "boolean" ? data.can_always_allow : undefined,
      });
      useAppStore.getState().updateSession(sessionId, { status: "waiting" });
      break;
    }
    case "permission_request": {
      // Agentic loop (HTTP-provider sessions running through
      // `drive_agentic_loop`) is asking the user. Reuse the same
      // PermissionRequest store entry + dialog component the CLI MCP
      // flow uses — just synthesise the `command` and description from
      // the tool name + input. The user's reply goes back through
      // `sendPermissionResponse` with the same `id`, and the backend
      // routes it to `AgenticBridgeRunner::resolve_permission` first
      // before falling through to the CLI PermissionSession.
      const input = (data.input ?? {}) as Record<string, unknown>;
      // An attached server's tool (`server_<slug>__<tool>`) reads as its
      // local counterpart; the server is told apart by the card.
      const serverTool = parseServerTool(data.tool_name);
      const tool = serverTool?.tool ?? data.tool_name;
      const command =
        tool === "run_command"
          ? (typeof input.command === "string" ? input.command : "")
          : tool === "edit_file"
            ? `edit ${input.path ?? "?"}`
            : tool === "write_file"
              ? `write ${input.path ?? "?"} (${
                  typeof input.content === "string" ? (input.content as string).length : 0
                } bytes)`
              : `${data.tool_name}(${JSON.stringify(input)})`;
      // The request carries only the tool's name: the server is the one
      // this session attached under the slug.
      const { attachments } = useRemoteStore.getState();
      const attached = serverTool
        ? attachments[sessionId]?.find((a) => a.slug === serverTool.slug)
        : undefined;
      const server = data.server
        ?? (attached ? { connection_id: attached.connection_id, name: attached.name, policy: attached.policy } : undefined);
      const desc = agenticToolDescription(
        data.tool_name as string,
        (slug) => server?.name ?? serverNameFor(attachments, slug, sessionId),
      );
      mgr.noteDigest(sessionId, data.id, data.digest);
      store.setPermissionRequest(sessionId, {
        id: data.id,
        tool_name: data.tool_name,
        tool_description: desc,
        command,
        server,
        input,
        // The agentic runner answers each request once: an "Always allow"
        // reply would record nothing.
        can_always_allow: false,
      });
      useAppStore.getState().updateSession(sessionId, { status: "waiting" });
      break;
    }
  }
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
export function onPermissionRequest(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "permission_request" }>, _store: ChatStore): void {
  // Shown, or queued behind the prompt on the card.
  offerPermissionPrompt(mgr, sessionId, data);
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
export function onDispatchPermissionResolved(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "dispatch_permission_resolved" }>, store: ChatStore): void {
  // Flip the staff inline card into its resolved state.
  store.resolveDispatchPermission(sessionId, data.request_id, data.approved);
  // If the same session currently has the floating dialog open for
  // this request (target agent direct-view case), clear it so the
  // user doesn't see a stale prompt after the decision landed from
  // the staff surface.
  const current = useChatStore.getState().sessions[sessionId];
  if (current?.permissionRequest?.id === data.request_id) {
    store.setPermissionRequest(sessionId, null);
    if (!showNextPrompt(mgr, sessionId)) {
      useAppStore.getState().updateSession(sessionId, { status: "running" });
    }
  }
}
