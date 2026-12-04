/**
 * Fleet's question card on a provider with no question tool of its own.
 * Fleet ends its message with a block (backend `services/staff_prompt.rs`):
 *
 *   [[ASK]]
 *   {"questions":[{"question":"…","header":"…","options":[{"label":"…"}]}]}
 *   [[/ASK]]
 *
 * The composer shows it as the question card while it is Fleet's latest
 * message, and the user's answer goes back as their next message. The block
 * itself never reaches the bubble (`message-content.tsx`).
 */
import type { AskQuestion, AskQuestionItem, AskQuestionOption } from "@/stores/chat-store";
import type { ChatMessage } from "@/types/chat";

const ASK_BLOCK_RE = /\[\[ASK\]\]([\s\S]*?)\[\[\/ASK\]\]/i;

/** The id of a card Fleet asked for with a block. */
const ID_PREFIX = "fleet-ask:";

export const isFleetAsk = (id: string) => id.startsWith(ID_PREFIX);

function textOf(m: ChatMessage): string {
  return m.content
    .map((b) => (b.type === "text" ? (b as { text?: string }).text ?? "" : ""))
    .join("\n");
}

/** The card `messages`' latest one asks for: Fleet's last message, when it
 *  holds an `[[ASK]]` block that parses. Null otherwise, and once the user
 *  has written after it. */
export function fleetAskOf(messages: ChatMessage[]): AskQuestion | null {
  let last: ChatMessage | undefined;
  for (let i = messages.length - 1; i >= 0 && !last; i--) {
    if (messages[i]?.role !== "system") last = messages[i];
  }
  if (!last || last.role !== "assistant") return null;
  const block = ASK_BLOCK_RE.exec(textOf(last));
  if (!block) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse((block[1] ?? "").trim());
  } catch {
    return null;
  }
  const raw = (parsed as { questions?: unknown } | null)?.questions;
  if (!Array.isArray(raw)) return null;
  const questions: AskQuestionItem[] = raw
    .flatMap((q): AskQuestionItem[] => {
      if (!q || typeof q !== "object") return [];
      const o = q as Record<string, unknown>;
      if (typeof o.question !== "string" || !o.question.trim()) return [];
      const options: AskQuestionOption[] = Array.isArray(o.options)
        ? o.options.flatMap((x): AskQuestionOption[] => {
            const opt = x as Record<string, unknown> | null;
            if (!opt || typeof opt.label !== "string" || !opt.label.trim()) return [];
            return [{
              label: opt.label,
              description: typeof opt.description === "string" ? opt.description : undefined,
            }];
          })
        : [];
      return [{
        question: o.question,
        header: typeof o.header === "string" ? o.header : undefined,
        multiSelect: o.multiSelect === true,
        options,
      }];
    })
    .slice(0, 4);
  if (questions.length === 0) return null;
  return { id: `${ID_PREFIX}${last.id}`, questions };
}

/** The user's answers to Fleet's card, as the message that answers it: the
 *  answer alone for one question, else one line per question. */
export function fleetAnswerText(
  answers: { header?: string; question: string; selected: string[] }[],
): string {
  const [only, ...rest] = answers;
  if (only && rest.length === 0) return only.selected.join(", ");
  return answers
    .map((a) => `${a.header || a.question}: ${a.selected.length ? a.selected.join(", ") : "—"}`)
    .join("\n");
}
