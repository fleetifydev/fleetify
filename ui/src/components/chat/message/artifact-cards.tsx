/**
 * Resource and artifact cards: what a tool produced (files, images, data),
 * with preview, open and download.
 */
import React from "react";
import type { ArtifactBlock, ResourceCardBlock } from "@/types/chat";
import { SkillsCard, HooksCard, CommandsCard, UsageCard, MCPStatusCard, InfoCard, ModeNoticeCard, ContextCard, DiffCard, MemoryFilesCard } from "../staff-message-cards";
import { ChevronRight, Copy, Check, FileText, Download, Code2, BarChart2, BookOpen, Image } from "lucide-react";
import { useState, useCallback } from "react";
import { MarkdownBody } from "./markdown-body";

/* ── Artifact helpers ── */
/** Dispatch a ResourceCardBlock to its specific card component.
 *  The data shape for each card_kind is determined by the chat-input
 *  slash-command dispatcher that produced the block (see chat-input.tsx
 *  handleIntent). Returning null when the kind isn't recognised keeps
 *  forward-compat soft — an older client sees an unknown card kind as
 *  a no-op instead of a crash. */
export function renderResourceCard(block: ResourceCardBlock): React.ReactNode {
  const data = (block.data ?? {}) as Record<string, unknown>;
  switch (block.card_kind) {
    case "skills":
      return <SkillsCard items={(data.items as never) || []} provider={String(data.provider ?? "")} />;
    case "hooks":
      return <HooksCard items={(data.items as never) || []} provider={String(data.provider ?? "")} />;
    case "commands":
      return <CommandsCard items={(data.items as never) || []} provider={String(data.provider ?? "")} kind="commands" />;
    case "prompts":
      return <CommandsCard items={(data.items as never) || []} provider={String(data.provider ?? "")} kind="prompts" />;
    case "usage":
      return <UsageCard data={data as never} />;
    case "context":
      return <ContextCard
        usedTokens={Number(data.used_tokens ?? 0)}
        maxTokens={Number(data.max_tokens ?? 0)}
        percent={Number(data.percent ?? 0)}
      />;
    case "mcp":
      return <MCPStatusCard servers={(data.servers as never) || []} />;
    case "info":
      return <InfoCard
        title={String(data.title ?? "")}
        message={String(data.message ?? "")}
        tone={(data.tone as "info" | "warn" | "error" | undefined) ?? "info"}
      />;
    case "mode_notice":
      return <ModeNoticeCard
        mode={String(data.mode ?? "")}
        note={data.note ? String(data.note) : undefined}
      />;
    case "diff":
      return <DiffCard
        diff={String(data.diff ?? "")}
        files={Number(data.file_count ?? 0)}
        isRepo={Boolean(data.is_repo ?? false)}
      />;
    case "memory":
      return <MemoryFilesCard files={(data.files as never) || []} />;
    default:
      return null;
  }
}


function artifactIcon(artifactType: ArtifactBlock["artifact_type"]): React.ReactNode {
  switch (artifactType) {
    case "code":   return <Code2 size={13} />;
    case "data":   return <BarChart2 size={13} />;
    case "report": return <BookOpen size={13} />;
    case "image":  return <Image size={13} />;
    default:       return <FileText size={13} />;
  }
}

function fmtBytes(n: number): string {
  if (n >= 1_048_576) return `${(n / 1_048_576).toFixed(1)} MB`;
  if (n >= 1_024)     return `${(n / 1_024).toFixed(1)} KB`;
  return `${n} B`;
}

/* ── Artifact card ── */
export function ArtifactCard({ block }: { block: ArtifactBlock }) {
  const [expanded, setExpanded] = useState(false);
  const [copied, setCopied]     = useState(false);

  const isCode   = block.artifact_type === "code";
  const isReport = block.artifact_type === "report";
  const isFile   = block.artifact_type === "file";
  const isData   = block.artifact_type === "data";

  const sizeLabel = block.size_bytes != null ? fmtBytes(block.size_bytes) : null;

  const handleCopy = useCallback(() => {
    navigator.clipboard.writeText(block.content).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1800);
    });
  }, [block.content]);

  const handleDownload = useCallback(() => {
    const blob = new Blob([block.content], { type: "text/plain" });
    const url  = URL.createObjectURL(blob);
    const a    = document.createElement("a");
    a.href     = url;
    a.download = block.name;
    a.click();
    URL.revokeObjectURL(url);
  }, [block.content, block.name]);

  /* Badge colour — blue-toned, no green */
  const badgeBg    = "rgba(96,165,250,0.10)";
  const badgeColor = "rgba(96,165,250,0.80)";
  const accentBrd  = "rgba(96,165,250,0.18)";

  return (
    <div
      className="fade-in"
      style={{
        margin: "8px 0 14px",
        borderRadius: 10,
        border: "1px solid var(--c-brd)",
        background: "var(--c-srf)",
        overflow: "hidden",
      }}
    >
      {/* ── Header row ── */}
      <div
        style={{
          display: "flex",
          alignItems: "center",
          gap: 8,
          padding: "9px 12px",
          borderBottom: "1px solid var(--c-brd)",
          background: "var(--c-srf2)",
        }}
      >
        {/* Icon */}
        <span style={{ color: badgeColor, display: "flex", flexShrink: 0 }}>
          {artifactIcon(block.artifact_type)}
        </span>

        {/* Name */}
        <span
          style={{
            fontSize: 12.5,
            fontWeight: 600,
            color: "var(--c-high)",
            fontFamily: isCode || isData ? "var(--font-mono)" : "inherit",
            flex: 1,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          }}
        >
          {block.name}
        </span>

        {/* Type badge */}
        <span
          style={{
            fontSize: 10,
            fontWeight: 600,
            letterSpacing: "0.08em",
            textTransform: "uppercase",
            color: badgeColor,
            background: badgeBg,
            border: `1px solid ${accentBrd}`,
            padding: "1px 6px",
            borderRadius: 4,
            flexShrink: 0,
          }}
        >
          {block.artifact_type}
        </span>

        {/* Language sub-badge (code only) */}
        {isCode && block.language && (
          <span
            style={{
              fontSize: 10,
              color: "var(--c-dim)",
              background: "var(--c-srf)",
              border: "1px solid var(--c-brd)",
              padding: "1px 5px",
              borderRadius: 4,
              fontFamily: "var(--font-mono)",
              flexShrink: 0,
            }}
          >
            {block.language}
          </span>
        )}

        {/* Size */}
        {sizeLabel && (
          <span style={{ fontSize: 10.5, color: "var(--c-ghost)", flexShrink: 0 }}>
            {sizeLabel}
          </span>
        )}

        {/* Copy button (not for file-type) */}
        {!isFile && (
          <button
            onClick={handleCopy}
            title="Copy content"
            style={{
              display: "flex", alignItems: "center", gap: 3,
              padding: "2px 7px", borderRadius: 5,
              background: "var(--c-srf)", border: "1px solid var(--c-brd)",
              color: "var(--c-dim)", fontSize: 11, cursor: "pointer",
              flexShrink: 0,
            }}
            onMouseEnter={e => { e.currentTarget.style.color = "var(--c-med)"; }}
            onMouseLeave={e => { e.currentTarget.style.color = "var(--c-dim)"; }}
          >
            {copied ? <Check size={10} /> : <Copy size={10} />}
            <span>{copied ? "Copied" : "Copy"}</span>
          </button>
        )}

        {/* Download button */}
        <button
          onClick={handleDownload}
          title="Download"
          style={{
            display: "flex", alignItems: "center", gap: 3,
            padding: "2px 7px", borderRadius: 5,
            background: "var(--c-srf)", border: "1px solid var(--c-brd)",
            color: "var(--c-dim)", fontSize: 11, cursor: "pointer",
            flexShrink: 0,
          }}
          onMouseEnter={e => { e.currentTarget.style.color = "var(--c-med)"; }}
          onMouseLeave={e => { e.currentTarget.style.color = "var(--c-dim)"; }}
        >
          <Download size={10} />
          <span>Save</span>
        </button>
      </div>

      {/* ── Body ── */}
      {/* File type: header only — no inline body */}
      {!isFile && (
        <div>
          {/* Code type: collapsible syntax block */}
          {isCode && (
            <div style={{ position: "relative" }}>
              <div
                style={{
                  maxHeight: expanded ? "none" : 200,
                  overflow: "hidden",
                  transition: "max-height 0.2s ease",
                }}
              >
                <pre
                  style={{
                    margin: 0,
                    padding: "14px 16px",
                    background: "var(--code-bg)",
                    fontSize: 12,
                    lineHeight: 1.7,
                    fontFamily: "var(--font-mono)",
                    color: "rgba(96,165,250,0.85)",
                    overflowX: "auto",
                    whiteSpace: "pre",
                  }}
                >
                  <code style={{ color: "var(--c-high)" }}>{block.content}</code>
                </pre>
              </div>

              {/* Expand / collapse toggle */}
              {block.content.split("\n").length > 8 && (
                <button
                  onClick={() => setExpanded(e => !e)}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 5,
                    width: "100%",
                    padding: "5px 16px",
                    background: "var(--c-srf)",
                    borderTop: "1px solid var(--c-brd)",
                    border: "none",
                    color: "var(--c-dim)",
                    fontSize: 11,
                    cursor: "pointer",
                    justifyContent: "center",
                    letterSpacing: "-0.005em",
                  }}
                  onMouseEnter={e => { e.currentTarget.style.color = "var(--c-med)"; e.currentTarget.style.background = "var(--c-srf2)"; }}
                  onMouseLeave={e => { e.currentTarget.style.color = "var(--c-dim)"; e.currentTarget.style.background = "var(--c-srf)"; }}
                >
                  <ChevronRight
                    size={10}
                    style={{ transform: expanded ? "rotate(270deg)" : "rotate(90deg)", transition: "transform 220ms cubic-bezier(0.32, 0.72, 0, 1)" }}
                  />
                  {expanded ? "Collapse" : `Expand  ·  ${block.content.split("\n").length} lines`}
                </button>
              )}
            </div>
          )}

          {/* Report type: markdown body */}
          {isReport && (
            <div style={{ padding: "12px 16px" }}>
              <MarkdownBody text={block.content} />
            </div>
          )}

          {/* Data type: first 10 lines monospace */}
          {isData && (
            <pre
              style={{
                margin: 0,
                padding: "12px 16px",
                fontSize: 11.5,
                lineHeight: 1.65,
                fontFamily: "var(--font-mono)",
                color: "var(--c-med)",
                background: "var(--code-bg)",
                overflowX: "auto",
                whiteSpace: "pre",
              }}
            >
              {block.content.split("\n").slice(0, 10).join("\n")}
              {block.content.split("\n").length > 10 && (
                <span style={{ color: "var(--c-ghost)", display: "block", marginTop: 4 }}>
                  … {block.content.split("\n").length - 10} more rows
                </span>
              )}
            </pre>
          )}

          {/* Image type: inline preview */}
          {block.artifact_type === "image" && (
            <div style={{ padding: "12px 16px" }}>
              <img
                src={block.content}
                alt={block.name}
                style={{ maxWidth: "100%", borderRadius: 6, display: "block" }}
              />
            </div>
          )}
        </div>
      )}

      {/* Agent attribution footer */}
      {block.agent_name && (
        <div
          style={{
            padding: "5px 12px",
            borderTop: "1px solid var(--c-brd)",
            fontSize: 10.5,
            color: "var(--c-ghost)",
            display: "flex",
            alignItems: "center",
            gap: 4,
          }}
        >
          <span>from</span>
          <span style={{ color: "var(--c-dim)", fontWeight: 500 }}>{block.agent_name}</span>
        </div>
      )}
    </div>
  );
}
