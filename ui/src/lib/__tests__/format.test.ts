/**
 * Pins what every relative-time, money, token-count and path-name formatter
 * in the renderer prints, so they can share one implementation without any
 * surface printing something new.
 *
 * `legacy` holds verbatim copies of the formatters as they were written in
 * each component before they were merged; the tables below are what those
 * copies print. The shared helpers must print the same tables.
 */
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { formatAgo, formatSpend, formatTokens, formatUsd } from "@/lib/format";
import { folderName } from "@/lib/utils";

const NOW = Date.UTC(2026, 11, 5, 12, 0, 0);
const S = 1_000, M = 60_000, H = 3_600_000, D = 86_400_000;

/** Elapsed times, around every unit boundary. */
const ELAPSED = [
  -5 * M, -1, 0, 999, 1000, 59 * S, 59_999, M, 89 * S, 90 * S, 59 * M, 59 * M + 59 * S, 60 * M,
  89 * M + 59 * S, 90 * M, 23 * H + 29 * M, 23 * H + 30 * M, 23 * H + 59 * M, 24 * H, 36 * H,
  6 * D + 23 * H, 7 * D, 13 * D, 29 * D, 30 * D, 364 * D, 365 * D, 800 * D,
];
const isoAgo = (ms: number) => new Date(NOW - ms).toISOString();

const PRINTED = {
  /** layout/sidebar.tsx `timeAgo` */
  sidebar: ["now", "now", "now", "now", "now", "now", "now", "1m", "1m", "1m", "59m", "59m", "1h", "1h", "1h", "23h", "23h", "23h", "1d", "1d", "6d", "7d", "13d", "29d", "30d", "364d", "365d", "800d"],
  /** agent/new-agent-dialog.tsx `timeAgo`, dashboard/fleet-panel/router-section.tsx `agoLabel` */
  dialog: ["just now", "just now", "just now", "just now", "just now", "just now", "just now", "1m ago", "1m ago", "1m ago", "59m ago", "59m ago", "1h ago", "1h ago", "1h ago", "23h ago", "23h ago", "23h ago", "1d ago", "1d ago", "6d ago", "7d ago", "13d ago", "29d ago", "30d ago", "364d ago", "365d ago", "800d ago"],
  /** chat/session-toolbar.tsx `formatRelative` */
  toolbar: ["now", "now", "now", "now", "now", "now", "now", "1m", "1m", "1m", "59m", "59m", "1h", "1h", "1h", "23h", "23h", "23h", "1d", "1d", "6d", "1w", "1w", "4w", "1mo", "12mo", "1y", "2y"],
  /** dashboard/fleet-panel/index.tsx `relativeAgo` */
  panel: ["now", "now", "now", "now", "1s", "59s", "59s", "1m", "1m", "1m", "59m", "59m", "1h", "1h", "1h", "23h", "23h", "23h", "1d", "1d", "6d", "7d", "13d", "29d", "30d", "364d", "365d", "800d"],
  /** fleet/fleet-cards.tsx `agoMs` / `agoAt` (rounded, not floored) */
  rounded: ["now", "now", "now", "now", "now", "1m", "1m", "1m", "1m", "2m", "59m", "1h", "1h", "2h", "2h", "23h", "24h", "24h", "1d", "2d", "7d", "7d", "13d", "29d", "30d", "364d", "365d", "800d"],
  /** workflows/WorkflowsPage.tsx `formatPast`; DATE = the locale's short date */
  past: ["just now", "just now", "just now", "just now", "just now", "just now", "just now", "1m ago", "1m ago", "1m ago", "59m ago", "59m ago", "1h ago", "1h ago", "1h ago", "23h ago", "23h ago", "23h ago", "1d ago", "1d ago", "6d ago", "DATE", "DATE", "DATE", "DATE", "DATE", "DATE", "DATE"],
};

const COSTS = [undefined, null, 0, -1, 0.001, 0.005, 0.0099, 0.01, 0.015, 1, 12.345, 1234.5];
const AMOUNTS = [0, -1, 0.001, 0.005, 0.01, 1, 12.345, 1234.5];
const TOKENS = [undefined, null, 0, -5, 1, 999, 1000, 1049, 1050, 9999, 9950, 10000, 12345, 999499, 999500, 999999, 1000000, 1250000, NaN];
const COUNTS = TOKENS.filter((n): n is number => n != null);
const PATHS = ["", "/", "///", "a", "a/b", "/Users/foo/bar", "/Users/foo/bar/", "C:\\Users\\foo\\bar", "C:\\foo\\bar\\", "mixed/path\\leaf", "//server/share"];

const MONEY = {
  /** dashboard/fleet-panel/index.tsx `fmtCost` */
  spendTiny: ["$0", "$0", "$0", "<$0.01", "<$0.01", "<$0.01", "<$0.01", "$0.01", "$0.01", "$1.00", "$12.35", "$1234.50"],
  /** fleet/fleet-cards.tsx `money` */
  spend: ["$0", "$0", "$0", "$0", "$0.00", "$0.01", "$0.01", "$0.01", "$0.01", "$1.00", "$12.35", "$1234.50"],
  /** dashboard/fleet-panel/router-section.tsx `fmtUsd` */
  usd2: ["$0.00", "$-1.00", "$0.00", "$0.01", "$0.01", "$1.00", "$12.35", "$1234.50"],
  /** chat/staff-message-cards.tsx `fmtUsd` (null and undefined first) */
  usd4: ["—", "—", "$0.0000", "$-1.0000", "$0.0010", "$0.0050", "$0.0100", "$1.0000", "$12.3450", "$1234.5000"],
};

const TOKEN_TEXT = {
  /** dashboard/fleet-panel/index.tsx `fmtTokens` (over TOKENS) */
  panel: ["0", "0", "0", "-5", "1", "999", "1.0k", "1.0k", "1.1k", "10.0k", "9.9k", "10k", "12k", "999k", "1000k", "1000k", "1.0M", "1.3M", "NaNM"],
  /** chat/message-content.tsx `fmtTokens` (over COUNTS) */
  message: ["0", "-5", "1", "999", "1.0k", "1.0k", "1.1k", "10.0k", "9.9k", "10.0k", "12.3k", "999.5k", "999.5k", "1000.0k", "1.0M", "1.3M", "NaN"],
  /** workspace/workspace-panel.tsx task-card `fmtTokens` (over COUNTS) */
  workspace: ["0", "-5", "1", "999", "1.0k", "1.0k", "1.1k", "10.0k", "9.9k", "10.0k", "12.3k", "999.5k", "999.5k", "1000.0k", "1000.0k", "1250.0k", "NaN"],
};

/** lib/utils.ts `folderName` and marketplace/install/UninstallDialog.tsx `basename` */
const LAST_SEGMENT = ["", "/", "///", "a", "b", "bar", "bar", "bar", "bar", "leaf", "share"];

/* ── Verbatim copies of the formatters before they were merged ── */
const legacy = {
  sidebarTimeAgo(iso: string | null): string {
    if (!iso) return "";
    const d = Date.now() - new Date(iso).getTime();
    const m = Math.floor(d / 60_000);
    const h = Math.floor(d / 3_600_000);
    const day = Math.floor(d / 86_400_000);
    if (m < 1) return "now";
    if (m < 60) return `${m}m`;
    if (h < 24) return `${h}h`;
    return `${day}d`;
  },
  dialogTimeAgo(iso: string) {
    const d = Date.now() - new Date(iso).getTime();
    const m = Math.floor(d / 60000);
    if (m < 1) return "just now";
    if (m < 60) return `${m}m ago`;
    const h = Math.floor(m / 60);
    return h < 24 ? `${h}h ago` : `${Math.floor(h / 24)}d ago`;
  },
  toolbarRelative(iso: string): string {
    if (!iso) return "";
    const t = Date.parse(iso);
    if (Number.isNaN(t)) return "";
    const sec = Math.max(0, (Date.now() - t) / 1000);
    if (sec < 60)               return "now";
    if (sec < 3600)             return `${Math.floor(sec / 60)}m`;
    if (sec < 86400)            return `${Math.floor(sec / 3600)}h`;
    if (sec < 86400 * 7)        return `${Math.floor(sec / 86400)}d`;
    if (sec < 86400 * 30)       return `${Math.floor(sec / (86400 * 7))}w`;
    if (sec < 86400 * 365)      return `${Math.floor(sec / (86400 * 30))}mo`;
    return `${Math.floor(sec / (86400 * 365))}y`;
  },
  panelRelativeAgo(iso: string | number | null | undefined): string {
    if (!iso) return "";
    const t = typeof iso === "number" ? iso : Date.parse(iso);
    if (!isFinite(t)) return "";
    const d = Date.now() - t;
    if (d < 1_000) return "now";
    const s = Math.floor(d / 1_000);
    if (s < 60) return `${s}s`;
    const m = Math.floor(d / 60_000);
    if (m < 60) return `${m}m`;
    const h = Math.floor(d / 3_600_000);
    if (h < 24) return `${h}h`;
    const day = Math.floor(d / 86_400_000);
    return `${day}d`;
  },
  agoLabel(tsSec: number): string {
    const mins = Math.floor((Date.now() / 1000 - tsSec) / 60);
    if (mins < 1) return "just now";
    if (mins < 60) return `${mins}m ago`;
    const h = Math.floor(mins / 60);
    if (h < 24) return `${h}h ago`;
    return `${Math.floor(h / 24)}d ago`;
  },
  agoMs: (ms: number) => { const m = Math.max(0, Math.round(ms / 60000)); return m < 1 ? "now" : m < 60 ? `${m}m` : m < 1440 ? `${Math.round(m / 60)}h` : `${Math.round(m / 1440)}d`; },
  agoAt: (now: number, iso: string | null) => {
    if (!iso) return "";
    const m = Math.max(0, Math.round((now - new Date(iso).getTime()) / 60000));
    return m < 1 ? "now" : m < 60 ? `${m}m` : m < 1440 ? `${Math.round(m / 60)}h` : `${Math.round(m / 1440)}d`;
  },
  formatPast(iso: string | null | undefined): string | null {
    if (!iso) return null;
    const diff = Date.now() - new Date(iso).getTime();
    if (diff < 0) return "just now";
    const mins = Math.floor(diff / 60_000);
    if (mins < 1) return "just now";
    if (mins < 60) return `${mins}m ago`;
    const hrs = Math.floor(mins / 60);
    if (hrs < 24) return `${hrs}h ago`;
    const days = Math.floor(hrs / 24);
    if (days < 7) return `${days}d ago`;
    return new Date(iso).toLocaleDateString(undefined, { month: "short", day: "numeric" });
  },
  fmtCost(c: number | null | undefined): string {
    const n = c ?? 0;
    if (n === 0) return "$0";
    if (n < 0.01) return "<$0.01";
    return `$${n.toFixed(2)}`;
  },
  money: (n: number | undefined | null) => ((n ?? 0) > 0 ? `$${(n ?? 0).toFixed(2)}` : "$0"),
  fmtUsd(v: number): string {
    return `$${v.toFixed(2)}`;
  },
  fmtUsd4: (n: number | undefined | null) => n == null ? "—" : `$${n.toFixed(4)}`,
  panelTokens(n: number | null | undefined): string {
    const v = n ?? 0;
    if (v === 0) return "0";
    if (v < 1000) return String(v);
    if (v < 1_000_000) return `${(v / 1000).toFixed(v < 10_000 ? 1 : 0)}k`;
    return `${(v / 1_000_000).toFixed(1)}M`;
  },
  messageTokens(n: number): string {
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
    if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
    return String(n);
  },
  workspaceTokens: (n: number) => {
    if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
    return String(n);
  },
  folderName(path: string | null | undefined): string {
    if (!path) return "";
    const parts = path.split(/[/\\]/).filter(Boolean);
    return parts[parts.length - 1] ?? path;
  },
  uninstallBasename(p: string): string {
    const parts = p.split(/[/\\]/).filter(Boolean);
    return parts.length > 0 ? parts[parts.length - 1]! : p;
  },
};

const shortDate = (iso: string) => new Date(iso).toLocaleDateString(undefined, { month: "short", day: "numeric" });
const withDates = (table: string[]) => table.map((v, i) => (v === "DATE" ? shortDate(isoAgo(ELAPSED[i]!)) : v));

beforeAll(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});
afterAll(() => {
  vi.useRealTimers();
});

describe("the formatters as each surface wrote them", () => {
  it("relative time", () => {
    expect(ELAPSED.map((e) => legacy.sidebarTimeAgo(isoAgo(e)))).toEqual(PRINTED.sidebar);
    expect(ELAPSED.map((e) => legacy.dialogTimeAgo(isoAgo(e)))).toEqual(PRINTED.dialog);
    expect(ELAPSED.map((e) => legacy.agoLabel((NOW - e) / 1000))).toEqual(PRINTED.dialog);
    expect(ELAPSED.map((e) => legacy.toolbarRelative(isoAgo(e)))).toEqual(PRINTED.toolbar);
    expect(ELAPSED.map((e) => legacy.panelRelativeAgo(isoAgo(e)))).toEqual(PRINTED.panel);
    expect(ELAPSED.map((e) => legacy.panelRelativeAgo(NOW - e))).toEqual(PRINTED.panel);
    expect(ELAPSED.map((e) => legacy.agoMs(e))).toEqual(PRINTED.rounded);
    expect(ELAPSED.map((e) => legacy.agoAt(NOW, isoAgo(e)))).toEqual(PRINTED.rounded);
    expect(ELAPSED.map((e) => legacy.formatPast(isoAgo(e)))).toEqual(withDates(PRINTED.past));
  });

  it("relative time for missing or unreadable input", () => {
    expect(legacy.sidebarTimeAgo(null)).toBe("");
    expect(legacy.sidebarTimeAgo("nope")).toBe("NaNd");
    expect(legacy.dialogTimeAgo("nope")).toBe("NaNd ago");
    expect(legacy.toolbarRelative("")).toBe("");
    expect(legacy.toolbarRelative("nope")).toBe("");
    expect(legacy.panelRelativeAgo(null)).toBe("");
    expect(legacy.panelRelativeAgo(0)).toBe("");
    expect(legacy.panelRelativeAgo("nope")).toBe("");
    expect(legacy.agoMs(NaN)).toBe("NaNd");
    expect(legacy.agoAt(NOW, null)).toBe("");
    expect(legacy.agoAt(NOW, "nope")).toBe("NaNd");
    expect(legacy.formatPast(null)).toBeNull();
    expect(legacy.formatPast("nope")).toBe(new Date("nope").toLocaleDateString(undefined, { month: "short", day: "numeric" }));
  });

  it("money", () => {
    expect(COSTS.map((c) => legacy.fmtCost(c))).toEqual(MONEY.spendTiny);
    expect(COSTS.map((c) => legacy.money(c))).toEqual(MONEY.spend);
    expect(AMOUNTS.map((a) => legacy.fmtUsd(a))).toEqual(MONEY.usd2);
    expect([null, undefined, ...AMOUNTS].map((a) => legacy.fmtUsd4(a))).toEqual(MONEY.usd4);
  });

  it("token counts", () => {
    expect(TOKENS.map((t) => legacy.panelTokens(t))).toEqual(TOKEN_TEXT.panel);
    expect(COUNTS.map((t) => legacy.messageTokens(t))).toEqual(TOKEN_TEXT.message);
    expect(COUNTS.map((t) => legacy.workspaceTokens(t))).toEqual(TOKEN_TEXT.workspace);
  });

  it("the last segment of a path", () => {
    expect(PATHS.map((p) => legacy.folderName(p))).toEqual(LAST_SEGMENT);
    expect(PATHS.map((p) => legacy.uninstallBasename(p))).toEqual(LAST_SEGMENT);
    expect(legacy.folderName(null)).toBe("");
    expect(legacy.folderName(undefined)).toBe("");
  });
});

describe("the shared helpers print the same", () => {
  /** How each surface now calls the shared helper, given an ISO timestamp. */
  const sidebar = (iso: string | null) => (iso ? formatAgo(Date.now() - new Date(iso).getTime()) : "");
  const dialog = (iso: string) => formatAgo(Date.now() - new Date(iso).getTime(), { suffix: true });
  const agoLabel = (tsSec: number) => formatAgo(Date.now() - tsSec * 1000, { suffix: true });
  const toolbar = (iso: string) => {
    if (!iso) return "";
    const t = Date.parse(iso);
    if (Number.isNaN(t)) return "";
    return formatAgo(Date.now() - t, { long: true });
  };
  const panel = (iso: string | number | null | undefined) => {
    if (!iso) return "";
    const t = typeof iso === "number" ? iso : Date.parse(iso);
    if (!isFinite(t)) return "";
    return formatAgo(Date.now() - t, { seconds: true });
  };
  const agoAt = (now: number, iso: string | null) => (iso ? formatAgo(now - new Date(iso).getTime(), { round: true }) : "");
  const formatPast = (iso: string | null | undefined) => {
    if (!iso) return null;
    const diff = Date.now() - new Date(iso).getTime();
    if (diff < 0 || Math.floor(diff / 86_400_000) < 7) return formatAgo(diff, { suffix: true });
    return new Date(iso).toLocaleDateString(undefined, { month: "short", day: "numeric" });
  };

  it("relative time", () => {
    expect(ELAPSED.map((e) => sidebar(isoAgo(e)))).toEqual(PRINTED.sidebar);
    expect(ELAPSED.map((e) => dialog(isoAgo(e)))).toEqual(PRINTED.dialog);
    expect(ELAPSED.map((e) => agoLabel((NOW - e) / 1000))).toEqual(PRINTED.dialog);
    expect(ELAPSED.map((e) => toolbar(isoAgo(e)))).toEqual(PRINTED.toolbar);
    expect(ELAPSED.map((e) => panel(isoAgo(e)))).toEqual(PRINTED.panel);
    expect(ELAPSED.map((e) => panel(NOW - e))).toEqual(PRINTED.panel);
    expect(ELAPSED.map((e) => formatAgo(e, { round: true }))).toEqual(PRINTED.rounded);
    expect(ELAPSED.map((e) => agoAt(NOW, isoAgo(e)))).toEqual(PRINTED.rounded);
    expect(ELAPSED.map((e) => formatPast(isoAgo(e)))).toEqual(withDates(PRINTED.past));
  });

  it("relative time for missing or unreadable input", () => {
    expect(sidebar(null)).toBe(legacy.sidebarTimeAgo(null));
    expect(sidebar("nope")).toBe(legacy.sidebarTimeAgo("nope"));
    expect(dialog("nope")).toBe(legacy.dialogTimeAgo("nope"));
    expect(toolbar("nope")).toBe(legacy.toolbarRelative("nope"));
    expect(panel("nope")).toBe(legacy.panelRelativeAgo("nope"));
    expect(formatAgo(NaN, { round: true })).toBe(legacy.agoMs(NaN));
    expect(agoAt(NOW, "nope")).toBe(legacy.agoAt(NOW, "nope"));
    expect(formatPast(null)).toBe(legacy.formatPast(null));
    expect(formatPast("nope")).toBe(legacy.formatPast("nope"));
  });

  it("matches the old formatters every 7 seconds of the first day and every hour of two years", () => {
    const samples: number[] = [];
    for (let s = -7; s <= 86_400; s += 7) samples.push(s * 1000);
    for (let h = 0; h <= 2 * 365 * 24; h += 1) samples.push(h * H + 17);
    const differ: string[] = [];
    for (const e of samples) {
      const iso = isoAgo(e);
      const pairs: [string, string | null, string | null][] = [
        ["sidebar", sidebar(iso), legacy.sidebarTimeAgo(iso)],
        ["dialog", dialog(iso), legacy.dialogTimeAgo(iso)],
        ["toolbar", toolbar(iso), legacy.toolbarRelative(iso)],
        ["panel", panel(iso), legacy.panelRelativeAgo(iso)],
        ["agoLabel", agoLabel((NOW - e) / 1000), legacy.agoLabel((NOW - e) / 1000)],
        ["rounded", formatAgo(e, { round: true }), legacy.agoMs(e)],
        ["past", formatPast(iso), legacy.formatPast(iso)],
      ];
      for (const [name, now, before] of pairs) if (now !== before) differ.push(`${name} @${e}: ${now} != ${before}`);
    }
    expect(differ).toEqual([]);
  });

  it("money", () => {
    expect(COSTS.map((c) => formatSpend(c, { tiny: true }))).toEqual(MONEY.spendTiny);
    expect(COSTS.map((c) => formatSpend(c))).toEqual(MONEY.spend);
    expect(AMOUNTS.map((a) => formatUsd(a))).toEqual(MONEY.usd2);
    expect([null, undefined, ...AMOUNTS].map((a) => (a == null ? "—" : formatUsd(a, 4)))).toEqual(MONEY.usd4);
  });

  it("token counts", () => {
    expect(TOKENS.map((t) => formatTokens(t, { whole: true }))).toEqual(TOKEN_TEXT.panel);
    expect(COUNTS.map((t) => formatTokens(t))).toEqual(TOKEN_TEXT.message);
    expect(COUNTS.map((t) => formatTokens(t, { millions: false }))).toEqual(TOKEN_TEXT.workspace);
  });

  it("the last segment of a path", () => {
    expect(PATHS.map((p) => folderName(p))).toEqual(LAST_SEGMENT);
    expect(folderName(null)).toBe("");
    expect(folderName(undefined)).toBe("");
  });
});
