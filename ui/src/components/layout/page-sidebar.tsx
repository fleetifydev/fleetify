import type { ReactNode } from "react";
import { ChevronLeft } from "lucide-react";
import { usesInAppTitleBar } from "@/lib/utils";
import { SidebarShell } from "./sidebar-shell";
import { AccountFooter } from "./account-footer";

/** The sidebar of a full-window page (Settings, Library), dressed as Fleet's:
 *  flush to the window's edges and see-through on macOS (the page's root
 *  carries `side-page` and `--sb-w`, globals.css), the window buttons' row with
 *  a back button beside them, the page's name, its rows, and the account row
 *  with its menu at the foot. `footerRows` sit above the account row. */
export function PageSidebar({ title, width, onBack, footerRows, onClickAccount, children }: {
  title: string;
  width: number;
  onBack: () => void;
  footerRows?: ReactNode;
  /** the account menu's Account row (Settings opens its own tab) */
  onClickAccount?: () => void;
  children: ReactNode;
}) {
  const back = usesInAppTitleBar() ? null : (
    <div className="no-drag side-topnav">
      <button type="button" className="side-icon" onClick={onBack} title="Back (Esc)" aria-label="Back">
        <ChevronLeft size={20} strokeWidth={1.75} />
      </button>
    </div>
  );
  return (
    <div className="shell-sidebar" style={{ width, flexShrink: 0, overflow: "hidden", borderRight: "1px solid var(--c-brd)" }}>
      <SidebarShell
        chrome={false}
        topBarFill
        caption={{ icon: null, label: title }}
        topBar={back}
        footer={
          <div style={{ borderTop: "1px solid var(--c-brd)", paddingTop: 6 }}>
            {footerRows}
            <AccountFooter menu={[]} onClickAccount={onClickAccount} />
          </div>
        }
      >
        {children}
      </SidebarShell>
    </div>
  );
}
