/**
 * The Changes view's unchanged stretches, which open from the file on disk
 * only while that file still holds the diff's new side.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, act } from "@testing-library/react";

vi.mock("@/components/workspace/use-active-cwd", () => ({
  useActiveCwd: () => "/proj",
}));
// Highlighting isn't under test: every line shows as its text.
vi.mock("@/lib/shiki", () => ({
  langFromPath: () => "text",
  highlightLines: async () => null,
}));
vi.mock("../fs-api", () => ({
  apiGit: vi.fn(async () => ({ branch: "feat", modified: ["a.txt"] })),
  apiGitDiff: vi.fn(),
  apiFile: vi.fn(),
}));

import { apiFile, apiGitDiff } from "../fs-api";
import { DiffView } from "../diff-view";

/** A file of ten lines, `l1`..`l10`, with line 8 changed to `eight`. */
const lines = (eight: string) => ["l1", "l2", "l3", "l4", "l5", "l6", "l7", eight, "l9", "l10"];
const diffOf = (eight: string) => [
  "diff --git a/a.txt b/a.txt",
  "--- a/a.txt",
  "+++ b/a.txt",
  "@@ -7,3 +7,3 @@",
  " l7",
  "-old8",
  `+${eight}`,
  " l9",
  "",
].join("\n");

/** The reads of the file the view started, answered by the test. */
let reads: ((content: string) => void)[] = [];

const gap = () => screen.getByRole("button", { name: /6 unmodified lines/ });
const settle = () => act(async () => { await new Promise(r => setTimeout(r, 0)); });
/** Show the diff and let it settle: each render draws the gap rows anew. */
async function show() {
  render(<DiffView />);
  await screen.findByRole("button", { name: /6 unmodified lines/ });
  await settle();
}

describe("DiffView unchanged lines", () => {
  beforeEach(() => {
    reads = [];
    vi.mocked(apiFile).mockImplementation(() => new Promise(res => reads.push(content => res({ content }))));
    vi.mocked(apiGitDiff).mockResolvedValue({ diff: diffOf("l8"), scope: "working", baseBranch: "main" });
  });

  it("opens in a working copy with CRLF line endings", async () => {
    await show();
    fireEvent.click(gap());
    // git's diff has LF endings; the file read from disk keeps its CRLF
    await act(async () => { reads[0]!(lines("l8").join("\r\n") + "\r\n"); });
    await settle();

    expect(screen.queryByRole("button", { name: /6 unmodified lines/ })).toBeNull();
    expect(screen.getByText("l3")).toBeInTheDocument();
  });

  it("still takes a file that is missing a line of the diff as changed", async () => {
    await show();
    fireEvent.click(gap());
    await act(async () => { reads[0]!(lines("l8").slice(0, 8).join("\r\n")); });
    await settle();

    expect(gap()).toBeDisabled();
    expect(gap()).toHaveAttribute("title", expect.stringMatching(/changed since/));
  });

  it("drops a read of the file started for a diff that has since been replaced", async () => {
    await show();
    fireEvent.click(gap());
    expect(reads).toHaveLength(1);

    // the file moves on and the view loads its new diff while the read is out
    vi.mocked(apiGitDiff).mockResolvedValue({ diff: diffOf("eight"), scope: "working", baseBranch: "main" });
    act(() => { window.dispatchEvent(new CustomEvent("fleet:diff-refresh", { detail: { key: "main" } })); });
    expect(await screen.findByText("eight")).toBeInTheDocument();
    await settle();

    // the old read answers with the new file: it doesn't match the old diff,
    // but that says nothing about the new one
    await act(async () => { reads[0]!(lines("eight").join("\n") + "\n"); });
    await settle();
    expect(gap()).toBeEnabled();
    expect(gap()).toHaveAttribute("title", "Show these lines");

    fireEvent.click(gap());
    expect(reads).toHaveLength(2);
    await act(async () => { reads[1]!(lines("eight").join("\n") + "\n"); });
    await settle();
    expect(screen.queryByRole("button", { name: /6 unmodified lines/ })).toBeNull();
    expect(screen.getByText("l3")).toBeInTheDocument();
  });

  it("opens every stretch asked for while the file was being read", async () => {
    await show();
    fireEvent.click(gap());
    fireEvent.click(screen.getByRole("button", { name: /Show more lines/ }));

    // every read out finds the file as the diff has it, the latest first
    for (const answer of [...reads].reverse()) {
      await act(async () => { answer(lines("l8").join("\n") + "\n"); });
    }
    await settle();

    expect(screen.queryByRole("button", { name: /6 unmodified lines/ })).toBeNull();
    expect(screen.getByText("l3")).toBeInTheDocument();
    expect(screen.getByText("l10")).toBeInTheDocument();
  });

  it("lets a refresh that finds the same diff open the lines again", async () => {
    await show();
    fireEvent.click(gap());
    // the file was edited after the diff was read
    await act(async () => { reads[0]!(lines("edited").join("\n") + "\n"); });
    await settle();
    expect(gap()).toBeDisabled();

    // the edit is undone and the view loads again: the same diff text
    act(() => { window.dispatchEvent(new CustomEvent("fleet:diff-refresh", { detail: { key: "main" } })); });
    await settle();
    expect(gap()).toBeEnabled();

    fireEvent.click(gap());
    await act(async () => { reads[1]!(lines("l8").join("\n") + "\n"); });
    await settle();
    expect(screen.getByText("l3")).toBeInTheDocument();
  });
});
