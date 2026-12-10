/**
 * Picks the expanded body for a tool call from its name, input and output.
 */
import React from "react";
import { useAppStore } from "@/stores/app-store";
import { useChatSessionId } from "../pane-session-context";
import { BashView, DiffView, imageOfOutput, ReadFilePreview, ReadOutputView } from "./tool-views";
import { prettyFilePath, shortenFleetPath, stripShellWrapper } from "./tool-format";

/** A tool card's file path, which opens the file in the File pane. The file
 *  is the card's chat's session's (a split pane's own, which a click here
 *  doesn't focus), so a session on a server opens it there. */
function OpenFilePath({ fullPath, sessionId, children }: {
  fullPath: string;
  /** The session whose chat shows the call, when the caller names it;
   *  else the chat's own ([`useChatSessionId`]). */
  sessionId?: string | null;
  children: React.ReactNode;
}) {
  const chatSid = useChatSessionId();
  const sid = sessionId !== undefined ? sessionId : chatSid;
  return (
    <span
      onClick={(e) => { e.stopPropagation(); useAppStore.getState().openFile(fullPath, sid); }}
      style={{ fontSize: 12, fontFamily: "var(--font-mono)", cursor: "pointer" }}
      title={`Open ${fullPath} in the editor`}
      onMouseEnter={(e) => { (e.currentTarget as HTMLElement).style.textDecoration = "underline"; }}
      onMouseLeave={(e) => { (e.currentTarget as HTMLElement).style.textDecoration = "none"; }}
    >
      {children}
    </span>
  );
}

export function renderToolDetail(
  toolName: string,
  input: Record<string, unknown>,
  output?: string,
  isError?: boolean,
  done?: boolean,
  /** The session whose chat shows the call: a path opens only for one that
   *  has files. */
  sessionId?: string | null,
) {
  // isError is surfaced via the row's "failed" badge; the body stays neutral,
  // except that a failed read gets no preview of the file.

  // Bash: Claude-Desktop-style card — "Bash" header, `$ <command>`
  // and optional `<stdout>` below a hairline. Shell wrapper is
  // stripped so the user sees the real command, not the
  // /bin/zsh -lc 'CMD' boilerplate.
  if (toolName === "Bash" && "command" in input) {
    // While a command is mid-stream, the tool_result block hasn't been
    // pushed yet — but Codex's `command/exec/outputDelta` feeds live
    // stdout/stderr into the active tool's input as `_output`. Fall
    // through to that buffer when `output` is still empty so the user
    // watches the shell output tick in line-by-line instead of staring
    // at a bare `$ command` until the tool ends.
    const liveOut = (output ?? "").trim() ||
      (typeof input._output === "string" ? input._output.trim() : "");
    return (
      <BashView
        command={shortenFleetPath(stripShellWrapper(String(input.command)))}
        output={shortenFleetPath(liveOut)}
        isError={isError}
      />
    );
  }
  // Edit / Write: file header + unified-style diff. Old lines render
  // with a red gutter + red-tinted background; new lines green +
  // green-tinted. File path sits at the top with +N / −N counts so
  // the user can scan diff weight without expanding every card.
  if ((toolName === "Edit" || toolName === "Write" || toolName === "MultiEdit") && "file_path" in input) {
    return (
      <DiffView
        fpath={String(input.file_path)}
        oldText={String(input.old_string ?? "")}
        newText={String(input.new_string ?? input.content ?? "")}
      />
    );
  }
  // Lightweight fallbacks for non-code tools (Read, Grep, Agent, etc).
  // These detail bodies need their own padding because the outer
  // container is now edge-to-edge for the Bash / Edit headers above.
  const padBox = (children: React.ReactNode) => (
    <div style={{ padding: "10px 12px" }}>{children}</div>
  );
  // Shared output panel — appended below the input summary so Read /
  // Grep / Glob / MCP tools surface stdout the same way Bash does.
  // Without this the user expanded a tool row and saw only the query;
  // the actual result was invisible even though the bridge captured it.
  // a picture the agent read (a screenshot, say) comes back as base64 JSON: it is shown as the picture, never as text
  const picture = imageOfOutput(output);
  const outputBlock = picture ? "" : shortenFleetPath((output ?? "").trim());
  const outputPanel = outputBlock ? (
    <pre style={{
      margin: "0",
      padding: "8px 12px",
      borderTop: "1px solid var(--sidebar-border)",
      fontFamily: "var(--font-mono)", fontSize: 11.5,
      color: "var(--c-med)",
      whiteSpace: "pre-wrap", wordBreak: "break-word",
      maxHeight: 280, overflowY: "auto",
    }}>{outputBlock.slice(0, 4000)}</pre>
  ) : null;
  const withOutput = (head: React.ReactNode) => (
    <>{head}{outputPanel}</>
  );
  if ("file_path" in input) {
    const pp = prettyFilePath(String(input.file_path));
    const fullPath = String(input.file_path);
    const pathHead = padBox(
      <OpenFilePath fullPath={fullPath} sessionId={sessionId}>
        <span style={{ color: "var(--c-dim)" }}>{pp.dir}</span>
        <span style={{ color: "var(--c-high)", fontWeight: 500 }}>{pp.name}</span>
      </OpenFilePath>,
    );
    // When the agent captured the read output, show it. Read/View output is
    // file content — render it IDE-style (line-number gutter + Shiki colours)
    // instead of the flat mono panel. Other file tools keep the plain panel.
    if (picture) {
      return <>{pathHead}<div style={{ borderTop: "1px solid var(--sidebar-border)", padding: "8px 12px" }}>
        <img src={picture} alt={pp.name} loading="lazy" decoding="async" style={{ display: "block", maxWidth: "100%", maxHeight: 320, borderRadius: 6, objectFit: "contain" }} />
      </div></>;
    }
    if (outputBlock) {
      if (toolName === "Read" || toolName === "View" || toolName === "NotebookRead") {
        return <>{pathHead}<ReadOutputView output={outputBlock} filePath={fullPath} /></>;
      }
      return withOutput(pathHead);
    }
    // The agent's read succeeded but its output carried no file body: the
    // app reads the file itself, for a preview.
    if ((toolName === "Read" || toolName === "View") && done && !isError) {
      return (
        <>
          {pathHead}
          <ReadFilePreview filePath={String(input.file_path)} />
        </>
      );
    }
    return pathHead;
  }
  if ("pattern" in input) {
    return withOutput(padBox(
      <div style={{ fontSize: 11.5, fontFamily: "var(--font-mono)" }}>
        <span style={{ color: "rgba(251,146,60,0.8)" }}>{String(input.pattern)}</span>
        {input.path != null && <span style={{ color: "var(--c-dim)" }}> in {shortenFleetPath(String(input.path))}</span>}
      </div>
    ));
  }
  if ("description" in input || "prompt" in input) {
    return withOutput(padBox(
      <div style={{ fontSize: 12, color: "var(--c-med)", lineHeight: 1.5 }}>
        {String(input.description ?? input.prompt ?? "").slice(0, 240)}
      </div>
    ));
  }
  // Strip Fleet-internal bookkeeping keys (_kind / _title) and empty
  // discriminator-only shapes like `action: {type: "other"}` before
  // falling back to the JSON dump. Without this, a webSearch with no
  // query renders as a verbose JSON brick exposing internal fields —
  // exactly the noisy thing the user flagged.
  const INTERNAL_KEYS = new Set(["_kind", "_title"]);
  const cleaned: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(input)) {
    if (INTERNAL_KEYS.has(k)) continue;
    if (v == null) continue;
    if (typeof v === "string" && v.trim() === "") continue;
    // Discriminator-only sub-object (e.g. {type: "other"}) — drop it.
    if (
      typeof v === "object" && !Array.isArray(v)
      && Object.keys(v as object).length === 1
      && "type" in (v as object)
    ) continue;
    cleaned[k] = v;
  }
  if (Object.keys(cleaned).length === 0) {
    // Nothing useful to show — render a minimal dim hint instead of
    // an empty bracket pair or the discarded JSON.
    return withOutput(padBox(
      <span style={{ fontSize: 11.5, color: "var(--c-dim)", fontStyle: "italic" }}>
        no further details
      </span>
    ));
  }
  return withOutput(padBox(
    <pre style={{ fontFamily: "var(--font-mono)", fontSize: 11, color: "var(--c-dim)", margin: 0, maxHeight: 140, overflowY: "auto" }}>
      {JSON.stringify(cleaned, null, 2)}
    </pre>
  ));
}
