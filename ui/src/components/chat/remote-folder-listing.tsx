/**
 * A folder on a saved server, as the source picker's Remote tab shows it:
 * breadcrumbs built from the folder the server listed, `..` to go up, then
 * its folders, which open, and its files. Paths are joined from the names as
 * shown, so a name with spaces reaches the server as it is. Inside the
 * server's home the breadcrumbs start at one `~`, so a deep home doesn't
 * wrap them over several lines.
 *
 * A Windows server's folders are drive-letter paths, with backslashes. Its
 * trail starts at "This PC", which lists the drives, as `..` does from a
 * drive's top.
 */
import { Fragment, type CSSProperties, type FocusEvent, type MouseEvent } from "react";
import { ChevronRight, FileText, Folder } from "lucide-react";
import type { RemoteDirListing } from "@/lib/remote-api";
import { displayServerPath, joinServerPath, parentServerPath, serverCrumbs, THIS_PC } from "@/lib/server-path";

/** Handlers that show keyboard focus as the ring `shadow` on a control
 *  whose outline is off; a click that focuses it shows none. */
export function focusRing(shadow: string) {
  return {
    onFocus: (e: FocusEvent<HTMLElement>) => {
      if (e.currentTarget.matches(":focus-visible")) e.currentTarget.style.boxShadow = shadow;
    },
    onBlur: (e: FocusEvent<HTMLElement>) => { e.currentTarget.style.boxShadow = "none"; },
  };
}

/** The colour of the picker's focus rings. */
export const RING = "rgba(var(--fg-rgb),0.55)";

/** A row's hover and focus handling, as the picker's other tabs do it: a
 *  click doesn't take focus from the chat input. Keyboard focus gets a
 *  ring, inset so the list's scroll box and the next row don't cut it. */
export const rowHandlers = {
  onMouseDown: (e: MouseEvent<HTMLButtonElement>) => e.preventDefault(),
  onMouseEnter: (e: MouseEvent<HTMLButtonElement>) => { e.currentTarget.style.background = "var(--c-srf, rgba(255,255,255,0.06))"; },
  onMouseLeave: (e: MouseEvent<HTMLButtonElement>) => { e.currentTarget.style.background = "transparent"; },
  ...focusRing(`inset 0 0 0 2px ${RING}`),
};

export const rowStyle: CSSProperties = {
  display: "flex", alignItems: "center", gap: 8,
  width: "100%", textAlign: "left",
  padding: "5px 9px",
  background: "transparent", border: "none", outline: "none", borderRadius: 4,
  cursor: "pointer",
  color: "var(--c-fg)", fontFamily: "var(--font-sans)", fontSize: 11.5,
};

const nameStyle: CSSProperties = { flex: 1, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" };

export function RemoteFolderListing({ listing, home = null, onOpen, onOpenDrives }: {
  listing: RemoteDirListing;
  /** The server's home folder, from its probe; none when unknown. */
  home?: string | null;
  /** Lists folder `path` (absolute). */
  onOpen: (path: string) => void;
  /** Lists a Windows server's drives. */
  onOpenDrives?: () => void;
}) {
  const windows = listing.platform === "windows";
  // The drive list: its entries are the drives' own paths (`C:\`).
  const drives = windows && listing.path === "";
  const full = drives ? [THIS_PC] : serverCrumbs(listing.path, home);
  // A deep trail keeps its root and last three crumbs on one line, so the
  // picker doesn't grow on every step down; the folders between fold into
  // "…", which opens the deepest one it hides.
  const trail = full.length > 5
    ? [full[0]!, { name: "…", path: full[full.length - 4]!.path }, ...full.slice(-3)]
    : full;
  const parent = drives ? null : parentServerPath(listing.path);
  const up = parent !== null ? () => onOpen(parent) : windows && !drives ? onOpenDrives : undefined;
  const open = (path: string | null) => (path === null ? onOpenDrives?.() : onOpen(path));
  const child = (name: string) => (drives ? name : joinServerPath(listing.path, name));
  return (
    <>
      <nav
        aria-label="Folder path"
        style={{
          display: "flex", alignItems: "center", flexWrap: "wrap", gap: 2,
          padding: "6px 10px", borderBottom: "1px solid var(--c-brd)",
          fontFamily: "var(--font-mono, ui-monospace, monospace)", fontSize: 11,
        }}
      >
        {trail.map((crumb, i) => (
          <Fragment key={crumb.path ?? THIS_PC.name}>
            {i > 0 && <ChevronRight size={9} aria-hidden style={{ color: "var(--c-ghost)", flexShrink: 0 }} />}
            <button
              type="button"
              onClick={() => open(crumb.path)}
              title={crumb.name === "~" && crumb.path !== null ? displayServerPath(crumb.path) : undefined}
              aria-current={i === trail.length - 1 ? "location" : undefined}
              {...rowHandlers}
              style={{
                padding: "1px 4px", background: "transparent", border: "none", outline: "none", borderRadius: 3,
                cursor: "pointer", font: "inherit",
                color: i === trail.length - 1 ? "var(--c-fg)" : "var(--c-dim)",
              }}
            >
              {crumb.name}
            </button>
          </Fragment>
        ))}
      </nav>
      <div style={{ maxHeight: 220, overflowY: "auto", padding: 4 }}>
        {up && (
          <button type="button" title="Up one folder" onClick={up} {...rowHandlers} style={rowStyle}>
            <Folder size={11} aria-hidden style={{ color: "var(--c-dim)", flexShrink: 0 }} />
            <span style={nameStyle}>..</span>
          </button>
        )}
        {listing.entries.map((entry) =>
          entry.type === "folder" ? (
            <button
              key={entry.name}
              type="button"
              onClick={() => onOpen(child(entry.name))}
              {...rowHandlers}
              style={rowStyle}
            >
              <Folder size={11} aria-hidden style={{ color: "var(--c-fg)", flexShrink: 0 }} />
              <span style={nameStyle}>{entry.name}</span>
            </button>
          ) : (
            <div key={entry.name} style={{ ...rowStyle, cursor: "default", color: "var(--c-dim)" }}>
              <FileText size={11} aria-hidden style={{ opacity: 0.5, flexShrink: 0 }} />
              <span style={nameStyle}>{entry.name}</span>
            </div>
          ),
        )}
        {listing.entries.length === 0 && (
          <div style={{ padding: "10px 12px", fontSize: 11, color: "var(--c-dim)" }}>This folder is empty.</div>
        )}
      </div>
    </>
  );
}
