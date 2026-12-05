/**
 * Browse cards: a plugin counts as installed only when the install came
 * from the same source and path, and while per-project scopes aren't
 * enforced an installed plugin's button opens its detail page instead of
 * offering "Add scope".
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import type { CatalogPlugin, PluginInstall } from "@/types/plugin";

vi.mock("@/lib/plugin-api", () => ({
  applyUpdate: vi.fn(), fetchInstalls: vi.fn().mockResolvedValue([]),
  listCatalog: vi.fn().mockResolvedValue([]), fetchSources: vi.fn().mockResolvedValue([]),
  setAutoUpdate: vi.fn(), installPlugin: vi.fn(), uninstallPlugin: vi.fn(), uninstallScope: vi.fn(),
  setMasterEnabled: vi.fn(), setScope: vi.fn(), addSource: vi.fn(), deleteSource: vi.fn(),
  setSourceEnabled: vi.fn(), refreshSource: vi.fn(),
}));
vi.mock("@/stores/mcp-store", () => ({
  useMCPStore: { getState: () => ({ fetchAll: vi.fn(), refresh: vi.fn() }) },
}));

import { usePluginStore, installFor } from "@/stores/plugin-store";
import { ListCard } from "../ListCard";
import { HeroCard } from "../HeroCard";
import { NarrowCard } from "../NarrowCard";
import { WideCard } from "../WideCard";

const manifest = {
  name: "alpha", version: "1.0.0", description: "", providers: [], tags: [], requires_secrets: [],
  declares: { mcp_servers: 0, templates: 0, workflows: 0, prompts: 0, providers: {} },
};
const plugin = (source_id: string): CatalogPlugin => ({
  source_id, source_name: "Src", source_is_official: false, path: "alpha", featured: false, manifest,
});
const install: PluginInstall = {
  id: "alpha", plugin_name: "alpha", version: "1.0.0", source_id: "s", plugin_path: "alpha",
  commit_sha: "", install_path: "/tmp", auto_update: true, master_enabled: true,
  installed_at: null, last_updated_at: null, manifest, enablements: [],
};

const cards = [
  ["ListCard", (p: CatalogPlugin, open: () => void, get: () => void) =>
    <ListCard plugin={p} onClick={open} onInstall={get} />],
  ["HeroCard", (p: CatalogPlugin, open: () => void, get: () => void) =>
    <HeroCard plugin={p} onOpen={open} onInstall={get} />],
  ["NarrowCard", (p: CatalogPlugin, open: () => void, get: () => void) =>
    <NarrowCard plugin={p} onClick={open} onInstall={get} />],
  ["WideCard", (p: CatalogPlugin, open: () => void, get: () => void) =>
    <WideCard plugin={p} onClick={open} onInstall={get} />],
] as const;

describe.each(cards)("%s", (_name, card) => {
  beforeEach(() => usePluginStore.setState({ installs: [install], sources: [] }));

  it("an installed plugin opens its detail page, with no Add scope", () => {
    const open = vi.fn();
    const get = vi.fn();
    render(card(plugin("s"), open, get));
    expect(screen.queryByText("Add scope")).not.toBeInTheDocument();
    fireEvent.click(screen.getByText("Installed"));
    expect(open).toHaveBeenCalled();
    expect(get).not.toHaveBeenCalled();
  });

  it("the same name from another source isn't installed", () => {
    const get = vi.fn();
    render(card(plugin("other"), vi.fn(), get));
    expect(screen.queryByText("Installed")).not.toBeInTheDocument();
  });
});

describe("installFor", () => {
  it("matches by source and path", () => {
    expect(installFor([install], plugin("s"))).toBe(install);
    expect(installFor([install], plugin("other"))).toBeUndefined();
  });
});
