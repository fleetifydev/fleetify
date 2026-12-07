/**
 * PreviewView — the running project, framed.
 *
 * Deliberately NOT a browser: no address bar, no history, no tabs. The user
 * navigates inside their own app; anything more is what the Browser view is
 * for. The URL comes from the dev-server sniffer reading terminal output, and
 * can be pinned by hand when detection misses: a local dev server only
 * (localhost or 127.0.0.1), the hosts the app's Content-Security-Policy lets
 * it frame.
 *
 * An iframe rather than the native webview: the webview renders ABOVE the DOM
 * (see BrowserView), which would occlude this pane's own header for no benefit
 * here — there is nothing to inspect, click-pick, or script.
 */
import { useState } from "react";
import { openExternalUrl } from "@/lib/links";
import { ExternalLink, Globe, Link2, RotateCw } from "lucide-react";
import { useDevServerStore, selectDevUrl, setManualUrl } from "@/stores/dev-server-store";
import { useActiveCwd } from "@/components/workspace/use-active-cwd";
import { PaneBtn, PaneEmpty, PaneHeader } from "@/components/workspace/panes/pane-kit";

/** Accept "localhost:3000" as readily as a full URL. */
function normalise(raw: string): string {
  const t = raw.trim();
  return /^https?:\/\//.test(t) ? t : `http://${t}`;
}

/** The address's host, for the header's note ("localhost:5173"). */
function hostOf(url: string): string { try { return new URL(url).host; } catch { return url; } }


/** Shown when a pinned address isn't a local dev server (`isLoopbackDevUrl`). */
const LOCAL_ONLY = "Preview shows local dev servers only (localhost or 127.0.0.1).";

export function PreviewView() {
  const cwd = useActiveCwd() ?? "";
  const url = useDevServerStore(selectDevUrl(cwd));
  const [draft, setDraft] = useState("");
  const [refused, setRefused] = useState(false);
  // Bumping this remounts the iframe — the only way to force a reload of a
  // cross-origin document we are not allowed to reach into.
  const [reloadNonce, setReloadNonce] = useState(0);

  return (
    <div className="pk-tw-preview">
      <PaneHeader title="Preview" note={url ? hostOf(url) : undefined} view="preview">
        {url && (
          <>
            <PaneBtn title="Reload" onClick={() => setReloadNonce(n => n + 1)}><RotateCw size={13} /></PaneBtn>
            <PaneBtn title="Open in browser" onClick={() => openExternalUrl(url)}><ExternalLink size={13} /></PaneBtn>
            <PaneBtn title="Use a different address" onClick={() => { setManualUrl(cwd, null); setDraft(""); }}><Link2 size={14} /></PaneBtn>
          </>
        )}
      </PaneHeader>

      {url ? (
        <iframe
          key={`${url}#${reloadNonce}`}
          src={url}
          title="preview"
          className="pk-tw-frame"
          sandbox="allow-forms allow-modals allow-popups allow-same-origin allow-scripts"
        />
      ) : cwd ? (
        <PaneEmpty
          icon={<Globe size={18} />}
          title="No dev server yet"
          text="Start one in the terminal and it shows here, or enter its address."
          action={
            <span className="pk-tw-pin">
              <form
                onSubmit={e => {
                  e.preventDefault();
                  if (draft.trim()) setRefused(!setManualUrl(cwd, normalise(draft)));
                }}
                className="pk-tw-pin__form"
              >
                <label className="pk-search">
                  <Globe size={13} />
                  <input
                    value={draft}
                    onChange={e => { setDraft(e.target.value); setRefused(false); }}
                    placeholder="localhost:3000"
                    aria-label="Preview address"
                    spellCheck={false}
                  />
                </label>
                <button type="submit" className="sd-btn is-primary">Open</button>
              </form>
              {refused && (
                <span role="alert" className="pk-tw-pin__err">{LOCAL_ONLY}</span>
              )}
            </span>
          }
        />
      ) : (
        <PaneEmpty
          icon={<Globe size={18} />}
          title="No session open"
          text="Open a session to preview its dev server."
        />
      )}
    </div>
  );
}
