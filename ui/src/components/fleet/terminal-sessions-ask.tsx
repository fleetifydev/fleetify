import { useEffect, useState } from "react";
import { fetchCliSessionsFirstRun, setCliSessionsEnabled } from "@/lib/cli-sessions";

/** How often the question looks again for sessions open in the terminal while
 *  it stands, ms. Each look starts a `claude` per account, in the backend. */
const LOOK_MS = 15_000;

/**
 * The one question a new user gets about the sessions already open in their
 * terminals: Fleet shows none of them until the user says so. One quiet line
 * above the composer, only while there is something to show; "Show them" turns
 * "Show sessions from terminals" on, "Not now" turns it off (Settings can turn
 * it on later). Nothing shows once it is answered, or on an install that
 * already had sessions (the backend only asks on a new one).
 */
export function TerminalSessionsAsk() {
  const [open, setOpen] = useState(0);
  const [answered, setAnswered] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (answered) return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const look = () => {
      fetchCliSessionsFirstRun()
        .then(({ ask, open: n }) => {
          if (cancelled) return;
          if (!ask) { setAnswered(true); return; }
          setOpen(n ?? 0);
          timer = setTimeout(look, LOOK_MS);
        })
        .catch(() => { if (!cancelled) timer = setTimeout(look, LOOK_MS); });
    };
    look();
    return () => { cancelled = true; clearTimeout(timer); };
  }, [answered]);

  const answer = (show: boolean) => {
    setBusy(true);
    setCliSessionsEnabled(show)
      .then(() => setAnswered(true))
      .catch(() => setBusy(false));
  };

  if (answered || open < 1) return null;
  return (
    <div className="fr-tsask" role="group" aria-label="Sessions open in your terminal">
      <span className="fr-tsask__text">
        {open === 1 ? "A Claude Code session is open in your terminal." : `${open} Claude Code sessions are open in your terminal.`}
      </span>
      <button type="button" className="fr-tsask__show" disabled={busy} onClick={() => answer(true)}>
        {open === 1 ? "Show it here" : "Show them here"}
      </button>
      <button type="button" className="fr-tsask__later" disabled={busy} onClick={() => answer(false)}>Not now</button>
    </div>
  );
}
