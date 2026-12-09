/**
 * The Files editor's recovery drafts: edits typed while a save is on its way
 * and the editor closes before it lands outlive that save, on disk (auto
 * save) or in the draft that brings them back on reopen.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { createRef } from "react";
import { render, screen, act, waitFor } from "@testing-library/react";
import { EditorView } from "@codemirror/view";

vi.mock("../fs-api", () => ({ apiFile: vi.fn(), apiSave: vi.fn() }));

import { apiFile, apiSave } from "../fs-api";
import { FilesEditor, type FilesEditorApi } from "../files-editor";
import { useFilesSettings } from "@/lib/files-settings";

/** The files on disk. */
const disk = new Map<string, string>();
/** The saves the editor sent, each landing (or failing) when the test says. */
let saves: { text: string; land: (ok?: boolean) => void }[] = [];
/** While set, reading a file waits on it; `held` counts the reads that waited. */
let hold: Promise<void> | null = null;
let held = 0;

const settle = () => act(async () => { await new Promise(r => setTimeout(r, 0)); });

async function land(i: number) {
  await act(async () => { saves[i]!.land(); });
  await settle();
}

async function open(path: string, ref = createRef<FilesEditorApi>()) {
  const shown = render(<FilesEditor ref={ref} path={path} onDirty={() => {}} />);
  await waitFor(() => expect(shown.container.querySelector(".cm-editor")).not.toBeNull());
  const view = EditorView.findFromDOM(shown.container.querySelector(".cm-editor") as HTMLElement)!;
  return { ...shown, view, ref };
}

/** Replace the buffer as typing would. */
function type(view: EditorView, text: string) {
  act(() => { view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } }); });
}

describe("FilesEditor drafts and a save in flight", () => {
  beforeEach(() => {
    disk.clear();
    saves = [];
    hold = null;
    held = 0;
    vi.mocked(apiFile).mockImplementation(async (p: string) => {
      if (hold) { held++; await hold; }
      return disk.has(p) ? { content: disk.get(p) } : { error: "missing" };
    });
    vi.mocked(apiSave).mockImplementation((p: string, text: string) => new Promise<boolean>(resolve => {
      saves.push({ text, land: (ok = true) => { if (ok) disk.set(p, text); resolve(ok); } });
    }));
  });

  it("with auto save on, writes what was typed after an auto save once that save lands", async () => {
    useFilesSettings.setState({ autosave: true });
    const path = "/proj/autosave-on.txt";
    disk.set(path, "A\n");
    const first = await open(path);

    type(first.view, "B\n");
    await waitFor(() => expect(saves).toHaveLength(1), { timeout: 2000 });
    type(first.view, "C\n");
    first.unmount();

    await land(0);
    await waitFor(() => expect(saves).toHaveLength(2));
    expect(saves[1]!.text).toBe("C\n");
    await land(1);
    expect(disk.get(path)).toBe("C\n");

    const again = await open(path);
    expect(again.view.state.sliceDoc()).toBe("C\n");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("with auto save off, brings back what was typed after a save once that save lands", async () => {
    useFilesSettings.setState({ autosave: false });
    const path = "/proj/autosave-off.txt";
    disk.set(path, "A\n");
    const first = await open(path);

    type(first.view, "B\n");
    act(() => first.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(1));
    type(first.view, "C\n");
    first.unmount();

    await land(0);
    expect(disk.get(path)).toBe("B\n");

    const again = await open(path);
    expect(again.view.state.sliceDoc()).toBe("C\n");
    expect(screen.getByRole("status")).toHaveTextContent("Unsaved edits from before.");
    // the draft now starts from the saved text, so saving it is no conflict
    act(() => again.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(2));
    await land(1);
    expect(disk.get(path)).toBe("C\n");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("with auto save off, brings back what was typed while a save found the disk already holding its text", async () => {
    useFilesSettings.setState({ autosave: false });
    const path = "/proj/already-on-disk.txt";
    disk.set(path, "A\n");
    const first = await open(path);

    // something else writes B; the user types B too and saves
    disk.set(path, "B\n");
    type(first.view, "B\n");
    let release!: () => void;
    hold = new Promise(r => { release = r; });
    act(() => first.ref.current!.save());
    await waitFor(() => expect(held).toBe(1));
    type(first.view, "C\n");
    first.unmount();

    hold = null;
    await act(async () => { release(); });
    await settle();
    expect(saves).toHaveLength(0);

    const again = await open(path);
    expect(again.view.state.sliceDoc()).toBe("C\n");
    act(() => again.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(1));
    await land(0);
    expect(disk.get(path)).toBe("C\n");
  });
});
