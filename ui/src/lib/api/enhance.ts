/** Prompt enhancement over HTTP: rewrite a draft prompt before it is sent. */
import { API_BASE, apiFetch } from "./client";

/** Result of /api/prompt/enhance.
 *
 *  - `enhanced` is what the chat input should hold after the click.
 *    On no_op = true it equals the original prompt, so the caller can
 *    safely replace the textarea value either way.
 *  - `no_op` signals "we didn't change anything" — frontend shows a
 *    quiet "looks good as is" toast instead of pretending it edited.
 *  - `rationale` (optional) is a one-line "why" for the change OR
 *    the no-op reason ("timeout", "already specific", etc.). Useful
 *    for diagnostics; not surfaced to the user by default. */
export interface PromptEnhanceResult {
  enhanced: string;
  no_op?: boolean;
  rationale?: string | null;
}

export async function enhancePrompt(
  prompt: string,
  opts?: {
    /** Owning session — lets the backend attribute the Haiku meta-cost
     *  to the right session's budget. Omitted ⇒ unattributed. */
    sessionId?: string | null;
    projectPath?: string;
    /** Active tool/provider — server uses it to pick the matching
     *  small-tier model (claude→haiku, openai/codex→gpt-5-mini,
     *  gemini→gemini-flash). Unspecified means Claude default. */
    tool?: string | null;
    /** Optional explicit small-tier model override; rarely needed. */
    model?: string | null;
  },
): Promise<PromptEnhanceResult> {
  const res = await apiFetch(`${API_BASE}/prompt/enhance`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      session_id: opts?.sessionId ?? "",
      prompt,
      project_path: opts?.projectPath ?? null,
      tool: opts?.tool ?? null,
      model: opts?.model ?? null,
    }),
  });
  if (!res.ok) {
    // Fail-soft on the client too — the caller will fall back to
    // the original prompt rather than block the user's send flow.
    throw new Error(`Enhance failed: ${res.status}`);
  }
  return res.json();
}
