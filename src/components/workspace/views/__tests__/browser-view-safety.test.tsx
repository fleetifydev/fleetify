import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, act, cleanup } from "@testing-library/react";

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));

import { BrowserView } from "@/components/workspace/views/browser-view";

type Invoke = ReturnType<typeof vi.fn>;

type Socket = { onmessage: ((ev: { data: string }) => void) | null };
/** The sockets the view opened: the mirror of the agent's browser. */
const sockets: Socket[] = [];
let invoke: Invoke;

beforeEach(() => {
  sockets.length = 0;
  invoke = vi.fn(async () => ({ ok: true }));
  (window as unknown as { __TAURI__?: unknown }).__TAURI__ = {
    core: { invoke },
    event: { listen: vi.fn(async () => () => {}) },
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
    ]) {
      agentOn(url);
    }
    expect(opened()).toEqual([]);
  });
});
