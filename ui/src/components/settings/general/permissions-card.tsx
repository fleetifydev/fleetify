/**
 * Permissions card — Settings → General.
 *
 * One row: allow Bypass permissions mode (and every agent's other
 * no-questions-asked mode, see `isLoudMode`). Off by default, so those modes
 * show locked in the composer's mode menu. Turning it on first shows a
 * warning that has to be accepted; the safe choice is the focused one, so
 * Enter or Escape leaves it off. Turning it off needs no confirmation.
 */
import { useEffect, useRef, useState } from "react";
import { AlertTriangle } from "lucide-react";
import { CardShell, Row, Toggle } from "./_primitives";
import { useBypassPermissions } from "@/lib/bypass-permissions";
import { claimEscape } from "@/hooks/use-escape-to-stop";

const TITLE = "Allow Bypass permissions mode";
const DESC =
  "Lets you pick Bypass permissions (and each agent's mode that never asks) in the mode menu. "
  + "In that mode the agent runs commands and edits files without asking you first.";

export function PermissionsCard() {
  const allowed = useBypassPermissions(s => s.allowed);
  const loaded = useBypassPermissions(s => s.loaded);
  const setAllowed = useBypassPermissions(s => s.setAllowed);
  const [warning, setWarning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Focus goes back to the switch when the warning closes, however it closes.
  const toggleRef = useRef<HTMLDivElement>(null);
  const closeWarning = () => {
    setWarning(false);
    requestAnimationFrame(() => toggleRef.current?.querySelector<HTMLElement>("button, [role=switch], input")?.focus());
  };

  // Opened from a locked mode in the composer: scroll here and outline the
  // card for a moment, so it's clear which switch unlocks it.
  const spotlightAt = useBypassPermissions(s => s.spotlightAt);
  const cardRef = useRef<HTMLDivElement>(null);
  const [lit, setLit] = useState(false);
  const shown = useRef(0);
  useEffect(() => {
    if (!loaded || !spotlightAt || spotlightAt === shown.current || Date.now() - spotlightAt > 5000) return;
    // The cards above load their settings after the page opens and grow as
    // they do, pushing this one down: scroll only once it has stopped
    // moving (or after ~1.5 s), then outline it.
    let raf = 0;
    let off = 0;
    let lastTop = Number.NaN;
    let still = 0;
    const started = performance.now();
    const settle = () => {
      const el = cardRef.current;
      if (!el) return;
      const top = el.getBoundingClientRect().top;
      still = top === lastTop ? still + 1 : 0;
      lastTop = top;
      if (still < 6 && performance.now() - started < 1500) {
        raf = requestAnimationFrame(settle);
        return;
      }
      // Marked here, once it has really happened: React's dev double-run
      // cancels a first pass, and marking it up front skipped the second.
      shown.current = spotlightAt;
      el.scrollIntoView({ behavior: "smooth", block: "center" });
      setLit(true);
      off = window.setTimeout(() => setLit(false), 3000);
    };
    raf = requestAnimationFrame(settle);
    return () => { cancelAnimationFrame(raf); window.clearTimeout(off); };
  }, [loaded, spotlightAt]);

  const save = (next: boolean) => {
    setError(null);
    setAllowed(next).catch(e => setError(e instanceof Error ? e.message : String(e)));
  };

  if (!loaded) {
    return <CardShell><div style={{ padding: 16, fontSize: 13, color: "var(--c-low)" }}>Loading…</div></CardShell>;
  }

  return (
    <div
      ref={cardRef}
      style={{
        borderRadius: 10,
        outline: lit ? "1.5px solid rgba(255,255,255,0.85)" : "1.5px solid transparent",
        outlineOffset: 3,
        transition: "outline-color 0.4s ease",
        marginBottom: 22,
      }}
    >
    <CardShell>
      <Row title={TITLE} desc={DESC} error={error} last>
        <div ref={toggleRef} style={{ display: "contents" }}>
          <Toggle on={allowed} label={TITLE}
                  onChange={() => (allowed ? save(false) : setWarning(true))} />
        </div>
      </Row>
      {warning && (
        <BypassWarning
          onAccept={() => { closeWarning(); save(true); }}
          onCancel={closeWarning}
        />
      )}
    </CardShell>
    </div>
  );
}

function BypassWarning({ onAccept, onCancel }: { onAccept: () => void; onCancel: () => void }) {
  const cancelRef = useRef<HTMLButtonElement>(null);
  const acceptRef = useRef<HTMLButtonElement>(null);
  useEffect(() => { cancelRef.current?.focus(); }, []);
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (e.key === "Escape") { claimEscape(e); onCancel(); return; }
      // Keep Tab between the two buttons: nothing behind the scrim may take
      // focus, or Enter there would act on a control the user can't see.
      if (e.key === "Tab") {
        e.preventDefault();
        const next = document.activeElement === cancelRef.current ? acceptRef.current : cancelRef.current;
        next?.focus();
      }
    };
    document.addEventListener("keydown", h);
    return () => document.removeEventListener("keydown", h);
  }, [onCancel]);

  return (
    <div
      onClick={onCancel}
      style={{
        position: "fixed", inset: 0, zIndex: 200,
        background: "rgba(0,0,0,0.55)",
        display: "flex", alignItems: "center", justifyContent: "center",
        padding: 20,
      }}
    >
      <div
        onClick={e => e.stopPropagation()}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="bypass-warning-title"
        style={{
          width: "100%", maxWidth: 440,
          background: "var(--sidebar)",
          border: "1px solid rgba(229,83,75,0.45)",
          borderRadius: 12,
          padding: 18,
          boxShadow: "0 20px 50px rgba(0,0,0,0.45)",
          color: "var(--c-high)",
        }}
      >
        <h2 id="bypass-warning-title" style={{
          margin: 0, display: "flex", alignItems: "center", gap: 8,
          fontSize: 14, fontWeight: 600, color: "rgb(240,113,104)",
        }}>
          <AlertTriangle size={15} />
          Bypass permissions mode
        </h2>
        <div style={{ marginTop: 10, fontSize: 12.5, color: "var(--c-med)", lineHeight: 1.55, display: "flex", flexDirection: "column", gap: 8 }}>
          <p style={{ margin: 0 }}>
            In Bypass permissions mode the agent does not ask before it runs commands, edits or
            deletes files, or reaches the network. Nothing stops a wrong or harmful command.
          </p>
          <p style={{ margin: 0 }}>
            Use it only in a sandbox: a container or VM with limited internet access that you can
            easily restore if something breaks.
          </p>
          <p style={{ margin: 0 }}>
            By turning it on, you take responsibility for everything an agent does in this mode.
          </p>
        </div>
        <div style={{ display: "flex", justifyContent: "flex-end", gap: 6, marginTop: 18 }}>
          <button ref={cancelRef} onClick={onCancel} style={btn}>No, keep it off</button>
          <button
            ref={acceptRef}
            onClick={onAccept}
            style={{
              ...btn,
              background: "rgba(229,83,75,0.16)",
              borderColor: "rgba(229,83,75,0.40)",
              color: "rgb(240,140,132)",
            }}
          >Yes, I accept</button>
        </div>
      </div>
    </div>
  );
}

const btn: React.CSSProperties = {
  display: "inline-flex", alignItems: "center",
  padding: "5px 11px", height: 27,
  background: "transparent",
  border: "1px solid var(--sidebar-border)",
  borderRadius: 7,
  color: "var(--c-high)",
  fontSize: 11.5, fontWeight: 500, fontFamily: "inherit",
  cursor: "pointer",
};
