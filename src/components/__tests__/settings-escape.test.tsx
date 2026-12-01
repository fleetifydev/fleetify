/**
 * Escape closes Settings, but not when a dialog or menu inside it takes the
 * key: Escape in "Remove staging?", in the add-server dialog or in ssh's
 * sign-in prompt closes that alone, and the user stays where they were.
 */
import { describe, it, expect, vi } from "vitest";
import { render, fireEvent } from "@testing-library/react";
import { ConfirmDialog } from "../ui/confirm-dialog";

// The same store stubs as settings-diagnostics-button.test.tsx: the page's
// shell reads them, and the real stores write to localStorage and the DOM.
vi.mock("@/stores/app-store", () => ({
  useAppStore: (selector?: (s: unknown) => unknown) => {
    const state = { setMainView: vi.fn() };
    return selector ? selector(state) : state;
  },
}));

vi.mock("@/stores/theme-store", () => ({
  useThemeStore: (selector?: (s: unknown) => unknown) => {
    const state = {
      mode: "dark" as const,
      theme: "dark" as const,
      colorTheme: "zinc" as const,
      setMode: vi.fn(),
      cycleMode: vi.fn(),
      setColorTheme: vi.fn(),
    };
    return selector ? selector(state) : state;
  },
}));

import { SettingsPage } from "../settings-page";

describe("Escape in Settings", () => {
  it("closes Settings", () => {
    const onClose = vi.fn();
    render(<SettingsPage initialTab="Diagnostics" onClose={onClose} />);

    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes only the dialog open over Settings", () => {
    const onClose = vi.fn();
    const onCancel = vi.fn();
    render(<SettingsPage initialTab="Diagnostics" onClose={onClose} />);
    render(<ConfirmDialog title="Remove staging?" confirmLabel="Remove" onConfirm={vi.fn()} onCancel={onCancel} zIndex={1000} />);

    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
  });

  it("leaves an Escape to a modal that handles it later", () => {
    const onClose = vi.fn();
    render(<SettingsPage initialTab="Diagnostics" onClose={onClose} />);
    // A modal whose own listener runs after Settings' (the add-server
    // dialog listens on window, after Settings did).
    render(<div role="dialog" aria-modal="true" aria-label="Add server" />);

    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });
});
