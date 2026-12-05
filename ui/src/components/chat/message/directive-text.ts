/**
 * What the chat hides from message text: Fleet's directives and context
 * blocks, the routing prefixes, and partial directives while a reply
 * streams. The patterns are the protocol's own; this module only strips.
 */
/* ── Strip internal dispatch syntax ──
   Used on assistant text — Claude sometimes echoes its own [[DISPATCH:...]]
   tokens back; we don't want them showing up in the rendered chat. */
const DISPATCH_RE = /\[\[DISPATCH:[a-f0-9-]+\|[^\]]+\]\]/gi;
export function stripDispatch(text: string): string {
  return text.replace(DISPATCH_RE, "").replace(/\n{3,}/g, "\n\n").trim();
}

/* ── Strip backend metadata from user-facing text ──
   The frontend appends three kinds of metadata to staff/agent messages
   so Claude has the context it needs: a fleet status snapshot, per-agent
   context blocks pulled by @mention, and routing prefixes for Auto mode.
   Claude needs them; the user does NOT — and the persisted message body
   includes them, so without this pass the chat history reads like a
   debug dump every time you scroll back.

   What we strip (in order):
     1. The trailing ``\n\n---\n[FLEET STATUS - ...]...[END STATUS]`` block
     2. Each ``[AGENT CONTEXT: name]...[END CONTEXT]`` block (@mention pull-ins)
     3. Leading ``[AUTO MODE]`` routing prefix
     4. Leading ``[Auto-planner routed N task(s): ...]`` planner summary
     5. Leftover ``[[DIRECT_DISPATCH:...]]`` tokens (defensive — backend
        rewrites them to ``(✓ dispatched)`` markers, but if a stale row
        slips through we shouldn't render the raw syntax) */
const FLEET_STATUS_RE      = /(?:\n+---\n+)?\[FLEET STATUS[\s\S]*?\[END STATUS\]\s*$/m;
const AGENT_CONTEXT_RE     = /\[AGENT CONTEXT:[\s\S]*?\[END CONTEXT\]\n*/g;
const RECALL_CONTEXT_RE    = /\[RECALL CONTEXT[\s\S]*?\[END RECALL CONTEXT\]\n*/g;
const AUTO_MODE_PREFIX_RE  = /^\[AUTO MODE\]\s*/i;
const AUTO_PLAN_PREFIX_RE  = /^\[Auto-planner routed[^\]]*\]\s*\n*/;
const DIRECT_DISPATCH_RE   = /\[\[DIRECT_DISPATCH:[a-f0-9-]+\|[^\]]+\]\]/gi;
// Internal staff-side tokens the backend rewrites on its way back out
// — guard the renderer in case a row sneaks through with the raw form.
const READ_AGENT_RE        = /\[\[READ_AGENT:[a-f0-9-]+\|\d+\]\]/gi;
const DISPATCH_RAW_RE      = /\[\[DISPATCH:[^\]]+\]\]/gi;
const STOP_RESTART_RE      = /\[\[(?:STOP|RESTART):[a-f0-9-]+\]\]/gi;
// Every directive name Fleet writes as `[[NAME:…]]` (backend
// `services/dispatch.rs`), for masking one still streaming in.
const DIRECTIVE_NAMES = ["DISPATCH", "DIRECT_DISPATCH", "READ_AGENT", "STOP", "RESTART", "SPAWN", "REMEMBER_USER", "ASK"];
// Personal-memory save token — Fleet emits it to persist a durable fact about
// the user; the backend acts on it, the user shouldn't see the raw syntax.
const REMEMBER_USER_RE     = /\[\[REMEMBER_USER:[\s\S]*?\]\]/gi;
const REMEMBER_USER_PARTIAL_RE = /\[\[REMEMBER_USER:[\s\S]*$/i;
// Spawn directives — the payload is JSON (may span lines), captured up to
// the first "]]" to mirror the backend token grammar. The PARTIAL form
// masks a token still streaming in (no closing "]]" yet) so raw JSON never
// flashes in the live bubble.
const SPAWN_RAW_RE         = /\[\[SPAWN:[\s\S]*?\]\]/gi;
const SPAWN_PARTIAL_RE     = /\[\[SPAWN:[\s\S]*$/i;
// Fleet's question card (`[[ASK]]{…}[[/ASK]]`): the composer shows it as the
// card (`lib/fleet-ask.ts`), so the block never shows, whole or streaming in.
const ASK_RE               = /\[\[ASK\]\][\s\S]*?\[\[\/ASK\]\]/gi;
const ASK_PARTIAL_RE       = /\[\[ASK\]\][\s\S]*$/i;
// Internal routing markers — the backend reads these to branch into the
// compactor / prompt-rewrite flows but they shouldn't reach the chat UI.
// Strip them at render time so "/compact" shows in the bubble without the
// "[fleet:compaction]" tag glued onto the front.
const FLEET_TAG_RE         = /^\[fleet:(?:compaction|enhance-prompt|auto-intro)\]\s*/i;
export function cleanUserText(text: string): string {
  let out = text;
  out = out.replace(FLEET_STATUS_RE, "");
  out = out.replace(AGENT_CONTEXT_RE, "");
  out = out.replace(RECALL_CONTEXT_RE, "");
  out = out.replace(AUTO_PLAN_PREFIX_RE, "");
  out = out.replace(AUTO_MODE_PREFIX_RE, "");
  out = out.replace(DIRECT_DISPATCH_RE, "");
  out = out.replace(REMEMBER_USER_RE, "");
  out = out.replace(FLEET_TAG_RE, "");
  // Collapse the blank-line gulf that the deletions can leave behind.
  out = out.replace(/\n{3,}/g, "\n\n").trim();
  return out;
}

/** Internal routing tokens never belong in the rendered markdown.
 *  Backend handlers process them and SHOULD strip — but if a stale
 *  row or a still-streaming buffer slips through, the renderer is
 *  the last line of defence. Pure regex pass — no side effects. */
export function stripInternalTokens(text: string): string {
  return text
    .replace(READ_AGENT_RE, "")
    .replace(STOP_RESTART_RE, "")
    .replace(DIRECT_DISPATCH_RE, "")
    .replace(DISPATCH_RAW_RE, "")
    .replace(SPAWN_RAW_RE, "")
    .replace(SPAWN_PARTIAL_RE, "")
    .replace(ASK_RE, "")
    .replace(ASK_PARTIAL_RE, "")
    .replace(REMEMBER_USER_RE, "")
    .replace(REMEMBER_USER_PARTIAL_RE, "")
    .replace(/\n{3,}/g, "\n\n");
}

/** The live text without the directive it ends in while that one is still
 *  streaming in (no closing `]]` yet), or the `[` that may open one. Runs
 *  after `stripInternalTokens`, so any `[[` left is unclosed. */
function maskPartialDirective(text: string): string {
  const at = text.lastIndexOf("[[");
  if (at < 0) return text.endsWith("[") ? text.slice(0, -1) : text;
  const tail = text.slice(at + 2);
  if (tail.includes("]]")) return text;
  const colon = tail.indexOf(":");
  const name = (colon < 0 ? tail : tail.slice(0, colon)).toUpperCase();
  const directive = colon < 0
    ? DIRECTIVE_NAMES.some(d => d.startsWith(name))
    : DIRECTIVE_NAMES.includes(name);
  return directive ? text.slice(0, at) : text;
}

/** The live bubble's text with no directive in it, whole or half-streamed.
 *  The typewriter reveals it a few characters at a time, so a directive
 *  left in would show raw, cut short, until the reveal passed its end. */
export function stripStreamingTokens(text: string): string {
  return stripDispatch(maskPartialDirective(stripInternalTokens(text)));
}

/** How many spawn directives the live stream carries — complete tokens plus
 *  one in flight (opened but not yet closed). Drives the "creating N
 *  agents" live label while the raw tokens themselves stay masked. */
export function countSpawnTokens(text: string): number {
  const complete = text.match(SPAWN_RAW_RE)?.length ?? 0;
  const partial = SPAWN_PARTIAL_RE.test(text.replace(SPAWN_RAW_RE, "")) ? 1 : 0;
  return complete + partial;
}
