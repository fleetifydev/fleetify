/**
 * Keeps a click on a link to another site from loading that site in the
 * app's window.
 *
 * The main window must stay on the app (`@/lib/links`). Links the app shows
 * through `MarkdownLink` or `openLink` already go to the system browser, but
 * any other `<a href>` to another site would load in place of the app. This
 * window listener runs first, in the capture phase: it cancels the
 * navigation of every link `linkTarget` calls external, and, once the click
 * has gone through the page, opens the link in the system browser unless the
 * link's own handler already did (`externalOpenCount`).
 *
 * The app's own links and fragments are left to the page. The shell keeps the
 * window on the app as well, for anything that gets past this.
 *
 * A link's own click handler that opens the link must do it through
 * `openExternalUrl` (or `followLink`, `openLink`), and synchronously, during
 * the click: that is how the guard tells it already went. One that called
 * the bridge itself, or opened the link later, got it opened twice.
 */
import { externalOpenCount, linkTarget, openExternalUrl } from "@/lib/links";

/** Installs the guard on `target`; returns a function that removes it. */
export function installLinkGuard(target: Window): () => void {
  const onClick = (event: MouseEvent) => {
    if (event.defaultPrevented || event.button !== 0) return;
    const start = event.target;
    if (!(start instanceof Element)) return;
    const anchor = start.closest("a[href]");
    if (!anchor) return;
    const link = linkTarget(anchor.getAttribute("href"), target.location.href);
    if (link.kind !== "external") return;
    event.preventDefault();
    const opened = externalOpenCount();
    target.setTimeout(() => {
      if (externalOpenCount() === opened) openExternalUrl(link.url);
    }, 0);
  };
  target.addEventListener("click", onClick, true);
  return () => target.removeEventListener("click", onClick, true);
}
