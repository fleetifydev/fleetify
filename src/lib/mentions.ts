/** Agent names for matching @mentions: without blanks or duplicates, the
 *  longest first, so "@Weekly changelog" is the agent of that name and not
 *  one called "Weekly". */
export function mentionNames(names: Iterable<string>): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of names) {
    const name = raw.trim();
    const key = name.toLowerCase();
    if (!name || seen.has(key)) continue;
    seen.add(key);
    out.push(name);
  }
  return out.sort((a, b) => b.length - a.length);
}

const WORD_CHAR = /[\p{L}\p{N}_-]/u;

/** How long the known name is that `text` holds right after the "@" at `at`,
 *  0 when it holds none. Names may hold spaces; `names` comes from
 *  {@link mentionNames}, so the longest one that fits wins. Letter case
 *  doesn't count, and the name must end where a word does: "@apis" is not
 *  the agent "api". */
export function knownMentionAt(text: string, at: number, names: readonly string[]): number {
  const rest = text.slice(at + 1);
  for (const name of names) {
    // Compared slice by slice: lower-casing can change a string's length
    // ("İ"), so the lower-cased text's offsets aren't the text's.
    if (rest.slice(0, name.length).toLowerCase() !== name.toLowerCase()) continue;
    const next = rest.charAt(name.length);
    if (!next || !WORD_CHAR.test(next)) return name.length;
  }
  return 0;
}
