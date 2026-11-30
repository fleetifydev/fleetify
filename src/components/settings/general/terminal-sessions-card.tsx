/**
 * Terminal sessions card — Settings → General.
 *
 * One switch: whether Claude Code sessions started in a terminal show up in
 * Fleet. It belongs to the backend, not to fleet.config.json: the poller
 * reads it on its next pass, so the card reads and saves it through the
 * backend's settings route (`@/lib/cli-sessions`).
 *
 * The switch is on until the saved choice arrives, because on is the
 * default. A change shows at once; if the save fails, the switch flips back
 * and the row says so.
 */
import { useEffect, useRef, useState } from "react";
import { CardShell, Row, Toggle } from "./_primitives";
import { CONFIG_SAVE_FAILED } from "./_config";
import { fetchCliSessionsEnabled, setCliSessionsEnabled } from "@/lib/cli-sessions";

const TITLE = "Show sessions from terminals";
const DESCRIPTION = "Claude Code sessions you start in a terminal appear in Fleet and stay in sync.";

export function TerminalSessionsCard() {
  const [on, setOn] = useState(true);
  const [error, setError] = useState<string | null>(null);
  // Set by the first change. The saved choice is read at mount, so an answer
  // that arrives after a change is older than the change and must not undo it.
  const changed = useRef(false);
  // One save at a time: two in flight could land in either order and leave
  // the switch disagreeing with the backend.
  const saving = useRef(false);

  useEffect(() => {
    let mounted = true;
    fetchCliSessionsEnabled()
      .then((enabled) => { if (mounted && !changed.current) setOn(enabled); })
      .catch(() => { /* the switch stays on, the default */ });
    return () => { mounted = false; };
  }, []);

  const toggle = async () => {
    if (saving.current) return;
    saving.current = true;
    changed.current = true;
    const next = !on;
    setOn(next);
    try {
      setOn(await setCliSessionsEnabled(next));
      setError(null);
    } catch {
      setOn(!next);
      setError(CONFIG_SAVE_FAILED);
    }
    saving.current = false;
  };

  return (
    <CardShell>
      <Row title={TITLE} desc={DESCRIPTION} error={error} last>
        <Toggle on={on} label={TITLE} onChange={() => void toggle()} />
      </Row>
    </CardShell>
  );
}
