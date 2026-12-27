/**
 * "Sessions in other apps" card — Settings → General.
 *
 * The main switch: whether the agent sessions the user has open in other
 * apps (a terminal, say) show up in Fleet. Turned off, the ones already there
 * leave it, and come back when it is on again. Under it, one switch per provider
 * the backend can list them for, and whether Fleet may know of them,
 * read-only. They belong to the backend, not to fleet.config.json: the
 * poller reads them on its next pass and Fleet's turns go by them, so the
 * card reads and saves them through the backend's routes
 * (`@/lib/cli-sessions`).
 *
 * The main switch is on until the saved choice arrives, because on is the
 * default. A change shows at once; if the save fails, the switch flips back
 * and the row says so. The switches under it are read once the main one is
 * known to be on, and work the same way; while the main one is off they
 * can't be changed. When they can't be read, the card says so in their
 * place, with a Retry that reads them again.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { CardShell, Row, Toggle } from "./_primitives";
import { CONFIG_SAVE_FAILED } from "./_config";
import {
  fetchCliSessionProviders,
  fetchCliSessionsEnabled,
  fetchFleetAware,
  noteFleetSeesElsewhere,
  sessionsChanged,
  setCliSessionProviderEnabled,
  setCliSessionsEnabled,
  setFleetAware,
  type CliSessionProvider,
} from "@/lib/cli-sessions";

const TITLE = "Show sessions from other apps";
const DESCRIPTION = "Agent sessions you start in other apps, such as a terminal, appear in Fleet and stay in sync.";
const AWARE_TITLE = "Fleet can see them (read-only)";
const AWARE_DESCRIPTION = "Fleet knows which of them are open and what they are doing. It never sends them work or writes to them.";
const UNDER_FAILED = "Couldn't load the rest of these settings.";

/** The key of a row's save and error: a provider's, or the Fleet row's. */
const AWARE = "fleet-aware";
const providerKey = (id: string) => `provider:${id}`;

export function TerminalSessionsCard() {
  const [on, setOn] = useState(true);
  // Whether `on` is what the backend holds, not the default shown meanwhile.
  const [known, setKnown] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Set by the first change. The saved choice is read at mount, so an answer
  // that arrives after a change is older than the change and must not undo it.
  const changed = useRef(false);
  // One save at a time: two in flight could land in either order and leave
  // the switch disagreeing with the backend.
  const saving = useRef(false);

  // The switches under the main one, `null` until read.
  const [providers, setProviders] = useState<CliSessionProvider[] | null>(null);
  const [aware, setAware] = useState<boolean | null>(null);
  // Whether the last read of them failed.
  const [underFailed, setUnderFailed] = useState(false);
  const [rowErrors, setRowErrors] = useState<Record<string, string | null>>({});
  const savingRows = useRef(new Set<string>());
  const under = useRef<"unread" | "reading" | "read">("unread");
  const alive = useRef(true);

  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; };
  }, []);

  useEffect(() => {
    let mounted = true;
    fetchCliSessionsEnabled()
      .then((enabled) => {
        if (mounted && !changed.current) {
          setOn(enabled);
          setKnown(true);
        }
      })
      .catch(() => { /* the switch stays on, the default */ });
    return () => { mounted = false; };
  }, []);

  /** Read the switches under the main one, unless they are read or being
   *  read. State changes only once the answer is in, so an effect can call
   *  it. */
  const readUnder = useCallback(() => {
    if (under.current !== "unread") return;
    under.current = "reading";
    Promise.all([fetchCliSessionProviders(), fetchFleetAware()])
      .then(([list, isAware]) => {
        if (!alive.current) return;
        under.current = "read";
        setProviders(list);
        setAware(isAware);
        setUnderFailed(false);
      })
      .catch(() => {
        under.current = "unread";
        if (alive.current) setUnderFailed(true);
      });
  }, []);

  // What the window tells Fleet follows the switches, and the ones under the
  // main switch are read once it is known to be on. A read that fails is
  // tried again from the card's Retry, or the next time it is on.
  useEffect(() => {
    if (!known) return;
    noteFleetSeesElsewhere(on, aware);
    if (on) readUnder();
  }, [known, on, aware, readUnder]);

  const retryUnder = () => {
    setUnderFailed(false);
    readUnder();
  };

  const toggle = async () => {
    if (saving.current) return;
    saving.current = true;
    changed.current = true;
    const next = !on;
    setOn(next);
    try {
      setOn(await setCliSessionsEnabled(next));
      setKnown(true);
      setError(null);
      sessionsChanged();
    } catch {
      setOn(!next);
      setError(CONFIG_SAVE_FAILED);
    }
    saving.current = false;
  };

  /** Save one switch under the main one: shown at once, flipped back with a
   *  message under its row when the save fails, one save at a time. */
  const saveRow = async (key: string, next: boolean, show: (value: boolean) => void, save: () => Promise<boolean>) => {
    if (savingRows.current.has(key)) return;
    savingRows.current.add(key);
    show(next);
    try {
      show(await save());
      setRowErrors(errors => ({ ...errors, [key]: null }));
    } catch {
      show(!next);
      setRowErrors(errors => ({ ...errors, [key]: CONFIG_SAVE_FAILED }));
    }
    savingRows.current.delete(key);
  };

  const toggleProvider = (provider: CliSessionProvider) => {
    const show = (enabled: boolean) =>
      setProviders(list => list?.map(p => (p.id === provider.id ? { ...p, enabled } : p)) ?? list);
    void saveRow(providerKey(provider.id), !provider.enabled, show, async () => {
      const { enabled } = await setCliSessionProviderEnabled(provider.id, !provider.enabled);
      sessionsChanged();
      return enabled;
    });
  };

  const toggleAware = () => {
    if (aware === null) return;
    void saveRow(AWARE, !aware, setAware, () => setFleetAware(!aware));
  };

  const awareLocked = !on || aware === null;
  return (
    <CardShell>
      <Row title={TITLE} desc={DESCRIPTION} error={error}>
        <Toggle on={on} label={TITLE} onChange={() => void toggle()} />
      </Row>
      {on && underFailed && <UnderFailed onRetry={retryUnder} />}
      {providers?.map(provider => (
        <Row
          key={provider.id}
          title={provider.label}
          desc={`${provider.label} sessions open outside Fleetify.`}
          error={rowErrors[providerKey(provider.id)]}
          disabled={!on}
        >
          <Toggle on={provider.enabled} label={provider.label} disabled={!on} onChange={() => toggleProvider(provider)} />
        </Row>
      ))}
      <Row title={AWARE_TITLE} desc={AWARE_DESCRIPTION} error={rowErrors[AWARE]} disabled={awareLocked} last>
        <Toggle on={aware ?? true} label={AWARE_TITLE} disabled={awareLocked} onChange={toggleAware} />
      </Row>
    </CardShell>
  );
}

/** In place of the switches under the main one when they couldn't be read:
 *  a row that says so, with a Retry. A status, not an alert: nothing the
 *  user did failed. */
function UnderFailed({ onRetry }: { onRetry: () => void }) {
  return (
    <div style={{
      display: "flex", alignItems: "center", justifyContent: "space-between",
      padding: "13px 14px", gap: 16, borderBottom: "1px solid var(--c-brd)",
    }}>
      <div role="status" style={{ flex: 1, minWidth: 0, fontSize: 12, color: "var(--c-err)", lineHeight: 1.5 }}>
        {UNDER_FAILED}
      </div>
      <button type="button" className="s-btn s-btn-outline" onClick={onRetry}>Retry</button>
    </div>
  );
}
