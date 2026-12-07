/**
 * Open an address in the workspace's Browser from elsewhere (the Tasks pane's
 * dev servers). The address waits here until a Browser view takes it, so it
 * works whether or not the Browser is open yet.
 */
let pending: string | null = null;

export const OPEN_BROWSER_EVENT = "fleet:open-browser";

export function openInBrowser(url: string): void {
  pending = url;
  window.dispatchEvent(new CustomEvent(OPEN_BROWSER_EVENT, { detail: { url } }));
}

/** The address waiting to be opened, once: the first Browser view to ask takes it. */
export function takePendingBrowserUrl(): string | null {
  const u = pending;
  pending = null;
  return u;
}
