/**
 * The workspace panes' shared chrome, so every view in the right panel reads
 * as one design (the session details column's): a 44pt header with the
 * view's name, a dim note and quiet icon buttons; an optional toolbar row; list
 * rows; an empty state with an icon, a line and an action; a search field.
 * Styles: globals.css, "Workspace pane kit" (.pk-*).
 *
 * The header's title carries `data-pane-handle`, the grip the grid lets a
 * pane be dragged by (grid.tsx DraggableHandleScope).
 */
import { createContext, useContext } from "react";
import { X, Search } from "lucide-react";
import type { WorkspaceView } from "@/stores/app-store";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { AddViewButton } from "@/components/workspace/panel-views";

/** Set by the tabbed panel (tabs.tsx): the tab names the view and holds its close, so a pane's header becomes
 *  the view's toolbar: no close, no "+", and no title where it would only repeat the tab's. */
export const PaneChromeContext = createContext<{ tabs: boolean; label: string } | null>(null);

/** The spot in the tab bar, beside the panel's own buttons, where the view in front may put its controls (its "…"),
 *  as Claude's terminal does. Null for a view behind, or outside the tabbed panel. */
export const PaneSlotContext = createContext<HTMLElement | null>(null);

export function PaneHeader({ title, note, view, children, lead }: {
  title: React.ReactNode;
  /** a dim word or two after the title: the branch, the folder, a count */
  note?: React.ReactNode;
  /** the view this header closes; omit to show no close button */
  view?: WorkspaceView;
  /** before the title, in place of nothing: a picker, a status mark */
  lead?: React.ReactNode;
  /** the header's buttons, right-aligned, before the close button */
  children?: React.ReactNode;
}) {
  const requestClose = useContext(PaneCloseContext);
  const chrome = useContext(PaneChromeContext);
  const tabs = !!chrome?.tabs;
  const sameAsTab = tabs && typeof title === "string" && title === chrome?.label;
  return (
    <div className={`pk-head${tabs ? " is-sub" : ""}`}>
      {lead}
      <span className="pk-head__title" data-pane-handle="true">
        {!sameAsTab && <span className="pk-head__name">{title}</span>}
        {note != null && note !== "" && <span className="pk-head__note">{note}</span>}
      </span>
      <span className="pk-head__actions">
        {children}
        {view && !tabs && <AddViewButton />}
        {view && !tabs && requestClose && (
          <PaneBtn title="Close" onClick={() => requestClose(view)}><X size={14} /></PaneBtn>
        )}
      </span>
    </div>
  );
}

export function PaneBtn({ title, onClick, disabled, active, children }: {
  title: string; onClick?: () => void; disabled?: boolean; active?: boolean; children: React.ReactNode;
}) {
  return (
    <button type="button" className={`pk-btn${active ? " is-on" : ""}`} title={title} aria-label={title} disabled={disabled}
      onClick={disabled ? undefined : onClick} onMouseDown={e => e.preventDefault()}>
      {children}
    </button>
  );
}

/** A second row under the header: filters, a segmented switch, a path. */
export function PaneToolbar({ children }: { children: React.ReactNode }) {
  return <div className="pk-bar">{children}</div>;
}

/** A segmented switch, as the sidebar's Map / Chat one. */
export function PaneSeg<T extends string>({ value, options, onChange }: { value: T; options: { id: T; label: string }[]; onChange: (v: T) => void }) {
  return (
    <span className="pk-seg" role="radiogroup">
      {options.map(o => (
        <button key={o.id} type="button" role="radio" aria-checked={value === o.id} className={value === o.id ? "is-on" : ""} onClick={() => onChange(o.id)}>{o.label}</button>
      ))}
    </span>
  );
}

export function PaneEmpty({ icon, title, text, action }: { icon: React.ReactNode; title: string; text?: React.ReactNode; action?: React.ReactNode }) {
  return (
    <div className="pk-empty">
      <span className="pk-empty__icon">{icon}</span>
      <span className="pk-empty__title">{title}</span>
      {text && <span className="pk-empty__text">{text}</span>}
      {action && <span className="pk-empty__action">{action}</span>}
    </div>
  );
}

/** The search field of a list (Files, Memories). */
export function PaneSearch({ value, onChange, placeholder, autoFocus }: { value: string; onChange: (v: string) => void; placeholder?: string; autoFocus?: boolean }) {
  return (
    <label className="pk-search">
      <Search size={13} />
      <input value={value} onChange={e => onChange(e.target.value)} placeholder={placeholder ?? "Filter"} spellCheck={false} autoFocus={autoFocus} />
      {value && <button type="button" aria-label="Clear" onClick={() => onChange("")}><X size={12} /></button>}
    </label>
  );
}
