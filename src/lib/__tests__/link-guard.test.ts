/**
 * A click on a link to another site never loads that site in the app's
 * window: the guard opens it in the system browser instead, once, whether or
 * not the link's own handler already did.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { installLinkGuard } from "@/lib/link-guard";
import { openExternalUrl } from "@/lib/links";

const win = window as unknown as {
  electronAPI?: unknown;
  happyDOM?: { setURL(url: string): void };
};
let openExternal: ReturnType<typeof vi.fn>;
let uninstall: () => void;

/** Waits until timers set during the click have run. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

function link(href: string, onClick?: (event: MouseEvent) => void): HTMLAnchorElement {
  const a = document.createElement("a");
  a.href = href;
  a.textContent = "link";
  const inner = document.createElement("span");
  a.appendChild(inner);
  if (onClick) a.addEventListener("click", onClick);
  document.body.appendChild(a);
  return a;
}

function click(target: Element): MouseEvent {
  const event = new MouseEvent("click", { bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
}

beforeEach(() => {
  win.happyDOM?.setURL("http://127.0.0.1:8765/");
  openExternal = vi.fn(() => Promise.resolve(true));
  win.electronAPI = { openExternal };
  uninstall = installLinkGuard(window);
});

afterEach(() => {
  uninstall();
  document.body.innerHTML = "";
});

describe("installLinkGuard", () => {
  it("opens a link to another site in the system browser instead of the window", async () => {
    const a = link("https://example.com/docs");
    const event = click(a.querySelector("span")!);
    expect(event.defaultPrevented).toBe(true);
    await settle();
    expect(openExternal).toHaveBeenCalledTimes(1);
    expect(openExternal).toHaveBeenCalledWith("https://example.com/docs");
  });

  it("opens it once when the link's own handler already did", async () => {
    const a = link("https://example.com/docs", (event) => {
      event.preventDefault();
      openExternalUrl("https://example.com/docs");
    });
    click(a);
    await settle();
    expect(openExternal).toHaveBeenCalledTimes(1);
  });

  it("leaves the app's own links and fragments alone", async () => {
    for (const href of ["/settings", "#usage", "http://127.0.0.1:8765/x"]) {
      const event = click(link(href));
      expect(event.defaultPrevented, href).toBe(false);
    }
    await settle();
    expect(openExternal).not.toHaveBeenCalled();
  });
});
