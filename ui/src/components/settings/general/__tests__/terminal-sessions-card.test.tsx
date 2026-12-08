import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor, act } from "@testing-library/react";

// The card talks to the backend through apiFetch; nothing here reaches the
// network.
const apiFetch = vi.hoisted(() => vi.fn<(url: string, init?: RequestInit) => Promise<Response>>());
vi.mock("@/lib/api", () => ({ apiFetch }));

import { TerminalSessionsCard } from "../terminal-sessions-card";

const TITLE = "Show sessions from other apps";
const DESC = "Agent sessions you start in other apps, such as a terminal, appear in Fleet and stay in sync.";
const SETTINGS = "/api/cli-sessions/settings";
const SAVE_FAILED = "Couldn't save this setting.";

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 });
const failed = () => new Response("db error: disk full", { status: 500 });

/** The backend's side of the switch. `saved` is what it holds; a PUT stores
 *  what it is sent and answers with it, like the route. `read` and `save`
 *  give another answer, for a request that fails or stays pending; a `save`
 *  that returns nothing lets the PUT through. */
function backend(saved: boolean, answers: {
  read?: () => Promise<Response>;
  save?: () => Promise<Response> | undefined;
} = {}) {
  const state = { saved };
  apiFetch.mockImplementation(async (url, init) => {
    if (url !== SETTINGS) return new Response("not found", { status: 404 });
    if (init?.method === "PUT") {
      const instead = answers.save?.();
      if (instead) return instead;
      state.saved = (JSON.parse(init.body as string) as { enabled: boolean }).enabled;
      return json({ enabled: state.saved });
    }
    return answers.read ? answers.read() : json({ enabled: state.saved });
  });
  return state;
}

/** What each PUT sent, in order. */
const saves = () => apiFetch.mock.calls
  .filter(([, init]) => init?.method === "PUT")
  .map(([, init]) => JSON.parse(init?.body as string));

/** An answer the test gives later. */
function pending() {
  let answer!: (res: Response) => void;
  const promise = new Promise<Response>((resolve) => { answer = resolve; });
  return { promise, answer };
}

/** Lets the answers the card waits for land, inside act. */
const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });

const toggle = () => screen.getByRole("switch", { name: TITLE });
const isOn = () => toggle().getAttribute("aria-checked") === "true";

beforeEach(() => {
  apiFetch.mockReset();
});

describe("TerminalSessionsCard", () => {
  it("has the exact title and description", async () => {
    backend(true);
    render(<TerminalSessionsCard />);
    expect(screen.getByText(TITLE)).toBeInTheDocument();
    expect(screen.getByText(DESC)).toBeInTheDocument();
    await settle();
  });

  it("shows the switch off when the backend says it is off", async () => {
    backend(false);
    render(<TerminalSessionsCard />);
    await waitFor(() => expect(isOn()).toBe(false));
    // One read of the settings route, and nothing saved.
    expect(apiFetch.mock.calls).toEqual([[SETTINGS]]);
  });

  it("shows on until the saved choice has loaded", async () => {
    const read = pending();
    backend(false, { read: () => read.promise });
    render(<TerminalSessionsCard />);
    // On is the default, so that is what shows meanwhile.
    expect(isOn()).toBe(true);

    await act(async () => { read.answer(json({ enabled: false })); });
    await waitFor(() => expect(isOn()).toBe(false));
  });

  it("stays on when the saved choice can't be read", async () => {
    backend(false, { read: async () => failed() });
    render(<TerminalSessionsCard />);
    await settle();
    expect(apiFetch).toHaveBeenCalledTimes(1);
    expect(isOn()).toBe(true);
    // Nothing the user did failed, so there is nothing to report.
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("turning it on saves that and shows it on", async () => {
    const state = backend(false);
    render(<TerminalSessionsCard />);
    await waitFor(() => expect(isOn()).toBe(false));

    fireEvent.click(toggle());
    await waitFor(() => expect(saves()).toEqual([{ enabled: true }]));
    await settle();
    expect(state.saved).toBe(true);
    expect(isOn()).toBe(true);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("turning it off saves that and shows it off", async () => {
    const state = backend(true);
    render(<TerminalSessionsCard />);
    await settle();
    expect(isOn()).toBe(true);

    fireEvent.click(toggle());
    await waitFor(() => expect(saves()).toEqual([{ enabled: false }]));
    await settle();
    expect(state.saved).toBe(false);
    expect(isOn()).toBe(false);
  });

  it("shows the change at once, before the backend has answered", async () => {
    const save = pending();
    backend(false, { save: () => save.promise });
    render(<TerminalSessionsCard />);
    await waitFor(() => expect(isOn()).toBe(false));

    fireEvent.click(toggle());
    expect(isOn()).toBe(true);

    await act(async () => { save.answer(json({ enabled: true })); });
    await settle();
    expect(isOn()).toBe(true);
  });

  it("flips back and says so under its row when the save fails", async () => {
    const state = backend(false, { save: async () => failed() });
    render(<TerminalSessionsCard />);
    await waitFor(() => expect(isOn()).toBe(false));

    fireEvent.click(toggle());
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(SAVE_FAILED);
    expect(alert.parentElement).toHaveTextContent(TITLE);
    expect(saves()).toEqual([{ enabled: true }]);
    expect(state.saved).toBe(false);
    expect(isOn()).toBe(false);
  });

  it("flips back when the request never reaches the backend", async () => {
    backend(true, { save: async () => { throw new TypeError("Failed to fetch"); } });
    render(<TerminalSessionsCard />);
    await settle();

    fireEvent.click(toggle());
    expect(await screen.findByRole("alert")).toHaveTextContent(SAVE_FAILED);
    expect(isOn()).toBe(true);
  });

  it("clears the message on the next save that works", async () => {
    let fail = true;
    const state = backend(false, { save: () => (fail ? Promise.resolve(failed()) : undefined) });
    render(<TerminalSessionsCard />);
    await waitFor(() => expect(isOn()).toBe(false));

    fireEvent.click(toggle());
    expect(await screen.findByRole("alert")).toHaveTextContent(SAVE_FAILED);

    fail = false;
    fireEvent.click(toggle());
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(isOn()).toBe(true);
    expect(state.saved).toBe(true);
  });

  it("keeps a choice made before the saved one arrived", async () => {
    const read = pending();
    const state = backend(true, { read: () => read.promise });
    render(<TerminalSessionsCard />);

    fireEvent.click(toggle());
    await waitFor(() => expect(saves()).toEqual([{ enabled: false }]));
    await settle();
    expect(isOn()).toBe(false);

    // The read was sent before the save, so its answer is the old choice.
    await act(async () => { read.answer(json({ enabled: true })); });
    await settle();
    expect(isOn()).toBe(false);
    expect(state.saved).toBe(false);
  });

  it("sends one save at a time", async () => {
    const save = pending();
    backend(false, { save: () => save.promise });
    render(<TerminalSessionsCard />);
    await waitFor(() => expect(isOn()).toBe(false));

    fireEvent.click(toggle());
    fireEvent.click(toggle());
    await settle();
    expect(saves()).toEqual([{ enabled: true }]);

    await act(async () => { save.answer(json({ enabled: true })); });
    await settle();
    expect(isOn()).toBe(true);
  });
});
