import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { render, fireEvent, act, cleanup, within } from "@testing-library/react";

vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/api")>();
  return { ...actual, apiFetch: vi.fn(async () => new Response("[]", { status: 200 })) };
});

import { BrowserView, BrowserHostOpenContext } from "@/components/workspace/views/browser-view";

type Rect = { x: number; y: number; width: number; height: number };
const HIDDEN: Rect = { x: 0, y: 0, width: 1, height: 1 };
const MAIN: Rect = { x: 600, y: 40, width: 400, height: 500 };
const SPLIT: Rect = { x: 100, y: 40, width: 300, height: 500 };

/** Where each host's slot is on screen, by its `data-host`. */
const slots = new Map<string, Rect>();
/** Where the native webview is: the rect of the last create or set_bounds the shell applied. */
let native: Rect | null;
/** While set, the shell holds each set_bounds until the test finishes it. */
let holdBounds: boolean;
/** The set_bounds requests the shell holds, oldest first. Finishing one applies it. */
let held: (() => void)[];
let invoke: ReturnType<typeof vi.fn>;

const rectOf = (args: unknown): Rect => {
  const { x, y, width, height } = args as Rect;
  return { x, y, width, height };
};

beforeEach(() => {
  slots.clear();
  native = null;
  holdBounds = false;
  held = [];
  invoke = vi.fn(async (cmd: string, args?: unknown) => {
    if (cmd === "browser_url_app_ports") return [];
    if (cmd === "browser_embed_create") { native = rectOf(args); return { ok: true }; }
    if (cmd === "browser_embed_set_bounds") {
      const rect = rectOf(args);
      if (!holdBounds) { native = rect; return { ok: true }; }
      return new Promise((resolve) => held.push(() => { native = rect; resolve({ ok: true }); }));
    }
    return { ok: true };
  });
  (window as unknown as { __TAURI__?: unknown }).__TAURI__ = {
    core: { invoke },
    event: { listen: vi.fn(async () => () => {}) },
  };
  vi.stubGlobal("WebSocket", class {
    static OPEN = 1;
    readyState = 1;
    onmessage: unknown = null;
    onclose: unknown = null;
    send() {}
    close() {}
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const host = this.closest<HTMLElement>("[data-host]")?.dataset.host;
    const r = (host && slots.get(host)) || { x: 0, y: 0, width: 0, height: 0 };
    return { left: r.x, top: r.y, x: r.x, y: r.y, width: r.width, height: r.height, right: r.x + r.width, bottom: r.y + r.height, toJSON: () => r } as DOMRect;
  });
});

afterEach(async () => {
  // Nothing may stay in flight: the views share one queue of bounds.
  holdBounds = false;
  await finishNewestFirst();
  cleanup();
  delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The shell finishing the requests it holds, the newest first, and then
 *  any each finish lets the view send. */
async function finishNewestFirst() {
  for (;;) {
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
    if (!held.length) return;
    const batch = held.splice(0).reverse();
    for (const finish of batch) finish();
  }
}

/** A few of the view's per-frame layout checks. */
const nextFrames = () => act(async () => {
  for (let i = 0; i < 3; i++) await new Promise((resolve) => requestAnimationFrame(() => resolve(null)));
});

/** The main right panel's view (open while `open`), and, with `split`, a split pane's beside it. */
function Layout({ open, split = false }: { open: boolean; split?: boolean }) {
  return (
    <>
      <BrowserHostOpenContext.Provider value={open}>
        <div data-host="main"><BrowserView /></div>
      </BrowserHostOpenContext.Provider>
      {split && <div data-host="split"><BrowserView /></div>}
    </>
  );
}

/** Opens a page in the view inside `host`, which creates (or takes over) the native webview. */
async function openPage(container: HTMLElement, host: string) {
  const view = within(container.querySelector<HTMLElement>(`[data-host="${host}"]`)!);
  const url = view.getByPlaceholderText("Search or enter URL");
  fireEvent.change(url, { target: { value: "https://example.com/" } });
  fireEvent.keyDown(url, { key: "Enter" });
  await finishNewestFirst();
}

describe("The browser panel closing and opening", () => {
  it("tucks the page away while closed and puts it back over the slot on open", async () => {
    slots.set("main", MAIN);
    const { container, rerender } = render(<Layout open />);
    await openPage(container, "main");
    expect(native).toEqual(MAIN);

    rerender(<Layout open={false} />);
    await finishNewestFirst();
    expect(native).toEqual(HIDDEN);

    rerender(<Layout open />);
    await finishNewestFirst();
    expect(native).toEqual(MAIN);
  });

  it("keeps the page tucked away while a popover is open, even when the panel opens again", async () => {
    slots.set("main", MAIN);
    const { container, rerender } = render(<Layout open />);
    await openPage(container, "main");
    fireEvent.click(within(container).getByTitle("More"));
    await finishNewestFirst();
    await nextFrames();
    expect(native).toEqual(HIDDEN);

    rerender(<Layout open={false} />);
    await finishNewestFirst();
    rerender(<Layout open />);
    await finishNewestFirst();
    await nextFrames();
    expect(native).toEqual(HIDDEN);

    fireEvent.keyDown(document, { key: "Escape" });
    await nextFrames();
    expect(native).toEqual(MAIN);
  });

  it("tucks away a page opened while the panel is closed, as the agent's mirror opens one", async () => {
    slots.set("main", MAIN);
    const { container } = render(<Layout open={false} />);
    await openPage(container, "main");
    expect(native).toEqual(HIDDEN);
  });

  it("ends with the page shown when a close and a reopen finish in the wrong order", async () => {
    slots.set("main", MAIN);
    const { container, rerender } = render(<Layout open />);
    await openPage(container, "main");

    holdBounds = true;
    rerender(<Layout open={false} />);
    rerender(<Layout open />);
    await finishNewestFirst();
    await nextFrames();
    expect(native).toEqual(MAIN);
  });
});

describe("A browser in a split pane beside the main panel's", () => {
  it("stays shown when the main panel closes", async () => {
    slots.set("main", MAIN);
    slots.set("split", SPLIT);
    const { container, rerender } = render(<Layout open split />);
    await openPage(container, "main");
    await openPage(container, "split");
    expect(native).toEqual(SPLIT);

    rerender(<Layout open={false} split />);
    await finishNewestFirst();
    await nextFrames();
    expect(native).toEqual(SPLIT);
  });

  it("takes the page back when the main panel, which last placed it, closes", async () => {
    slots.set("main", MAIN);
    slots.set("split", SPLIT);
    const { container, rerender } = render(<Layout open split />);
    await openPage(container, "main");
    await openPage(container, "split");
    // The main panel's slot moves, so the page goes back over it.
    const moved = { ...MAIN, width: 450 };
    slots.set("main", moved);
    act(() => { window.dispatchEvent(new Event("resize")); });
    await finishNewestFirst();
    expect(native).toEqual(moved);

    rerender(<Layout open={false} split />);
    await finishNewestFirst();
    await nextFrames();
    expect(native).toEqual(SPLIT);
  });
});
