/**
 * "Sessions in other apps" card — Settings → General.
 *
 * The main switch: whether the agent sessions the user has open in other
 * apps (a terminal, say) show up in Fleet. Under it, one switch per provider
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
 * can't be changed.
 */
import { useEffect, useRef, useState } from "react";
import { CardShell, Row, Toggle } from "./_primitives";
import { CONFIG_SAVE_FAILED } from "./_config";
import {
  fetchCliSessionProviders,
  fetchCliSessionsEnabled,
  fetchFleetAware,
  noteFleetSeesElsewhere,
  setCliSessionProviderEnabled,
  setCliSessionsEnabled,
  setFleetAware,
  type CliSessionProvider,
} from "@/lib/cli-sessions";

const TITLE = "Show sessions from other apps";
const DESCRIPTION = "Agent sessions you start in other apps, such as a terminal, appear in Fleet and stay in sync.";
const AWARE_TITLE = "Fleet can see them (read-only)";
const AWARE_DESCRIPTION = "Fleet knows which of them are open and what they are doing. It never sends them work or writes to them.";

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

  // What the window tells Fleet follows the switches, and the ones under the
  // main switch are read once it is known to be on. A read that fails is
  // tried again the next time it is.
  useEffect(() => {
    if (!known) return;
    noteFleetSeesElsewhere(on, aware);
    if (!on || under.current !== "unread") return;
    under.current = "reading";
    Promise.all([fetchCliSessionProviders(), fetchFleetAware()])
      .then(([list, isAware]) => {
        if (!alive.current) return;
        under.current = "read";
        setProviders(list);
        setAware(isAware);
      })
      .catch(() => { under.current = "unread"; });
  }, [known, on, aware]);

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
    void saveRow(providerKey(provider.id), !provider.enabled, show,
      async () => (await setCliSessionProviderEnabled(provider.id, !provider.enabled)).enabled);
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
