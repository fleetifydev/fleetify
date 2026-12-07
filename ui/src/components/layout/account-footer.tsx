/**
 * AccountFooter — shared user-row for Fleet, Settings, and Library sidebars.
 *
 * Settings and Library: the row opens Settings → Account (Settings passes
 * onClickAccount to switch its own tab) and carries a theme toggle that cycles
 * System → Light → Dark.
 *
 * Fleet's sidebar passes `menu`: the row is the account (avatar, name, a
 * chevron) and opens a menu above it, as the sign-in pages' sidebar does:
 * the signed-in email, then Settings, help, feedback, Appearance (its own
 * page in the menu) and Account in one group, and Log out apart.
 */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Sun, Moon, Monitor, ChevronsUpDown, ChevronRight, ChevronLeft, Check, LogOut, UserRound } from "lucide-react";
import { useThemeStore, type ThemeMode } from "@/stores/theme-store";
import { claimEscape } from "@/hooks/use-escape-to-stop";

export interface AccountMenuItem {
  icon: ReactNode;
  label: string;
  onClick: () => void;
  /** the key that does the same, printed at the row's end */
  shortcut?: string;
  /** a mark at the row's end for a row that leaves the app (help docs) */
  trailing?: ReactNode;
}

export interface AccountFooterProps {
  /**
   * Called when the user row (not the theme toggle) is clicked.
   * Default: dispatches `fleet:open-settings` with `{ tab: "Account" }`.
   */
  onClickAccount?: () => void;
  /** When set, the row opens the account menu with these rows after the
   *  email (Settings, help, feedback). */
  menu?: AccountMenuItem[];
}

function readUser(): { name?: string; email?: string } | null {
  const raw = localStorage.getItem("fleet:user");
  if (!raw) return null;
  try { return JSON.parse(raw); } catch { return null; }
}

const THEMES: { mode: ThemeMode; label: string; Icon: typeof Sun }[] = [
  { mode: "system", label: "System", Icon: Monitor },
  { mode: "light", label: "Light", Icon: Sun },
  { mode: "dark", label: "Dark", Icon: Moon },
];

async function logOut() {
  try { await window.fleetify?.signOut(); } finally { window.dispatchEvent(new Event("fleet:logout")); }
}

export function AccountFooter({ onClickAccount, menu }: AccountFooterProps = {}) {
  const [open, setOpen] = useState(false);
  const [sub, setSub] = useState(false);
  const boxRef = useRef<HTMLDivElement>(null);
  const rowRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      const t = e.target as Node;
      if (boxRef.current?.contains(t) || menuRef.current?.contains(t)) return;
      setOpen(false); setSub(false);
    };
    // Claim it: closing the menu must not also stop a stream or deny a permission card.
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { claimEscape(e); setOpen(false); setSub(false); } };
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", away); document.removeEventListener("keydown", esc); };
  }, [open]);
  const user = readUser();
  const displayName: string = user?.name ?? user?.email?.split("@")[0] ?? "User";
  const initials = displayName.trim().split(/\s+/).map((w: string) => w[0]).slice(0, 2).join("").toUpperCase() || "U";
  const mode = useThemeStore((s) => s.mode);
  const setMode = useThemeStore((s) => s.setMode);
  const cycleMode = useThemeStore((s) => s.cycleMode);
  const ThemeIcon = mode === "light" ? Sun : mode === "dark" ? Moon : Monitor;
  const modeLabel = mode === "system" ? "System" : mode === "dark" ? "Dark" : "Light";

  const openAccount = onClickAccount ?? (() =>
    window.dispatchEvent(new CustomEvent("fleet:open-settings", { detail: { tab: "Account" } }))
  );

  const avatar = <span className="account-row__avatar">{initials}</span>;

  if (!menu) {
    return (
      <button type="button" className="account-row" onClick={openAccount}>
        {avatar}
        <span className="account-row__name">{displayName}</span>
        <span
          role="button"
          aria-label={`Theme: ${modeLabel} — click to switch`}
          title={`Theme: ${modeLabel} — click to switch`}
          className="account-row__end"
          onClick={(e) => { e.stopPropagation(); cycleMode(); }}
        >
          <ThemeIcon size={14} />
        </span>
      </button>
    );
  }

  const pick = (fn: () => void) => () => { setOpen(false); setSub(false); fn(); };
  // Drawn over the window (a portal) but kept inside the sidebar's width: on
  // macOS the sidebar is see-through, and so is the menu, so the desktop's
  // blur shows through both in the same tone. Appearance opens in place (the
  // menu turns to its page) rather than beside it, over the page.
  const place = rowRef.current?.getBoundingClientRect();
  const row = (key: string, icon: ReactNode, label: string, onClick: () => void, end?: ReactNode, extra?: object) => (
    <button key={key} type="button" role="menuitem" onClick={onClick} {...extra}>
      <span className="account-menu__icon">{icon}</span>
      <span className="account-menu__label">{label}</span>
      {end}
    </button>
  );
  const menuEl = open && place && createPortal(
    <div ref={menuRef} role="menu" className="account-menu"
      style={{ left: place.left, bottom: window.innerHeight - place.top + 6, width: place.width }}>
      {sub ? (
        <div className="account-menu__page" key="appearance">
          {row("back", <ChevronLeft size={16} strokeWidth={1.75} />, "Appearance", () => setSub(false), undefined, { className: "account-menu__back" })}
          <div className="account-menu__sep" role="separator" />
          {THEMES.map(({ mode: m, label, Icon }) => row(m, <Icon size={16} strokeWidth={1.75} />, label, () => setMode(m),
            <span className="account-menu__key">{mode === m && <Check size={14} />}</span>,
            { role: "menuitemradio", "aria-checked": mode === m }))}
        </div>
      ) : (
        <div className="account-menu__page" key="main">
          {user?.email && <div className="account-menu__email">{user.email}</div>}
          {menu.map(it => row(it.label, it.icon, it.label, pick(it.onClick),
            <>
              {it.shortcut && <span className="account-menu__key">{it.shortcut}</span>}
              {it.trailing && <span className="account-menu__key">{it.trailing}</span>}
            </>))}
          {row("appearance", <ThemeIcon size={16} strokeWidth={1.75} />, "Appearance", () => setSub(true),
            <><span className="account-menu__key">{modeLabel}</span><span className="account-menu__chev"><ChevronRight size={14} /></span></>,
            { "aria-haspopup": "menu" })}
          {row("account", <UserRound size={16} strokeWidth={1.75} />, "Account", pick(openAccount))}
          <div className="account-menu__sep" role="separator" />
          {row("logout", <LogOut size={16} strokeWidth={1.75} />, "Log out", pick(() => { void logOut(); }))}
        </div>
      )}
    </div>,
    document.body,
  );
  return (
    <div ref={boxRef} style={{ position: "relative" }}>
      {menuEl}
      {/* the first-launch tour's Settings step points here: Settings opens from this menu */}
      <button ref={rowRef} type="button" className={`account-row is-menu${open ? " is-open" : ""}`} data-tour="settings"
        onClick={() => { setOpen(o => !o); setSub(false); }} aria-haspopup="menu" aria-expanded={open}>
        {avatar}
        <span className="account-row__name">{displayName}</span>
        <span className="account-row__end"><ChevronsUpDown size={13} /></span>
      </button>
    </div>
  );
}
