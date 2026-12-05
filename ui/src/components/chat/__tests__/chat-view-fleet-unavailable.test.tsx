import { describe, it, expect, vi, afterEach } from "vitest";
import { render, screen, act, cleanup } from "@testing-library/react";

// The Fleet hub over a backend without Fleet (`/api/features` says
// `fleet: false`): a note that Fleet comes with the official app, with a
// link to download it, in place of Fleet's chat. With Fleet the hub is as
// it always was.
vi.mock("../chat-input", () => ({ ChatInput: () => <div data-testid="composer" /> }));
vi.mock("../session-toolbar", () => ({ SessionToolbar: () => null }));
vi.mock("@/lib/posthog", () => ({ capture: vi.fn(), optIn: vi.fn(), optOut: vi.fn() }));
vi.mock("@/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api")>()),
  apiFetch: vi.fn(async () => new Response("{}", { status: 200 })),
  fetchMessages: vi.fn(async () => []),
  fetchClaudeHistory: vi.fn(async () => []),
}));
const openExternalUrl = vi.hoisted(() => vi.fn());
vi.mock("@/lib/links", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/links")>()),
  openExternalUrl,
}));

import { ChatView } from "../chat-view";
import { useAppStore } from "@/stores/app-store";
import {
  ALL_SERVER_FEATURES,
  OFFICIAL_APP_DOWNLOAD_URL,
  useServerFeaturesStore,
} from "@/lib/features/server-features";
import type { Session } from "@/types/session";

const STAFF = {
  id: "staff", title: "Staff Agent", tool: "claude-code", status: "idle",
  project_path: "", permission_mode: "default", created_at: "2026-11-27T00:00:00Z",
} as Session;

const initial = useAppStore.getState();

afterEach(() => {
  cleanup();
  useAppStore.setState(initial, true);
  useServerFeaturesStore.setState({ features: ALL_SERVER_FEATURES, loaded: false });
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  localStorage.clear();
});

async function mountHub() {
  vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 200 })));
  useAppStore.setState({ sessions: [STAFF], activeSessionId: null, staffSessionId: STAFF.id });
  render(<ChatView />);
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
}

describe("ChatView — the Fleet hub without Fleet", () => {
  it("shows the note and the download link instead of Fleet's chat", async () => {
    useServerFeaturesStore.setState({ features: { ...ALL_SERVER_FEATURES, fleet: false }, loaded: true });
    await mountHub();

    expect(screen.getByText("Fleet is part of the official Fleetify app")).toBeInTheDocument();
    expect(screen.queryByTestId("composer")).toBeNull();
    const link = screen.getByText("Download the official app");
    act(() => { link.click(); });
    expect(openExternalUrl).toHaveBeenCalledWith(OFFICIAL_APP_DOWNLOAD_URL);
  });

  it("is Fleet's hub, with no note, when the backend has Fleet", async () => {
    await mountHub();

    expect(screen.queryByTestId("fleet-unavailable")).toBeNull();
    expect(screen.getByTestId("composer")).toBeInTheDocument();
  });
});
