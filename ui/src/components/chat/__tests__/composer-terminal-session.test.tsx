import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, act, waitFor, cleanup } from "@testing-library/react";

// The composer of a session that also runs in a terminal: it takes back a
// message the backend refused, and it can't move the session to another
// provider.

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
const updateSession = vi.hoisted(() => vi.fn(async () => ({})));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
  updateSession,
}));
// The picker's groups, in place of the provider catalog the app loads.
vi.mock("@/lib/picker-groups", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/picker-groups")>()),
  buildPickerGroups: () => [
    { id: "auto", label: "Auto", models: [] },
    { id: "claude-code", label: "Claude Code", models: [
      { id: "claude-opus", label: "Opus", effort: { kind: "none" }, supports_effort: false },
      { id: "claude-sonnet", label: "Sonnet", effort: { kind: "none" }, supports_effort: false },
    ] },
    { id: "codex-cli", label: "Codex", models: [
      { id: "gpt-codex", label: "GPT Codex", effort: { kind: "none" }, supports_effort: false },
    ] },
  ],
}));

import { ChatInput } from "../chat-input";
import { wsManager } from "@/services/ws-manager";
import { useChatStore, type RestoreDraft } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import type { Session } from "@/types/session";

const PROVIDER_LOCKED = "Started in Claude Code. Start a new session to use another provider.";

const row = (fields: Partial<Session> = {}): Session => ({
  id: "s1", title: "Fix the flaky test", tool: "claude-code", status: "idle",
  project_path: "/work/app", permission_mode: "default", model_name: "claude-opus",
  created_at: "2026-11-27T00:00:00Z", ...fields,
} as Session);

const renderComposer = (sessionId = "s1") =>
  render(<ChatInput onSend={vi.fn()} sessionId={sessionId} tool="claude-code" model="claude-opus" hideBranchStrip />);
const input = () => screen.getByRole("textbox") as HTMLTextAreaElement;
/** The store gets a refused message for `sessionId`, as the socket leaves it. */
const draft = (sessionId: string, refused: RestoreDraft) =>
  act(async () => { useChatStore.getState().setRestoreDraft(sessionId, refused); });

const initialApp = useAppStore.getState();

// Opening the picker asks the backend which models each agent has, one
// request after another and on past the end of a test. They don't go through
// the stub above, so they are answered with nothing for the whole file.
vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));

beforeEach(() => {
  useChatStore.setState({ sessions: {}, restoreDrafts: {} });
  updateSession.mockClear();
});

afterEach(() => {
  cleanup();
  useAppStore.setState(initialApp, true);
  vi.restoreAllMocks();
});

describe("ChatInput — a message the backend refused", () => {
  it("comes back into the input, and the slot is cleared", async () => {
    renderComposer();
    await draft("s1", { text: "draft" });

    expect(input().value).toBe("draft");
    expect(useChatStore.getState().takeRestoreDraft("s1")).toBeUndefined();
  });

  it("is picked up by a composer that mounts after the refusal", async () => {
    useChatStore.getState().setRestoreDraft("s1", { text: "sent from the palette" });
    await act(async () => { renderComposer(); });

    expect(input().value).toBe("sent from the palette");
    expect(useChatStore.getState().takeRestoreDraft("s1")).toBeUndefined();
  });

  it("brings its attachments back", async () => {
    renderComposer();
    await draft("s1", {
      text: "see the log",
      attachments: [{ id: "a-1", name: "build.log", mimeType: "text/plain", data: "boom" }],
    });

    expect(input().value).toBe("see the log");
    expect(screen.getByText("build.log")).toBeInTheDocument();
  });

  it("goes above what the user typed since, which is kept", async () => {
    renderComposer();
    fireEvent.change(input(), { target: { value: "and one more thing" } });
    await draft("s1", { text: "draft" });

    expect(input().value).toBe("draft\nand one more thing");
  });

  it("stays with its own session", async () => {
    renderComposer("s1");
    await draft("s2", { text: "for the other chat" });

    expect(input().value).toBe("");
    expect(useChatStore.getState().takeRestoreDraft("s2")).toEqual({ text: "for the other chat" });
  });

  // The whole way round, with the real socket manager between the composer
  // and the store: only the wire is cut.
  it("is back in the input a moment after Enter, with the reason in the chat", async () => {
    type Wire = { handleSharedEvent: (evt: MessageEvent) => void; _sendOrQueue: (payload: object) => void };
    const wire = wsManager as unknown as Wire;
    const sent: object[] = [];
    vi.spyOn(wsManager, "ensureConnected").mockResolvedValue(undefined as unknown as WebSocket);
    vi.spyOn(wire, "_sendOrQueue").mockImplementation((payload) => { sent.push(payload); });
    render(
      <ChatInput
        onSend={(text, files) => { void wsManager.send("s1", text, files); }}
        sessionId="s1" tool="claude-code" model="claude-opus" hideBranchStrip
      />,
    );

    fireEvent.change(input(), { target: { value: "hi" } });
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(input().value).toBe("");
    await waitFor(() => expect(sent).toMatchObject([{ type: "send", session_id: "s1", message: "hi" }]));

    await act(async () => {
      wire.handleSharedEvent({
        data: JSON.stringify({
          type: "external_open", session_id: "s1", open: true, where: "terminal",
          state: "working", release: "guided", can_copy: false,
        }),
      } as MessageEvent);
    });

    expect(input().value).toBe("hi");
    const chat = useChatStore.getState().sessions["s1"]!;
    expect(chat.isStreaming).toBe(false);
    // The bubble of the message is gone, and the error is all that is left.
    // The store keeps an error behind a "Task failed:" lead-in, which its
    // bubble doesn't show (message-content.tsx).
    expect(chat.messages.map((m) => m.content.find((b) => b.type === "text")?.text)).toEqual([
      "Task failed: Open in a terminal. Close it there to continue here.",
    ]);
  });
});

describe("ChatInput — the provider of a terminal-linked session", () => {
  const openPicker = () => fireEvent.click(document.querySelector("[data-model-trigger]")!);
  const provider = (label: string) => screen.getByText(label).closest("button")!;

  it("can't be changed: every other provider is disabled and says why", () => {
    useAppStore.setState({ sessions: [row({ origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" })] });
    renderComposer();
    openPicker();

    for (const other of ["Codex", "Auto"]) {
      expect(provider(other)).toBeDisabled();
      expect(provider(other)).toHaveAttribute("title", PROVIDER_LOCKED);
    }
    fireEvent.click(provider("Codex"));
    fireEvent.click(provider("Auto"));
    expect(screen.queryByText("GPT Codex")).toBeNull();
    expect(updateSession).not.toHaveBeenCalled();
  });

  it("still lets the session pick another model of its own provider", () => {
    const onModelChange = vi.fn();
    useAppStore.setState({ sessions: [row({ origin: "cli" })] });
    render(<ChatInput onSend={vi.fn()} onModelChange={onModelChange} sessionId="s1" tool="claude-code" model="claude-opus" hideBranchStrip />);
    openPicker();

    expect(provider("Claude Code")).toBeEnabled();
    expect(provider("Claude Code")).not.toHaveAttribute("title");
    fireEvent.click(screen.getByRole("option", { name: "Sonnet" }));
    expect(onModelChange).toHaveBeenCalledWith("claude-sonnet");
  });

  it("is locked for a Fleetify session that was once open in a terminal", () => {
    useAppStore.setState({ sessions: [row({ origin: null, external_seen_at: "2026-11-27T10:00:00Z" })] });
    renderComposer();
    openPicker();

    expect(provider("Codex")).toBeDisabled();
  });

  it("can be changed on a session only Fleetify has", () => {
    useAppStore.setState({ sessions: [row()] });
    renderComposer();
    openPicker();

    expect(provider("Codex")).toBeEnabled();
    expect(provider("Codex")).not.toHaveAttribute("title");
    fireEvent.mouseEnter(provider("Codex"));
    fireEvent.click(screen.getByRole("option", { name: "GPT Codex" }));
    expect(updateSession).toHaveBeenCalledWith("s1", expect.objectContaining({ tool: "codex-cli", model_name: "gpt-codex" }));
  });
});

describe("ChatInput — Enhance on a terminal-linked session", () => {
  // R52. Enhance asks the session's own agent to rewrite the draft, as a
  // turn of the session's conversation. A terminal-linked session's
  // conversation is the user's own, and the terminal would show that
  // exchange from then on, so it has no Enhance.
  const ENHANCE_UNAVAILABLE = "Enhance isn't available for a session from a terminal.";
  const DRAFT = "make the flaky test pass";
  const enhance = () => screen.getByText("Enhance prompt").closest("button")!;
  /** The composer of the session `fields` makes, with a draft typed and the
   *  menu that holds Enhance open. */
  const composerWithDraft = (fields: Partial<Session>) => {
    useAppStore.setState({ sessions: [row(fields)] });
    renderComposer();
    fireEvent.change(input(), { target: { value: DRAFT } });
    fireEvent.click(screen.getByTitle("More actions"));
  };
  const pressShortcut = () => fireEvent.keyDown(input(), { key: "i", ctrlKey: true });

  it("is off and says why, and its shortcut starts no rewrite", () => {
    const rewrite = vi.spyOn(wsManager, "enhance").mockResolvedValue("rewritten");
    composerWithDraft({ origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" });

    expect(enhance()).toBeDisabled();
    // On what wraps it: a disabled button shows no tooltip of its own.
    expect(enhance().closest("[title]")).toHaveAttribute("title", ENHANCE_UNAVAILABLE);
    fireEvent.click(enhance());
    pressShortcut();
    expect(rewrite).not.toHaveBeenCalled();
    expect(input().value).toBe(DRAFT);
  });

  it("is off for a Fleetify session that was once open in a terminal", () => {
    const rewrite = vi.spyOn(wsManager, "enhance").mockResolvedValue("rewritten");
    composerWithDraft({ origin: null, external_seen_at: "2026-11-27T10:00:00Z" });

    expect(enhance()).toBeDisabled();
    pressShortcut();
    expect(rewrite).not.toHaveBeenCalled();
  });

  it("works on a session only Fleetify has", () => {
    const rewrite = vi.spyOn(wsManager, "enhance").mockResolvedValue("rewritten");
    composerWithDraft({});

    expect(enhance()).toBeEnabled();
    expect(enhance().closest("[title]")).toBeNull();
    pressShortcut();
    expect(rewrite).toHaveBeenCalledWith("s1", DRAFT);
  });

  it("says why when the backend refuses it for a session the composer hadn't seen linked yet", async () => {
    // The composer's copy of the row is from before the terminal opened it:
    // the backend refuses the rewrite, with the words the menu row shows.
    vi.spyOn(wsManager, "enhance").mockRejectedValue(new Error(ENHANCE_UNAVAILABLE));
    composerWithDraft({});

    pressShortcut();

    expect(await screen.findByText(ENHANCE_UNAVAILABLE)).toBeInTheDocument();
    expect(screen.queryByText("Enhance unavailable, try again")).toBeNull();
    expect(input().value).toBe(DRAFT);
  });
});

describe("ChatInput — the branch strip of a session", () => {
  // R45. Above the input, a session of Fleetify's own shows the branch its
  // work will get: `main ← fleet/<title>-<id>`, dimmed until it exists. A
  // terminal-linked session gets no such branch. Fleetify carves nothing in
  // the folder of a session that runs in a terminal, so its strip shows
  // what that folder is and no more.

  const PLANNED = /fleet\/Fix-the-flaky-test-s1/;
  const strip = (context: { branch: string | null; baseBranch: string | null }) => {
    // GitHub is not connected here, so the strip shows branches alone.
    vi.stubGlobal("electronAPI", {
      getGitContext: vi.fn(async () => ({ ...context, plus: 0, minus: 0, remoteHttpsUrl: null })),
      hasGhCli: vi.fn(async () => ({ ok: false, authed: false })),
    });
    render(
      <ChatInput onSend={vi.fn()} sessionId="s1" sessionTitle="Fix the flaky test"
        projectPath="/work/app" tool="claude-code" model="claude-opus" />,
    );
  };
  const settled = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });

  afterEach(() => { vi.unstubAllGlobals(); vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 }))); });

  it("names the branch Fleetify will carve for a session only Fleetify has", async () => {
    useAppStore.setState({ sessions: [row()] });
    strip({ branch: null, baseBranch: null });

    await waitFor(() => expect(screen.getByText(PLANNED)).toBeInTheDocument());
  });

  it("names no such branch for a terminal-linked session in a folder that is no repo", async () => {
    useAppStore.setState({ sessions: [row({ origin: "cli", external_seen_at: "2026-11-27T10:00:00Z" })] });
    strip({ branch: null, baseBranch: null });
    await settled();

    expect(screen.queryByText(PLANNED)).toBeNull();
    expect(screen.queryByText(/No git/i)).toBeNull();
  });

  it("shows a terminal-linked session's repo on the branch it is on, and no other", async () => {
    useAppStore.setState({ sessions: [row({ origin: null, external_seen_at: "2026-11-27T10:00:00Z" })] });
    strip({ branch: "main", baseBranch: "main" });

    await waitFor(() => expect(screen.getByText("main")).toBeInTheDocument());
    await settled();
    expect(screen.queryByText(PLANNED)).toBeNull();
  });
});
