/**
 * A server card's `⋯` menu. It closes on a pick, a click outside or
 * Escape. Its Escape is claimed, so that closing the menu doesn't also close
 * Settings; an Escape that belongs to a dialog (ssh's prompt over Settings)
 * is left to it.
 */
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { MoreHorizontal, Pencil, RefreshCw, SquareTerminal, Trash2 } from "lucide-react";
import { claimEscape, escapeOwnedElsewhere } from "@/hooks/use-escape-to-stop";

export interface MenuActions {
  onEdit(): void;
  onProbe(): void;
  /** A shell on the server, in a terminal dialog. Left out of the menu
   *  when not given. */
  onOpenTerminal?(): void;
  onRemove(): void;
}

export function ConnectionMenu({ name, onEdit, onProbe, onOpenTerminal, onRemove }: MenuActions & { name: string }) {
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    menu.current?.querySelector<HTMLElement>("[role='menuitem']")?.focus();
    const onMouseDown = (e: MouseEvent) => {
      if (!wrap.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || escapeOwnedElsewhere(e)) return;
      claimEscape(e);
      setOpen(false);
      trigger.current?.focus();
    };
    document.addEventListener("mousedown", onMouseDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onMouseDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  /** Up and down move between the items, wrapping around. */
  const onMenuKey = (e: ReactKeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const items = [...(menu.current?.querySelectorAll<HTMLElement>("[role='menuitem']") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const step = e.key === "ArrowDown" ? 1 : -1;
    items[(at + step + items.length) % items.length]?.focus();
  };

  // Focus goes back to the `⋯` button, not to the page, when an item closes
  // the menu; a dialog the item opens takes it from there.
  const pick = (action: () => void) => () => {
    setOpen(false);
    trigger.current?.focus();
    action();
  };

  return (
    <div ref={wrap} style={{ position: "relative", display: "inline-flex" }}>
      <button
        ref={trigger}
        type="button"
        className="s-btn"
        aria-label={`Actions for ${name}`}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        style={{ padding: 6 }}
      >
        <MoreHorizontal size={15} aria-hidden />
      </button>
      {open && (
        <div
          ref={menu}
          role="menu"
          aria-label={`Actions for ${name}`}
          onKeyDown={onMenuKey}
          style={{
            position: "absolute", top: "calc(100% + 4px)", right: 0, zIndex: 20,
            minWidth: 168, padding: 4,
            background: "var(--card)",
            border: "1px solid var(--c-brd)",
            borderRadius: 9,
            boxShadow: "0 10px 30px rgba(0,0,0,0.28), 0 2px 6px rgba(0,0,0,0.16)",
          }}
        >
          <Item icon={<Pencil size={13} aria-hidden />} label="Edit" onClick={pick(onEdit)} />
          <Item icon={<RefreshCw size={13} aria-hidden />} label="Probe again" onClick={pick(onProbe)} />
          {onOpenTerminal && (
            <Item icon={<SquareTerminal size={13} aria-hidden />} label="Open terminal" onClick={pick(onOpenTerminal)} />
          )}
          <Item icon={<Trash2 size={13} aria-hidden />} label="Remove" onClick={pick(onRemove)} danger />
        </div>
      )}
    </div>
  );
}

function Item({ icon, label, onClick, danger }: {
  icon: React.ReactNode;
  label: string;
  onClick(): void;
  danger?: boolean;
}) {
  return (
    <button
      type="button"
      role="menuitem"
      onClick={onClick}
      className={danger ? "s-btn s-btn-danger" : "s-btn"}
      style={{ width: "100%", justifyContent: "flex-start", gap: 8, padding: "6px 9px" }}
    >
      {icon}
      {label}
    </button>
  );
}
