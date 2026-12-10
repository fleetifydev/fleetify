/**
 * The Files pane's file actions: New file, New folder, Rename and Delete,
 * offered in the tree's right-click menu (`files-view`), with the name
 * prompt and the delete confirmation. They name the pane's session
 * (`session`), and the backend acts only inside its folders, on this
 * machine or on its server, and never overwrites what is there.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { joinServerPath, parentServerPath } from "@/lib/server-path";
import { apiCreate, apiDelete, apiRename } from "./fs-api";

/** An entry the actions work on. `root`: the tree's own folder, which takes
 *  new entries but isn't renamed or deleted here. */
export interface TreeTarget {
  path: string;
  name: string;
  type: "file" | "folder";
  root?: boolean;
}

/** A row of the tree's right-click menu. */
export interface TreeActionItem {
  label: string;
  run: () => void;
}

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

/** The Files pane's actions for the tree rooted at `root`, in session
 *  `session` (the pane's): the listing version (it bumps after an action,
 *  so every open folder lists again), the menu rows for an entry, the
 *  "new" actions, and the dialogs to render. */
export function useFileTreeActions(root: string | undefined, session?: string) {
  const [version, setVersion] = useState(0);
  const [dialog, setDialog] = useState<Dialog | null>(null);

  /** Runs an action; a failure opens a notice with what went wrong. */
  const run = useCallback(async (action: () => Promise<string | null>) => {
    const problem = await action();
    setVersion(v => v + 1);
    setDialog(problem ? { kind: "error", message: problem } : null);
  }, []);

  const newIn = useCallback((dir: string, folder: boolean) => setDialog({ kind: "new", dir, folder }), []);

  /** The menu rows for `target`: new entries in a folder (or the tree's
   *  root), rename and delete for anything but the root. */
  const itemsFor = useCallback((target: TreeTarget): TreeActionItem[] => [
    ...(target.type === "folder" ? [
      { label: "New file…", run: () => newIn(target.path, false) },
      { label: "New folder…", run: () => newIn(target.path, true) },
    ] : []),
    ...(target.root ? [] : [
      { label: "Rename…", run: () => setDialog({ kind: "rename", target }) },
      { label: "Delete…", run: () => setDialog({ kind: "delete", target }) },
    ]),
  ], [newIn]);

  // On the document's body, not in the pane: the docked pane is a
  // containing block for `position: fixed` (a transform above it), so a
  // dialog fixed to the window would land off to the side.
  const ui = createPortal(
    <>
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

  return { version, itemsFor, newIn, ui };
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
