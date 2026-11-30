/**
 * The in-app confirm modal. One can open over another (ssh's sign-in prompt
 * over "Delete …?"): Enter and Escape go only to the dialog on top, so a key
 * meant for the prompt can't also confirm the one underneath.
 */
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ConfirmDialog } from "../confirm-dialog";

function handlers() {
  return { onConfirm: vi.fn(), onCancel: vi.fn() };
}

const press = (key: string) => fireEvent.keyDown(document.body, { key });

describe("ConfirmDialog", () => {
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
