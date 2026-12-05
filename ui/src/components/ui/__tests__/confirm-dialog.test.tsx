/**
 * The in-app confirm modal. One can open over another (ssh's sign-in prompt
 * over "Delete …?"): Enter and Escape go only to the dialog on top, so a key
 * meant for the prompt can't also confirm the one underneath.
 */
import { memo, useState } from "react";
import { flushSync } from "react-dom";
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { ConfirmDialog } from "../confirm-dialog";

function handlers() {
  return { onConfirm: vi.fn(), onCancel: vi.fn() };
}

const press = (key: string) => fireEvent.keyDown(document.body, { key });

/** A dialog that closes itself at once on Enter or Escape: in a real
 *  browser the answer renders in the microtask after its key listener, so
 *  it is gone before the next listener hears the same key. */
const ClosesAtOnce = memo(function ClosesAtOnce() {
  const [open, setOpen] = useState(true);
  const close = () => flushSync(() => setOpen(false));
  return open ? <ConfirmDialog title="Sign in to staging" confirmLabel="Connect" onConfirm={close} onCancel={close} /> : null;
});

describe("ConfirmDialog", () => {
  it.each(["Enter", "Escape"])("gives one %s to one dialog, even when the top one closes before the others hear it", (key) => {
    const older = handlers();
    // Fresh callbacks on each render, as the sidebar's rows pass them.
    const view = () => (
      <>
        <ConfirmDialog
          title="Delete this session?"
          confirmLabel="Delete"
          destructive
          onConfirm={() => older.onConfirm()}
          onCancel={() => older.onCancel()}
        />
        <ClosesAtOnce />
      </>
    );
    const { rerender } = render(view());
    // The older dialog re-renders after the newer one opened.
    rerender(view());

    press(key);

    expect(screen.queryByText("Sign in to staging")).toBeNull();
    expect(older.onConfirm).not.toHaveBeenCalled();
    expect(older.onCancel).not.toHaveBeenCalled();

    // Now on top, the older dialog takes the next key.
    press(key);
    expect(key === "Enter" ? older.onConfirm : older.onCancel).toHaveBeenCalledTimes(1);
  });

  it("sends Enter and Escape only to the dialog on top, then to the one under it once it closes", () => {
    const older = handlers();
    const newer = handlers();
    const view = (withNewer: boolean) => (
      <>
        <ConfirmDialog title="Delete this session?" confirmLabel="Delete" destructive {...older} />
        {withNewer && <ConfirmDialog title="Sign in to staging" confirmLabel="Connect" {...newer} />}
      </>
    );
    const { rerender } = render(view(false));
    rerender(view(true));

    press("Enter");
    press("Escape");
    expect(newer.onConfirm).toHaveBeenCalledTimes(1);
    expect(newer.onCancel).toHaveBeenCalledTimes(1);
    expect(older.onConfirm).not.toHaveBeenCalled();
    expect(older.onCancel).not.toHaveBeenCalled();

    rerender(view(false));
    press("Enter");
    press("Escape");
    expect(older.onConfirm).toHaveBeenCalledTimes(1);
    expect(older.onCancel).toHaveBeenCalledTimes(1);
  });

  it("leaves a key the top dialog ignores alone, rather than handing it down", () => {
    const older = handlers();
    const hostKey = handlers();
    render(
      <>
        <ConfirmDialog title="Delete this session?" confirmLabel="Delete" destructive {...older} />
        <ConfirmDialog title="Trust this server?" confirmLabel="Trust and connect" confirmOnEnter={false} {...hostKey} />
      </>,
    );

    press("Enter");

    expect(hostKey.onConfirm).not.toHaveBeenCalled();
    expect(older.onConfirm).not.toHaveBeenCalled();
  });

  it("counts a raised dialog as on top, even under a newer one", () => {
    const prompt = handlers();
    const later = handlers();
    const view = (withLater: boolean) => (
      <>
        <ConfirmDialog title="Sign in to staging" confirmLabel="Connect" zIndex={1100} {...prompt} />
        {withLater && <ConfirmDialog title="Delete this session?" confirmLabel="Delete" destructive {...later} />}
      </>
    );
    const { rerender } = render(view(false));
    rerender(view(true));

    press("Enter");

    expect(prompt.onConfirm).toHaveBeenCalledTimes(1);
    expect(later.onConfirm).not.toHaveBeenCalled();
  });

  it("leaves an Escape that something closer to it already claimed", () => {
    const dialog = handlers();
    render(<ConfirmDialog title="Delete this session?" confirmLabel="Delete" {...dialog} />);
    // A popover inside the page closes on it first.
    const popover = (e: KeyboardEvent) => claimEscape(e);
    document.body.addEventListener("keydown", popover);
    try {
      press("Escape");
    } finally {
      document.body.removeEventListener("keydown", popover);
    }
    expect(dialog.onCancel).not.toHaveBeenCalled();

    press("Escape");
    expect(dialog.onCancel).toHaveBeenCalledTimes(1);
  });

  it("leaves Enter on one of its focused buttons to that button: Enter on Cancel cancels", () => {
    const dialog = handlers();
    render(<ConfirmDialog title="Delete this session?" confirmLabel="Delete" destructive {...dialog} />);
    const cancel = screen.getByRole("button", { name: "Cancel" });
    cancel.focus();

    fireEvent.keyDown(cancel, { key: "Enter" });
    expect(dialog.onConfirm).not.toHaveBeenCalled();
    // What the browser does with Enter on a focused button.
    fireEvent.click(cancel);
    expect(dialog.onCancel).toHaveBeenCalledTimes(1);
    expect(dialog.onConfirm).not.toHaveBeenCalled();
  });

  it("still confirms on Enter from a field inside it, or with no button focused", () => {
    const dialog = handlers();
    render(
      <ConfirmDialog title="Sign in to staging" confirmLabel="Connect" {...dialog}>
        <input aria-label="Password" />
      </ConfirmDialog>,
    );
    const field = screen.getByLabelText("Password");
    field.focus();
    fireEvent.keyDown(field, { key: "Enter" });
    expect(dialog.onConfirm).toHaveBeenCalledTimes(1);

    press("Enter");
    expect(dialog.onConfirm).toHaveBeenCalledTimes(2);
  });

  it("cancels on a click outside, unless told not to", () => {
    const plain = handlers();
    const { unmount } = render(<ConfirmDialog title="Delete this session?" confirmLabel="Delete" {...plain} />);
    fireEvent.click(screen.getByRole("alertdialog").parentElement!);
    expect(plain.onCancel).toHaveBeenCalledTimes(1);
    unmount();

    const kept = handlers();
    render(<ConfirmDialog title="Sign in to staging" confirmLabel="Connect" cancelOnScrimClick={false} {...kept} />);
    fireEvent.click(screen.getByRole("alertdialog").parentElement!);
    expect(kept.onCancel).not.toHaveBeenCalled();
  });
});
