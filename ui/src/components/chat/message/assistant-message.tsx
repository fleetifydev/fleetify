/**
 * An assistant turn: its text, thinking, tool groups and cards in order.
 */
import React from "react";
import { usePaneSessionId } from "../pane-session-context";
import type { ChatMessage, ArtifactBlock, ResourceCardBlock } from "@/types/chat";
import { CitationCard } from "../citation-card";
import { useState, useEffect } from "react";
import { useChatStore } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import { getToolMeta } from "./tool-format";
import { SubagentChatRow, ToolGroup } from "./tool-rows";
import { stripDispatch } from "./directive-text";
import { MarkdownBody } from "./markdown-body";
import { ArtifactCard, renderResourceCard } from "./artifact-cards";
import { MessageStatsRow } from "./stats-row";

/* ── Assistant message ── */
export function AssistantMessage({ message, range, slim, foldChip, foldPanel, turnThinking }: {
  message: ChatMessage;
  /** Render only content blocks in [from, to): a turn folded into "Worked
   *  for…" shows its work in the fold and its answer below it. Tool results
   *  are still looked up across the whole message. */
  range?: { from?: number; to?: number };
  /** Inside a fold: no stats row, tight spacing. */
  slim?: boolean;
  /** A folded turn's "Worked for…" chip and its open steps, shown on and
   *  under this answer's stats row. */
  foldChip?: React.ReactNode;
  foldPanel?: React.ReactNode;
  /** A folded turn's reasoning from its steps, shown before this message's own. */
  turnThinking?: Array<{ text: string; durationMs?: number }>;
}) {
  const { content } = message;
  const [hovered, setHovered] = useState(false);
  // Transcript view drives which content blocks render and
  // whether thinking / tool rows come up auto-expanded:
  //
  //   normal    → render all blocks, collapsed by default
  //   thinking  → same as normal, but thinking blocks are
  //               force-expanded so the user sees the model's
  //               rationale without clicking
  //   verbose   → all blocks, both thinking AND tool rows
  //               force-expanded — full raw transcript
  //   summary   → text + artifacts only; thinking and tool
  //               rows are dropped entirely so the user gets
  //               just the conclusions
  const transcriptView = useAppStore(s => s.transcriptView);
  const forceThinkingOpen = transcriptView === "thinking" || transcriptView === "verbose";
  const forceToolOpen     = transcriptView === "verbose";
  const dropThinking      = transcriptView === "summary";
  const dropTools         = transcriptView === "summary";

  // Use tighter margin for tool-call-only messages (no text blocks).
  // Bumped 20 → 28 so the breathing room between an agent's prose
  // and the next user message feels deliberate, not a default.
  const hasText = content.some(b => b.type === "text" && (b as { type: "text"; text: string }).text.trim());
  const mb = slim ? 2 : hasText ? 28 : 6;
  const from = range?.from ?? 0;
  const to = range?.to ?? content.length;

  // Build a tool_id → tool_result lookup so each tool_use row can
  // render its own output without a second pass through `content`.
  // The result block always arrives AFTER its tool_use in the same
  // message body, so this single iteration is enough.
  const toolResultById: Record<string, { output: string; is_error: boolean }> = {};
  for (const b of content) {
    if (b.type === "tool_result") {
      const tr = b as { tool_id: string; output: string; is_error: boolean };
      if (tr.tool_id) toolResultById[tr.tool_id] = { output: tr.output, is_error: tr.is_error };
    }
  }

  // ── Surface sub-agent dispatches in the Tasks panel ──
  // Agents spawned via the native `Task` tool OR a custom orchestration MCP
  // (tool named "Agent", result carrying `agentId:` + a `<usage>` block) don't
  // flow through Fleet's own dispatch_ack pipeline, so the right-side Tasks
  // pane stayed empty. Here we parse each such tool_use + its result straight
  // from the committed message and register a completed sub-agent task (id =
  // agentId or tool_use id), with tokens / tool_uses / duration pulled from
  // the `<usage>` block. startSubagent is idempotent, so re-renders are safe.
  // the session this message belongs to: the pane's own when it is shown in one (a split pane, a session dived into
  // from Fleet's map), else the active one; never Fleet's own session by default, or its runs would take them
  const paneSid = usePaneSessionId();
  const sessId = paneSid || useAppStore.getState().activeSessionId || useAppStore.getState().staffSessionId;
  useEffect(() => {
    if (!sessId) return;
    const store = useChatStore.getState();
    for (const b of content) {
      if (b.type !== "tool_use") continue;
      const tb = b as { tool_id?: string; tool_name?: string; name?: string; input?: Record<string, unknown> };
      const tn = (tb.tool_name || tb.name || "").toLowerCase();
      if (tn !== "agent" && tn !== "task") continue;
      const res = tb.tool_id ? toolResultById[tb.tool_id] : undefined;
      const out = res?.output ?? "";
      // agentId from the result is the most stable id; fall back to tool id.
      const agentId = /agentId:\s*([A-Za-z0-9]+)/.exec(out)?.[1] || tb.tool_id || "";
      if (!agentId) continue;
      const desc = String(tb.input?.description ?? tb.input?.prompt ?? "Agent").trim().split("\n")[0] || "Agent";
      const tType = String(tb.input?.subagent_type ?? tb.input?.agent_type ?? "Agent");
      store.startSubagent(sessId, {
        id: agentId,
        toolUseId: tb.tool_id ?? null,
        description: desc.length > 80 ? desc.slice(0, 80) + "…" : desc,
        taskType: tType,
      });
      // If the result is present the run already finished — finalize with
      // the parsed usage so the card shows tokens / tool uses / duration.
      if (out) {
        const tok = Number(/total_tokens:\s*(\d+)/.exec(out)?.[1] ?? 0);
        const uses = Number(/tool_uses:\s*(\d+)/.exec(out)?.[1] ?? 0);
        const dur = Number(/duration_ms:\s*(\d+)/.exec(out)?.[1] ?? 0);
        const summary = out.replace(/<usage>[\s\S]*?<\/usage>/g, "").replace(/agentId:[\s\S]*/g, "").trim();
        store.endSubagent(sessId, agentId, res?.is_error ? "failed" : "completed", summary || null, {
          totalTokens: tok, toolUses: uses, durationMs: dur,
        });
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [message.id, content.length, sessId]);

  return (
    <div
      className="msg-in"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      style={{ marginBottom: mb }}
    >
      <div>
        {(() => {
          // Batch consecutive tool_use / tool_result blocks so we can
          // render them through ToolGroup (which collapses runs of ≥2
          // into a single "Edited N files" summary). tool_result blocks
          // never render on their own — they feed into the matching
          // tool_use row via toolResultById — so collecting them in the
          // same pass keeps the iteration simple.
          const out: React.ReactNode[] = [];
          let toolRun: Array<{
            tool_id?: string;
            tool_name?: string;
            name?: string;
            tool_kind?: string;
            input?: Record<string, unknown>;
          }> = [];
          const flushTools = (keyHint: string) => {
            if (toolRun.length === 0) return;
            // Short consecutive batches can stay as one mixed-verb group
            // ("Edited a file, ran 2 commands"). Long batches read as a
            // single mega-summary ("Ran 17 commands, edited 10 files")
            // which the user explicitly said feels like a status line and
            // not a transcript — Claude Code Desktop splits these by
            // tool-type into stacked groups instead. We follow the same
            // rule: ≤4 items stays mixed, otherwise group into runs of
            // consecutive same-verb tools.
            const SMALL_MIXED_LIMIT = 4;
            const runs: typeof toolRun[] = [];
            if (toolRun.length <= SMALL_MIXED_LIMIT) {
              runs.push(toolRun);
            } else {
              let current: typeof toolRun = [];
              let currentVerb: string | null = null;
              for (const t of toolRun) {
                const v = getToolMeta(t.tool_name || t.name || "", t.tool_kind).verb;
                if (currentVerb === null || v === currentVerb) {
                  current.push(t);
                  currentVerb = v;
                } else {
                  runs.push(current);
                  current = [t];
                  currentVerb = v;
                }
              }
              if (current.length) runs.push(current);
            }
            runs.forEach((run, ri) => {
              out.push(
                <ToolGroup
                  key={`tg-${keyHint}-${ri}`}
                  tools={run}
                  results={toolResultById}
                  forceOpen={forceToolOpen}
                  dropTools={dropTools}
                />
              );
            });
            toolRun = [];
          };
          content.forEach((block, i) => {
            if (i < from || i >= to) return;
            if (block.type === "tool_use") {
              const tb = block as {
                tool_id?: string;
                tool_name?: string;
                name?: string;
                tool_kind?: string;
                input?: Record<string, unknown>;
              };
              const tn = tb.tool_name || tb.name || "";
              // Task tool dispatches are NOT regular tools — they're
              // sub-agent runs that own their own pane on the right.
              // Render an inline "Ran agent X" row instead of folding
              // into the ToolGroup summary; clicking that row focuses
              // the Agent pane on this sub-agent. Matches Claude Code
              // Desktop's chat where the sub-agent dispatch is a slim
              // standalone line linking out to its detail view.
              if (tn === "Task" || tn === "task" || tn === "Agent" || tn === "agent") {
                flushTools(`pre-subagent-${i}`);
                const desc = String(
                  (tb.input?.description ?? tb.input?.prompt ?? "Agent")
                ).trim().split("\n")[0] || "Agent";
                out.push(
                  <SubagentChatRow
                    key={i}
                    toolUseId={tb.tool_id ?? ""}
                    fallbackTitle={desc.length > 80 ? desc.slice(0, 80) + "…" : desc}
                  />
                );
                return;
              }
              toolRun.push(tb);
              return;
            }
            if (block.type === "tool_result") {
              // Consumed via toolResultById; doesn't break the run.
              return;
            }
            // Non-tool block — flush whatever we accumulated, then
            // render this block.
            flushTools(String(i));
            if (block.type === "text") {
              const cleaned = stripDispatch(block.text);
              if (cleaned) out.push(<MarkdownBody key={i} text={cleaned} />);
            } else if (block.type === "thinking") {
              // Thinking is rendered as one consolidated chip in the
              // stats row, not inline — see ThoughtsChip in
              // MessageStatsRow. Codex emits a fresh reasoning burst
              // per tool batch; inline rendering stacked 5+ chips
              // between tools and dominated the chat.
            } else if (block.type === "artifact") {
              out.push(<ArtifactCard key={i} block={block as ArtifactBlock} />);
            } else if (block.type === "resource_card") {
              const card = renderResourceCard(block as ResourceCardBlock);
              if (card) out.push(<div key={i}>{card}</div>);
            } else if (block.type === "citations") {
              out.push(<CitationCard key={i} block={block} />);
            }
          });
          flushTools("tail");
          return out;
        })()}
        {(() => {
          // A thinking block can arrive with no text (the model's reasoning
          // withheld, only its signature sent). Such a block has nothing to
          // reveal, so it makes no "Thought" chip: an empty one stayed on the
          // message after the turn ended.
          if (slim) return null;
          const bursts = dropThinking ? [] : [...(turnThinking ?? []), ...content
            .filter((b): b is { type: "thinking"; text: string; duration_ms?: number } => b.type === "thinking")
            .filter(b => typeof b.text === "string" && b.text.trim() !== "")
            .map(b => ({ text: b.text, durationMs: b.duration_ms }))];
          // Thinking now lives ON the Fleetify mark in the stats row — click
          // the logo to reveal the reasoning. No separate inline chip.
          return (
            <MessageStatsRow
              message={message}
              hovered={hovered}
              toolOnly={!hasText}
              thinkingBursts={bursts}
              forceThoughtsOpen={forceThinkingOpen}
              lead={foldChip}
              below={foldPanel}
            />
          );
        })()}
      </div>
    </div>
  );
}
