/**
 * The Files pane's file actions: the tree's right-click menu (New file,
 * New folder, Rename, Delete), the name prompt and the delete
 * confirmation. They act on this machine, or in a server session's folder
 * on its server (`session`); the backend keeps a server's inside the
 * session's folder and never overwrites what is there.
 */
import { createContext, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { FilePlus, FolderPlus, Pencil, Trash2 } from "lucide-react";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { claimEscape, escapeWasClaimed } from "@/hooks/use-escape-to-stop";
import { joinServerPath, parentServerPath } from "@/lib/server-path";
import { apiCreate, apiDelete, apiRename } from "./fs-api";

/** An entry the menu acts on. `root`: the tree's own folder, which takes
 *  new entries but isn't renamed or deleted here. */
export interface TreeTarget {
  path: string;
  name: string;
  type: "file" | "folder";
  root?: boolean;
}

/** What the tree's rows read: the listing version (it bumps after an
 *  action, so every open folder lists again) and the menu's opener. */
export interface TreeActions {
  version: number;
  openMenu: (e: React.MouseEvent, target: TreeTarget) => void;
}

export const FileTreeActionsContext = createContext<TreeActions | null>(null);

type Dialog =
  | { kind: "new"; dir: string; folder: boolean }
  | { kind: "rename"; target: TreeTarget }
  | { kind: "delete"; target: TreeTarget }
  | { kind: "error"; message: string };

/** Why `name` can't be an entry's name; null when it can. One name, not a
 *  path: no slashes, no `.` or `..`. */
function nameProblem(name: string): string | null {
  if (!name) return "Type a name.";
  if (name === "." || name === "..") return "That name isn't allowed.";
  if (/[\\/\0]/.test(name)) return "A name can't hold a slash.";
  return null;
}

/** The Files pane's actions for the tree rooted at `root`, in server
 *  session `session` (none for this machine): the rows' context value, the
 *  header's "new" actions, and the menu and dialogs to render. */
export function useFileTreeActions(root: string | undefined, session?: string) {
  const [version, setVersion] = useState(0);
  const [menu, setMenu] = useState<{ x: number; y: number; target: TreeTarget } | null>(null);
  const [dialog, setDialog] = useState<Dialog | null>(null);

  const openMenu = useCallback((e: React.MouseEvent, target: TreeTarget) => {
    e.preventDefault();
    e.stopPropagation();
    setMenu({ x: e.clientX, y: e.clientY, target });
  }, []);
  const context = useMemo<TreeActions>(() => ({ version, openMenu }), [version, openMenu]);

  /** Runs an action; a failure opens a notice with what went wrong. */
  const run = useCallback(async (action: () => Promise<string | null>) => {
    const problem = await action();
    setVersion(v => v + 1);
    setDialog(problem ? { kind: "error", message: problem } : null);
  }, []);

  const newIn = useCallback((dir: string, folder: boolean) => setDialog({ kind: "new", dir, folder }), []);

  // On the document's body, not in the pane: the docked pane is a
  // containing block for `position: fixed` (a transform above it), so a
  // menu fixed at the pointer would land off to the side, off screen.
  const ui = createPortal(
    <>
      {menu && (
        <TreeMenu
          x={menu.x}
          y={menu.y}
          target={menu.target}
          onClose={() => setMenu(null)}
          onNew={(folder) => newIn(menu.target.path, folder)}
          onRename={() => setDialog({ kind: "rename", target: menu.target })}
          onDelete={() => setDialog({ kind: "delete", target: menu.target })}
        />
      )}
      {dialog?.kind === "new" && (
        <NameDialog
          title={dialog.folder ? "New folder" : "New file"}
          confirmLabel="Create"
          initial=""
          onCancel={() => setDialog(null)}
          onSubmit={(name) => run(() => apiCreate(joinServerPath(dialog.dir, name), dialog.folder, session))}
        />
      )}
      {dialog?.kind === "rename" && (
        <NameDialog
          title={`Rename ${dialog.target.name}`}
          confirmLabel="Rename"
          initial={dialog.target.name}
          onCancel={() => setDialog(null)}
          onSubmit={(name) => {
            if (name === dialog.target.name) {
              setDialog(null);
              return;
            }
            const parent = parentServerPath(dialog.target.path) ?? root ?? "";
            return run(() => apiRename(dialog.target.path, joinServerPath(parent, name), session));
          }}
        />
      )}
      {dialog?.kind === "delete" && (
        <ConfirmDialog
          title={dialog.target.type === "folder" ? `Delete the folder ${dialog.target.name}?` : `Delete ${dialog.target.name}?`}
          message={
            dialog.target.type === "folder"
              ? "Everything in it is deleted too. This can't be undone."
              : "This can't be undone."
          }
          confirmLabel="Delete"
          destructive
          onCancel={() => setDialog(null)}
          onConfirm={() => void run(() => apiDelete(dialog.target.path, session))}
        />
      )}
      {dialog?.kind === "error" && (
        <ConfirmDialog
          title="That didn't work"
          message={dialog.message}
          confirmLabel="OK"
          hideCancel
          onCancel={() => setDialog(null)}
          onConfirm={() => setDialog(null)}
        />
      )}
    </>,
    document.body,
  );

  return { context, newIn, ui };
}

/** The name prompt: the field, a problem with what was typed, and the
 *  action, which waits for the backend's answer. */
function NameDialog({ title, confirmLabel, initial, onCancel, onSubmit }: {
  title: string;
  confirmLabel: string;
  initial: string;
  onCancel: () => void;
  onSubmit: (name: string) => Promise<void> | void;
}) {
  const [name, setName] = useState(initial);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  // A rename selects the name without its extension, as file managers do.
  useEffect(() => {
    const el = field.current;
    if (!el) return;
    el.focus();
    const dot = initial.lastIndexOf(".");
    el.setSelectionRange(0, dot > 0 ? dot : initial.length);
  }, [initial]);
  const submit = () => {
    if (busy) return;
    const trimmed = name.trim();
    const why = nameProblem(trimmed);
    if (why) {
      setProblem(why);
      return;
    }
    setBusy(true);
    void Promise.resolve(onSubmit(trimmed)).finally(() => setBusy(false));
  };
  return (
    <ConfirmDialog
      title={title}
      confirmLabel={busy ? "Working…" : confirmLabel}
      onCancel={onCancel}
      onConfirm={submit}
      cancelOnScrimClick={false}
    >
      <input
        ref={field}
        value={name}
        onChange={(e) => { setName(e.target.value); setProblem(null); }}
        spellCheck={false}
        aria-label="Name"
        style={{
          marginTop: 12, width: "100%", boxSizing: "border-box",
          padding: "6px 8px", borderRadius: 7,
          border: "1px solid var(--sidebar-border)", background: "var(--c-srf)",
          color: "var(--c-high)", fontSize: 12.5, fontFamily: "inherit", outline: "none",
        }}
      />
      {problem && <div role="alert" style={{ marginTop: 6, fontSize: 11.5, color: "#fca5a5" }}>{problem}</div>}
    </ConfirmDialog>
  );
}

/** The right-click menu: new entries in a folder (or the tree's root),
 *  and rename and delete for anything but the root. Escape or a click
 *  elsewhere closes it. */
function TreeMenu({ x, y, target, onClose, onNew, onRename, onDelete }: {
  x: number;
  y: number;
  target: TreeTarget;
  onClose: () => void;
  onNew: (folder: boolean) => void;
  onRename: () => void;
  onDelete: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const away = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) onClose();
    };
    // Escape closes the menu alone: claimed, it doesn't also close the
    // session view or stop a stream.
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || escapeWasClaimed(e)) return;
      claimEscape(e);
      onClose();
    };
    document.addEventListener("mousedown", away);
    // Capture, so the menu hears Escape before the view's own handlers.
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", key, true);
    };
  }, [onClose]);
  const folder = target.type === "folder";
  const rows = (folder ? 2 : 0) + (target.root ? 0 : 2);
  const height = rows * 28 + 8;
  const top = y + height > window.innerHeight - 8 ? Math.max(8, y - height) : y;
  const act = (fn: () => void) => () => { onClose(); fn(); };
  return (
    <div
      ref={ref}
      role="menu"
      style={{
        position: "fixed", left: x, top, zIndex: 9999, minWidth: 160,
        borderRadius: 10, padding: 4,
        background: "var(--popover)", border: "1px solid var(--c-brd2)",
        boxShadow: "0 8px 24px rgba(0,0,0,0.18), 0 2px 8px rgba(0,0,0,0.10)",
      }}
    >
      {folder && <MenuRow icon={FilePlus} label="New file" onClick={act(() => onNew(false))} />}
      {folder && <MenuRow icon={FolderPlus} label="New folder" onClick={act(() => onNew(true))} />}
      {!target.root && <MenuRow icon={Pencil} label="Rename" onClick={act(onRename)} />}
      {!target.root && <MenuRow icon={Trash2} label="Delete" danger onClick={act(onDelete)} />}
    </div>
  );
}

function MenuRow({ icon: Icon, label, danger = false, onClick }: {
  icon: React.ElementType;
  label: string;
  danger?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      role="menuitem"
      onClick={onClick}
      style={{
        display: "flex", alignItems: "center", gap: 8, width: "100%",
        padding: "5px 8px", background: "none", border: "none", borderRadius: 6,
        cursor: "pointer", fontSize: 12, textAlign: "left", fontFamily: "inherit",
        color: danger ? "#f87171" : "var(--c-med)",
      }}
      onMouseEnter={(e) => { e.currentTarget.style.background = danger ? "rgba(248,113,113,0.09)" : "var(--c-srf)"; }}
      onMouseLeave={(e) => { e.currentTarget.style.background = "none"; }}
    >
      <Icon size={13} style={{ color: danger ? "#f87171" : "var(--c-ghost)", flexShrink: 0 }} />
      <span>{label}</span>
    </button>
  );
}
