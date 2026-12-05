import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, screen, fireEvent, act, cleanup } from "@testing-library/react";

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/api")>();
  return {
    ...actual,
    enhancePrompt: vi.fn(async () => ({ no_op: true, enhanced: "", rationale: null })),
    apiFetch: vi.fn(async () => new Response("[]", { status: 200 })),
  };
});

import { BrowserView } from "@/components/workspace/views/browser-view";
import { ChatInput } from "@/components/chat/chat-input";
import { useAppStore } from "@/stores/app-store";

type Invoke = ReturnType<typeof vi.fn>;

type Socket = { onmessage: ((ev: { data: string }) => void) | null };
/** The sockets the view opened: the mirror of the agent's browser. */
const sockets: Socket[] = [];
let invoke: Invoke;
/** The view's `browser-embed:pick` listeners. */
const pickListeners = new Set<(e: { payload: unknown }) => void>();

/** What the shell's browser_embed_navigate answers. */
let navigateAnswer: { ok: boolean; error?: string } = { ok: true };

beforeEach(() => {
  sockets.length = 0;
  pickListeners.clear();
  navigateAnswer = { ok: true };
  invoke = vi.fn(async (cmd: string) => {
    // The app's ports, as a debug build has them: the backend's and Vite's.
    if (cmd === "browser_url_app_ports") return [8765, 3000];
    if (cmd === "browser_embed_navigate") return navigateAnswer;
    return { ok: true };
  });
  (window as unknown as { __TAURI__?: unknown }).__TAURI__ = {
    core: { invoke },
    event: {
      listen: vi.fn(async (name: string, cb: (e: { payload: unknown }) => void) => {
        if (name !== "browser-embed:pick") return () => {};
        pickListeners.add(cb);
        return () => { pickListeners.delete(cb); };
      }),
    },
  };
  vi.stubGlobal("WebSocket", class {
    static OPEN = 1;
    readyState = 1;
    onmessage: ((ev: { data: string }) => void) | null = null;
    onclose: unknown = null;
    constructor() { sockets.push(this); }
    send() {}
    close() {}
  });
});

afterEach(() => {
  cleanup();
  delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
  vi.unstubAllGlobals();
});

/** The view, with its mirror socket open. */
async function renderView() {
  render(<BrowserView />);
  await act(async () => {});
  expect(sockets).toHaveLength(1);
}

/** The agent's browser reporting it is on `url`. */
const agentOn = (url: string) => act(() => {
  sockets[0]!.onmessage!({ data: JSON.stringify({ type: "url", url }) });
});

const opened = () => invoke.mock.calls
  .filter(([cmd]) => cmd === "browser_embed_create" || cmd === "browser_embed_navigate")
  .map(([, args]) => (args as { url: string }).url);

describe("The Browser panel's mirror of the agent's browser", () => {
  it("follows the agent to a web page", async () => {
    await renderView();
    agentOn("https://example.com/");
    expect(opened()).toEqual(["https://example.com/"]);
  });

  it("never follows it to a URL the policy refuses", async () => {
    await renderView();
    for (const url of [
      "file:///etc/passwd",
      "javascript:alert(1)",
      "http://169.254.169.254/latest/meta-data/",
      `${window.location.origin}/`,
      // The backend's port, which only the shell knows in a debug build.
      "http://127.0.0.1:8765/",
    ]) {
      agentOn(url);
    }
    expect(opened()).toEqual([]);
  });

  it("never shows a refused address in the address bar either", async () => {
    await renderView();
    agentOn("http://127.0.0.1:8765/");
    const bar = screen.getByPlaceholderText("Search or enter URL") as HTMLInputElement;
    expect(bar.value).not.toBe("http://127.0.0.1:8765/");
  });

  it("shows the shell's refusal when it won't navigate the open page", async () => {
    await renderView();
    agentOn("https://example.com/");
    await act(async () => {});
    navigateAnswer = { ok: false, error: "only http and https URLs can be opened in the browser" };
    agentOn("https://example.org/");
    await act(async () => {});
    expect(screen.getByText(/only http and https URLs can be opened/)).toBeInTheDocument();
  });
});

/** The in-page picker posting `msg`, as the native webview does. */
const post = (msg: object) => act(() => {
  for (const listener of pickListeners) listener({ payload: encodeURIComponent(JSON.stringify(msg)) });
});

/** The composer focuses itself on the next animation frame. Wait two. */
const nextFrames = () => act(async () => {
  for (let i = 0; i < 2; i++) await new Promise((resolve) => requestAnimationFrame(() => resolve(null)));
});

/** Loads a dev server's page in the view, which enables Select, then arms it. */
async function armSelect() {
  const url = screen.getByPlaceholderText("Search or enter URL");
  fireEvent.change(url, { target: { value: "localhost:5173" } });
  fireEvent.keyDown(url, { key: "Enter" });
  await act(async () => {});
  fireEvent.click(screen.getByTitle(/^Select(: each click copies| an element)/));
}

describe("A browser pick", () => {
  beforeEach(() => {
    useAppStore.setState({ splitPaneIds: [], focusedPaneIdx: 0, activeSessionId: "agent-a" });
  });

  it("never sends the turn itself: the element and its prompt wait in the composer", async () => {
    const onSend = vi.fn();
    render(
      <>
        <ChatInput onSend={onSend} sessionId="agent-a" placeholder="composer" />
        <BrowserView />
      </>,
    );
    await armSelect();
    post({ selector: "button.save", text: "Save", url: "http://localhost:5173/", prompt: "say hi", submit: true });
    await nextFrames();
    expect(onSend).not.toHaveBeenCalled();
    expect((screen.getByPlaceholderText("composer") as HTMLTextAreaElement).value).toBe("say hi");
    expect(screen.getByTitle("button.save · http://localhost:5173/")).toBeInTheDocument();
  });

  it("an element-ref event that asks to send is staged too", async () => {
    const onSend = vi.fn();
    render(<ChatInput onSend={onSend} sessionId="agent-a" placeholder="composer" />);
    act(() => {
      window.dispatchEvent(new CustomEvent("fleet:add-element-ref", {
        detail: { selector: "a", text: "", url: "", prompt: "say hi", autosend: true },
      }));
    });
    await nextFrames();
    expect(onSend).not.toHaveBeenCalled();
    expect((screen.getByPlaceholderText("composer") as HTMLTextAreaElement).value).toBe("say hi");
  });

  it("takes only text from the page: a prompt that isn't text is dropped", async () => {
    render(
      <>
        <ChatInput onSend={vi.fn()} sessionId="agent-a" placeholder="composer" />
        <BrowserView />
      </>,
    );
    await armSelect();
    post({ selector: { not: "text" }, tag: "button", url: 7, prompt: { not: "text" } });
    await nextFrames();
    expect((screen.getByPlaceholderText("composer") as HTMLTextAreaElement).value).toBe("");
    expect(screen.getByTitle("button")).toBeInTheDocument();
  });
});

describe("A copy message from the page", () => {
  let writeText: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(globalThis.navigator, "clipboard", { value: { writeText }, configurable: true });
  });
  afterEach(() => {
    try { localStorage.removeItem("fleet:browser-select-mode"); } catch { /* none */ }
  });

  const copy = { action: "copy", kind: "fallback", value: "copied text" };

  it("reaches the clipboard while Select is armed in a copy mode", async () => {
    localStorage.setItem("fleet:browser-select-mode", "copy:css");
    render(<BrowserView />);
    await armSelect();
    post(copy);
    await act(async () => {});
    expect(writeText).toHaveBeenCalledWith("copied text");
  });

  it("is ignored while Select is off", async () => {
    localStorage.setItem("fleet:browser-select-mode", "copy:css");
    render(<BrowserView />);
    await act(async () => {});
    post(copy);
    await act(async () => {});
    expect(writeText).not.toHaveBeenCalled();
  });

  it("is ignored while Select is armed to ask", async () => {
    localStorage.setItem("fleet:browser-select-mode", "ask");
    render(<BrowserView />);
    await armSelect();
    post(copy);
    await act(async () => {});
    expect(writeText).not.toHaveBeenCalled();
  });
});
