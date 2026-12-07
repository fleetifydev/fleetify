import { useState, useEffect, useRef, useCallback } from "react";
import { ChevronDown, SquareCode } from "lucide-react";

interface DetectedEditor { id: string; label: string }

/** Top-right "Open in…" control. Probes installed editors once on mount,
 *  launches the given project path in the picked editor, and falls back to
 *  the OS folder opener when no editor is on PATH. Renders nothing when
 *  there's no project path to open (e.g. the Fleet hub with no agent). */
export function OpenInMenu({ projectPath }: { projectPath?: string | null }) {
  const [editors, setEditors] = useState<DetectedEditor[] | null>(null);
  const [open, setOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!projectPath) return;
    let cancelled = false;
    window.fleetify?.detectEditors?.()
      .then((r) => { if (!cancelled) setEditors(r.editors ?? []); })
      .catch(() => { if (!cancelled) setEditors([]); });
    return () => { cancelled = true; };
  }, [projectPath]);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  const launch = useCallback((id: string) => {
    if (projectPath) void window.fleetify?.openInEditor?.(id, projectPath);
    setOpen(false);
  }, [projectPath]);

  const openFolder = useCallback(() => {
    if (projectPath) void window.electronAPI?.openPath?.(projectPath);
    setOpen(false);
  }, [projectPath]);

  if (!projectPath) return null;

  // Three states: `null` = still probing, `[]` = probed but none found,
  // a non-empty array = the detected editors. Distinguishing the first
  // two matters so the menu doesn't flash the "Open folder" fallback
  // while detection is still in flight.
  const detecting = editors === null;
  const soloEditor = editors?.length === 1 ? editors[0] : undefined;
  const faceLabel = soloEditor ? `Open in: ${soloEditor.label}` : "Open in";

  return (
    <div ref={wrapRef} style={{ position: "relative" }}>
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        onMouseDown={(e) => e.preventDefault()}
        title="Open the project in an editor"
        className={`chat-head-btn chat-head-btn--text${open ? " is-on" : ""}`}
      >
        <SquareCode size={15} strokeWidth={1.75} />
        <span>{faceLabel}</span>
        <ChevronDown size={12} strokeWidth={2} className="chat-head-btn__chev" />
      </button>
      {open && (
        <div role="menu" className="ctx-menu open-in-menu">
          {detecting ? (
            <div className="ctx-note" aria-disabled>Detecting editors…</div>
          ) : editors.length > 0 ? editors.map((ed) => (
            <button key={ed.id} type="button" className="ctx-row"
              onClick={() => launch(ed.id)} onMouseDown={(e) => e.preventDefault()}>
              <span className="ctx-row__label">{ed.label}</span>
            </button>
          )) : (
            <button type="button" className="ctx-row"
              onClick={openFolder} onMouseDown={(e) => e.preventDefault()}>
              <span className="ctx-row__label">Open folder</span>
            </button>
          )}
        </div>
      )}
    </div>
  );
}
