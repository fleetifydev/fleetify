/**
 * The user's own bubble, with @-mentions of sessions highlighted, and the
 * card that stands in for a compacted conversation's summary.
 */
import React from "react";
import type { ContentBlock } from "@/types/chat";
import { LogoMark } from "@/components/brand/logo-mark";
import { ChevronRight } from "lucide-react";
import { useState, useMemo } from "react";
import { useAppStore } from "@/stores/app-store";
import { folderName } from "@/lib/utils";
import { knownMentionAt, mentionNames } from "@/lib/mentions";
import { cleanUserText } from "./directive-text";
import { MarkdownBody } from "./markdown-body";

/* ── Render text with @mention tokens highlighted ── */
/** A mention that is no known name: one word, without trailing punctuation. */
const SINGLE_WORD_MENTION_RE = /[^\s.,!?;:'")\]>]+/y;

/** The names an @mention can hold, as one string so a bubble re-renders only
 *  when they change, not on every session update: every agent's title and
 *  folder, which is what the @ picker offers. */
let mentionKeyCache: { sessions: unknown; key: string } = { sessions: null, key: "" };
function mentionKeyOf(sessions: readonly { title?: string | null; project_path?: string | null }[]): string {
  if (mentionKeyCache.sessions === sessions) return mentionKeyCache.key;
  const raw: string[] = [];
  for (const s of sessions) {
    if (s.title) raw.push(s.title);
    if (s.project_path) raw.push(folderName(s.project_path));
  }
  const key = mentionNames(raw).join("\n");
  mentionKeyCache = { sessions, key };
  return key;
}

function renderWithMentions(text: string, names: readonly string[]): React.ReactNode {
  const parts: React.ReactNode[] = [];
  let from = 0;
  let at = text.indexOf("@");
  while (at >= 0) {
    // A known agent name, spaces and all, else a single word.
    let len = knownMentionAt(text, at, names);
    if (!len) {
      SINGLE_WORD_MENTION_RE.lastIndex = at + 1;
      len = SINGLE_WORD_MENTION_RE.exec(text)?.[0].length ?? 0;
    }
    if (!len) { at = text.indexOf("@", at + 1); continue; }
    if (at > from) parts.push(text.slice(from, at));
    parts.push(
      <span key={at} style={{
        background: "rgba(96,165,250,0.12)",
        color: "rgba(96,165,250,0.9)",
        borderRadius: 4,
        padding: "0 3px",
        fontWeight: 500,
      }}>{text.slice(at, at + 1 + len)}</span>,
    );
    from = at + 1 + len;
    at = text.indexOf("@", from);
  }
  if (from < text.length) parts.push(text.slice(from));
  return parts;
}

/* ── User message ── */
export function UserMessage({ content, msgRef }: { content: ContentBlock[]; msgRef?: React.RefObject<HTMLDivElement | null> }) {
  const images = content.filter((b): b is import("@/types/chat").ImageBlock => b.type === "image");
  const rawText = content
    .filter((b): b is { type: "text"; text: string } => b.type === "text")
    .map(b => b.text).join("\n");
  // Strip ALL internal metadata — fleet status snapshot, agent-context
  // pull-ins, Auto-mode prefixes, leftover dispatch tokens. The user
  // sent only the prompt; that's all they should see when reading back.
  const text = cleanUserText(rawText);
  const mentionKey = useAppStore(s => mentionKeyOf(s.sessions));
  const names = useMemo(() => (mentionKey ? mentionKey.split("\n") : []), [mentionKey]);

  // Tool result messages have no text or images — don't render empty pills
  if (!text && images.length === 0) return null;

  // Slash-command rendering: when the bubble carries only a /command,
  // tint it blue and switch to a mono-ish stack so it reads as an
  // instruction issued to the system rather than a sentence said to
  // the agent. Single-line guard avoids hijacking long prompts that
  // happen to start with "/" (e.g. a path quoted by the user).
  const isSlashCommand = !!text && /^\/[a-zA-Z][\w-]*\b/.test(text) && !text.includes("\n");

  return (
    // Right-aligned bubble. Was: full-width outlined box that read as
    // a draft input field — confusing because user mentally maps
    // "outlined rectangle near the bottom of a chat" to "where I type".
    // Standard chat UX: user message on the right, solid subtle
    // accent background, NO outline border, capped max-width so the
    // line length stays comfortable.
    <div
      ref={msgRef}
      className="msg-in"
      style={{
        marginBottom: "var(--um-gap, 20px)",
        display: "flex",
        justifyContent: "flex-end",
      }}
    >
      <div style={{
        // Bubble itself
        maxWidth: "var(--um-max, 75%)",
        padding: "var(--um-pad, 9px 13px)",
        borderRadius: "var(--um-radius, 14px)",
        // Smaller corner on the bottom-right so the bubble visually
        // "points" back to the input below — tiny detail, big polish.
        borderBottomRightRadius: "var(--um-tail, 6px)",
        // The bubble keeps the normal neutral surface for every message —
        // the blue, mono command text below is what marks a slash command
        // as a "directive to the system", so the container itself shouldn't
        // also tint (it read as a different kind of message).
        background: "var(--secondary)",
        overflow: "hidden",
      }}>
        {images.length > 0 && (
          <div style={{ display: "flex", flexWrap: "wrap", gap: 8, marginBottom: text ? 8 : 0 }}>
            {images.map((img, i) => (
              <img
                key={i}
                src={img.preview ?? `data:${img.media_type};base64,${img.data}`}
                alt={img.name ?? `Image ${i + 1}`}
                style={{
                  maxWidth: "100%", maxHeight: 240,
                  borderRadius: 7, objectFit: "contain",
                  display: "block",
                }}
              />
            ))}
          </div>
        )}
        {text && (
          <p style={{
            fontSize: "var(--um-size, 13px)",
            color: isSlashCommand ? "#60a5fa" : "var(--c-high)",
            lineHeight: "var(--um-lh, 1.55)", whiteSpace: "pre-wrap", margin: 0,
            letterSpacing: "-0.004em",
            overflowWrap: "break-word", wordBreak: "break-word",
            fontFamily: isSlashCommand
              ? "var(--font-mono, ui-monospace, SFMono-Regular, monospace)"
              : undefined,
            fontWeight: isSlashCommand ? 500 : undefined,
          }}>
            {renderWithMentions(text, names)}
          </p>
        )}
      </div>
    </div>
  );
}

/* ── Compact summary ──
 *
 *  Rendered for the assistant message the compactor persists after a
 *  /compact run — this IS the "done" state of compaction (the running
 *  pill clears itself the moment this lands, and it renders the same way
 *  live and on reload). Plain, no box: a ✓ "Compacted successfully"
 *  confirmation in a calm (non-green) tone, with the model's structured
 *  summary (Goal / Decisions / Files / Open questions / Next steps) shown
 *  below as a faded peek — like the live "thinking" preview — that expands
 *  to the full summary on click. The next agent turn injects the same
 *  summary into its system prompt, so what the user reads here IS the
 *  continuity context. */
export function CompactSummaryCard({
  summary,
  timestamp,
}: {
  summary: string;
  timestamp: string;
}) {
  // Expanded by default — the full summary shows on arrival; click the chevron
  // to collapse it (it animates open/closed via the grid-rows transition).
  const [open, setOpen] = useState(true);
  const stamp = useMemo(() => {
    const d = new Date(timestamp);
    if (Number.isNaN(d.getTime())) return null;
    return d.toLocaleString(undefined, {
      year: "numeric",
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  }, [timestamp]);

  // Calm, theme-adaptive foreground — the confirmation reads as a normal
  // (slightly dimmed) line, not a loud green success badge.
  const labelColor = "var(--c-low)";

  return (
    <div className="fade-in" style={{ margin: "6px 0 14px" }}>
      {/* Plain inline row — no box. Fleetify mark + the done line, then the
          timestamp + disclosure chevron on the right. Mirrors the live
          "thinking"/"Compacting…" treatment; click expands the summary. */}
      <button
        type="button"
        onClick={() => setOpen(o => !o)}
        aria-expanded={open}
        style={{
          width: "100%",
          display: "flex",
          alignItems: "center",
          gap: 7,
          padding: "2px 0",
          background: "transparent",
          border: "none",
          cursor: "pointer",
          textAlign: "left",
        }}
      >
        <LogoMark size={14} style={{ flexShrink: 0 }} />
        <span
          style={{
            color: labelColor,
            fontSize: 12.5,
            fontWeight: 500,
            letterSpacing: "-0.01em",
          }}
        >
          Compacted successfully
        </span>
        <span
          style={{
            color: "var(--c-dim)",
            fontSize: 12.5,
            fontWeight: 450,
            letterSpacing: "-0.01em",
          }}
        >
          · Compaction summary
        </span>
        <span
          style={{
            marginLeft: "auto",
            display: "flex",
            alignItems: "center",
            gap: 8,
            flexShrink: 0,
          }}
        >
          {stamp && (
            <span
              style={{
                color: "var(--c-ghost)",
                fontWeight: 400,
                fontSize: 11.5,
                opacity: 0.8,
              }}
            >
              {stamp}
            </span>
          )}
          <ChevronRight
            size={12}
            style={{
              transform: open ? "rotate(90deg)" : "rotate(0deg)",
              transition: "transform 0.15s ease",
              color: "var(--c-ghost)",
            }}
          />
        </span>
      </button>
      {/* Body — a faded peek by default (mirrors the live "thinking"
          preview rail), expands to the full summary on click. */}
      {/* Collapsed by default — no peek. Click the chevron to reveal the full
          summary, which grows open with an animated grid-rows expand (the same
          smooth open/close used elsewhere), like the "Thought" disclosure. */}
      <div
        style={{
          display: "grid",
          gridTemplateRows: open ? "1fr" : "0fr",
          transition: "grid-template-rows 0.26s cubic-bezier(0.22,1,0.36,1)",
        }}
      >
        <div style={{ overflow: "hidden" }}>
          <div style={{ paddingLeft: 21, paddingTop: open ? 6 : 0, transition: "padding-top 0.26s" }}>
            <MarkdownBody text={summary} />
          </div>
        </div>
      </div>
    </div>
  );
}
