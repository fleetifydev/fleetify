/**
 * Shared display formatters: elapsed time ("4m", "2h ago"), money ("$1.20")
 * and token counts ("12.3k"). Pure functions with no imports. Each surface
 * picks the options that reproduce the wording it has always printed, so
 * moving a component onto these helpers changes no visible text.
 * The last segment of a path is `folderName` in `lib/utils.ts`.
 */

export interface AgoOptions {
  /** Under a minute, print whole seconds ("42s"); under a second is still "now". */
  seconds?: boolean;
  /** Past a week, go on in weeks, 30-day months and 365-day years ("2w", "3mo", "1y"). */
  long?: boolean;
  /** Round to the nearest minute, then hour and day, instead of flooring. */
  round?: boolean;
  /** "4m ago" and "just now" instead of "4m" and "now". */
  suffix?: boolean;
}

/** How long ago something happened, given the elapsed milliseconds. */
export function formatAgo(elapsedMs: number, opts: AgoOptions = {}): string {
  const now = opts.suffix ? "just now" : "now";
  const ago = opts.suffix ? " ago" : "";
  if (opts.round) {
    const m = Math.max(0, Math.round(elapsedMs / 60_000));
    if (m < 1) return now;
    if (m < 60) return `${m}m${ago}`;
    if (m < 1440) return `${Math.round(m / 60)}h${ago}`;
    return `${Math.round(m / 1440)}d${ago}`;
  }
  if (opts.seconds) {
    if (elapsedMs < 1_000) return now;
    const s = Math.floor(elapsedMs / 1_000);
    if (s < 60) return `${s}s${ago}`;
  }
  const m = Math.floor(elapsedMs / 60_000);
  if (m < 1) return now;
  if (m < 60) return `${m}m${ago}`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h${ago}`;
  const d = Math.floor(h / 24);
  if (!opts.long || d < 7) return `${d}d${ago}`;
  if (d < 30) return `${Math.floor(d / 7)}w${ago}`;
  if (d < 365) return `${Math.floor(d / 30)}mo${ago}`;
  return `${Math.floor(d / 365)}y${ago}`;
}

/** A dollar amount with a fixed number of decimals: "$1.20". */
export function formatUsd(amount: number, digits = 2): string {
  return `$${amount.toFixed(digits)}`;
}

/**
 * Money spent so far: "$0" when nothing positive was spent. With `tiny`,
 * any non-zero amount under a cent reads "<$0.01" instead.
 */
export function formatSpend(amount: number | null | undefined, opts: { tiny?: boolean } = {}): string {
  const n = amount ?? 0;
  if (opts.tiny) {
    if (n === 0) return "$0";
    if (n < 0.01) return "<$0.01";
    return formatUsd(n);
  }
  return n > 0 ? formatUsd(n) : "$0";
}

/**
 * A token count: "999", "12.3k", "1.3M".
 * `whole` drops the decimal from 10k up ("12k") and treats null as 0;
 * `millions: false` stays in thousands past a million ("1250.0k").
 */
export function formatTokens(count: number, opts?: { whole?: false; millions?: boolean }): string;
export function formatTokens(count: number | null | undefined, opts: { whole: true }): string;
export function formatTokens(count: number | null | undefined, opts: { whole?: boolean; millions?: boolean } = {}): string {
  if (opts.whole) {
    const v = count ?? 0;
    if (v === 0) return "0";
    if (v < 1000) return String(v);
    if (v < 1_000_000) return `${(v / 1000).toFixed(v < 10_000 ? 1 : 0)}k`;
    return `${(v / 1_000_000).toFixed(1)}M`;
  }
  const n = count as number;
  if (opts.millions !== false && n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}
