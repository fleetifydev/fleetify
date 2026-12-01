/**
 * A folder on a saved server, as the source picker's Remote tab shows it:
 * breadcrumbs built from the folder the server listed, `..` to go up, then
 * its folders, which open, and its files. Paths are joined from the names as
 * shown, so a name with spaces reaches the server as it is.
 */
import { Fragment, type CSSProperties, type MouseEvent } from "react";
import { ChevronRight, FileText, Folder } from "lucide-react";
import type { RemoteDirListing } from "@/lib/remote-api";

/** A row's hover and focus handling, as the picker's other tabs do it: a
 *  click doesn't take focus from the chat input. */
export const rowHandlers = {
  onMouseDown: (e: MouseEvent<HTMLButtonElement>) => e.preventDefault(),
  onMouseEnter: (e: MouseEvent<HTMLButtonElement>) => { e.currentTarget.style.background = "var(--c-srf, rgba(255,255,255,0.06))"; },
  onMouseLeave: (e: MouseEvent<HTMLButtonElement>) => { e.currentTarget.style.background = "transparent"; },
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

/** `name` inside folder `dir`. */
function childPath(dir: string, name: string): string {
  return dir.endsWith("/") ? `${dir}${name}` : `${dir}/${name}`;
}

/** The folder holding `dir`; null at the root. */
function parentPath(dir: string): string | null {
  const trimmed = dir.replace(/\/+$/, "");
  if (!trimmed) return null;
  const cut = trimmed.lastIndexOf("/");
  return cut <= 0 ? "/" : trimmed.slice(0, cut);
}

/** The root, then each folder down to `dir`. */
function crumbs(dir: string): { name: string; path: string }[] {
  const names = dir.split("/").filter(Boolean);
  return [
    { name: "/", path: "/" },
    ...names.map((name, i) => ({ name, path: `/${names.slice(0, i + 1).join("/")}` })),
  ];
}

export function RemoteFolderListing({ listing, onOpen }: {
  listing: RemoteDirListing;
  /** Lists folder `path` (absolute). */
  onOpen: (path: string) => void;
}) {
  const up = parentPath(listing.path);
  const trail = crumbs(listing.path);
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
          <Fragment key={crumb.path}>
            {i > 0 && <ChevronRight size={9} aria-hidden style={{ color: "var(--c-ghost)", flexShrink: 0 }} />}
            <button
              type="button"
              onClick={() => onOpen(crumb.path)}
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
        {up !== null && (
          <button type="button" title="Up one folder" onClick={() => onOpen(up)} {...rowHandlers} style={rowStyle}>
            <Folder size={11} aria-hidden style={{ color: "var(--c-dim)", flexShrink: 0 }} />
            <span style={nameStyle}>..</span>
          </button>
        )}
        {listing.entries.map((entry) =>
          entry.type === "folder" ? (
            <button
              key={entry.name}
              type="button"
              onClick={() => onOpen(childPath(listing.path, entry.name))}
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
