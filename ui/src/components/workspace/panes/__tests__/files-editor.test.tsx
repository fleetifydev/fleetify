/**
 * The Files editor's recovery drafts and its saves in flight: edits typed
 * while a save is on its way and the editor closes before it lands outlive
 * that save, on disk (auto save) or in the draft that brings them back on
 * reopen; and Reload neither drops newer edits nor lets an earlier save through.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { createRef } from "react";
import { render, screen, act, waitFor, fireEvent } from "@testing-library/react";
import { EditorView } from "@codemirror/view";

vi.mock("../fs-api", () => ({ apiFile: vi.fn(), apiSave: vi.fn() }));

import { apiFile, apiSave } from "../fs-api";
import { FilesEditor, type FilesEditorApi } from "../files-editor";
import { useFilesSettings } from "@/lib/files-settings";

/** The files on disk. */
const disk = new Map<string, string>();
/** The saves the editor sent, each landing (or failing) when the test says. */
let saves: { text: string; land: (ok?: boolean) => void }[] = [];
/** While set, reading a file waits until the test answers it from `held`. */
let holding = false;
let held: (() => void)[] = [];

const settle = () => act(async () => { await new Promise(r => setTimeout(r, 0)); });

async function land(i: number) {
  await act(async () => { saves[i]!.land(); });
  await settle();
}

function mount(path: string, ref = createRef<FilesEditorApi>()) {
  return { ...render(<FilesEditor ref={ref} path={path} onDirty={() => {}} />), ref };
}

async function editorIn(container: HTMLElement) {
  await waitFor(() => expect(container.querySelector(".cm-editor")).not.toBeNull());
  return EditorView.findFromDOM(container.querySelector(".cm-editor") as HTMLElement)!;
}

async function open(path: string) {
  const shown = mount(path);
  return { ...shown, view: await editorIn(shown.container) };
}

/** Replace the buffer as typing would. */
function type(view: EditorView, text: string) {
  act(() => { view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } }); });
}

/** Open `path` (A on disk, then changed to X) with B typed and refused as a conflict. */
async function conflicted(path: string) {
  useFilesSettings.setState({ autosave: false });
  disk.set(path, "A\n");
  const shown = await open(path);
  disk.set(path, "X\n");
  type(shown.view, "B\n");
  act(() => shown.ref.current!.save());
  await screen.findByRole("button", { name: "Reload" });
  return shown;
}

describe("FilesEditor drafts and a save in flight", () => {
  beforeEach(() => {
    disk.clear();
    saves = [];
    holding = false;
    held = [];
    vi.mocked(apiFile).mockImplementation(async (p: string) => {
      if (holding) await new Promise<void>(r => held.push(r));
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
    holding = true;
    act(() => first.ref.current!.save());
    await waitFor(() => expect(held).toHaveLength(1));
    type(first.view, "C\n");
    first.unmount();

    holding = false;
    await act(async () => { held[0]!(); });
    await settle();
    expect(saves).toHaveLength(0);

    const again = await open(path);
    expect(again.view.state.sliceDoc()).toBe("C\n");
    act(() => again.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(1));
    await land(0);
    expect(disk.get(path)).toBe("C\n");
  });

  it("with auto save off, gives an editor reopened before a save lands the base that save leaves", async () => {
    useFilesSettings.setState({ autosave: false });
    const path = "/proj/reopened-early.txt";
    disk.set(path, "A\n");
    const first = await open(path);

    type(first.view, "B\n");
    act(() => first.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(1));
    type(first.view, "C\n");
    first.unmount();

    const again = mount(path);
    await settle();
    await land(0);
    const view = await editorIn(again.container);
    expect(view.state.sliceDoc()).toBe("C\n");
    // B is this editor's own save, not a change on disk that should stop C
    act(() => again.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(2));
    await land(1);
    expect(disk.get(path)).toBe("C\n");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("with auto save off, still waits for that save after an editor closed again while it loaded", async () => {
    useFilesSettings.setState({ autosave: false });
    const path = "/proj/reopened-twice.txt";
    disk.set(path, "A\n");
    const first = await open(path);

    type(first.view, "B\n");
    act(() => first.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(1));
    type(first.view, "C\n");
    first.unmount();

    // reopened and closed before it built an editor, then reopened again
    const loading = mount(path);
    await settle();
    loading.unmount();
    const again = mount(path);
    await settle();
    expect(again.container.querySelector(".cm-editor")).toBeNull();

    await land(0);
    const view = await editorIn(again.container);
    expect(view.state.sliceDoc()).toBe("C\n");
    act(() => again.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(2));
    await land(1);
    expect(disk.get(path)).toBe("C\n");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("saves pasted lines with the file's own line break", async () => {
    useFilesSettings.setState({ autosave: false });
    const lf = "/proj/lf.txt", crlf = "/proj/crlf.txt";
    disk.set(lf, "a\nb\n");
    disk.set(crlf, "a\r\nb\r\n");

    const one = await open(lf);
    act(() => { one.view.dispatch({ changes: { from: 0, insert: "x\r\ny\r\n" } }); });
    act(() => one.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0]!.text).toBe("x\ny\na\nb\n");
    await land(0);
    one.unmount();

    const two = await open(crlf);
    act(() => { two.view.dispatch({ changes: { from: 0, insert: "p\nq\n" } }); });
    act(() => two.ref.current!.save());
    await waitFor(() => expect(saves).toHaveLength(2));
    expect(saves[1]!.text).toBe("p\r\nq\r\na\r\nb\r\n");
  });

  it("offers to write a file it can no longer read, such as one deleted meanwhile", async () => {
    useFilesSettings.setState({ autosave: false });
    const path = "/proj/deleted.txt";
    disk.set(path, "A\n");
    const shown = await open(path);
    disk.delete(path);
    type(shown.view, "B\n");

    act(() => shown.ref.current!.save());
    fireEvent.click(await screen.findByRole("button", { name: "Overwrite" }));
    await waitFor(() => expect(saves).toHaveLength(1));
    await land(0);
    expect(disk.get(path)).toBe("B\n");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("doesn't let a Reload that lands first pass a save sent before it", async () => {
    const path = "/proj/reload-after-save.txt";
    const ed = await conflicted(path);

    type(ed.view, "C\n");
    holding = true;
    act(() => ed.ref.current!.save());
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await settle();
    holding = false;
    // a read Reload sent beside the save's answers first
    for (const answer of [...held].reverse()) await act(async () => { answer(); });
    await settle();

    expect(saves).toHaveLength(0);
    expect(disk.get(path)).toBe("X\n");
    expect(ed.view.state.sliceDoc()).toBe("X\n");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("keeps what is typed while Reload waits for the disk", async () => {
    const path = "/proj/typed-during-reload.txt";
    const ed = await conflicted(path);

    holding = true;
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(held).toHaveLength(1));
    type(ed.view, "D\n");
    holding = false;
    await act(async () => { held[0]!(); });
    await settle();

    expect(ed.view.state.sliceDoc()).toBe("D\n");
    expect(screen.getByRole("status")).toHaveTextContent("Changed on disk since you opened it.");
    // still unsaved, so it comes back when the file opens again
    ed.unmount();
    const again = await open(path);
    expect(again.view.state.sliceDoc()).toBe("D\n");
  });
});
