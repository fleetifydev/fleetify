/**
 * How each permission mode shows: an icon (red for the modes that run
 * without asking) and one word for the composer; menus keep the full names.
 */
import { ShieldCheck, ShieldAlert, PencilLine, ListChecks, Zap, type LucideIcon } from "lucide-react";
import { isLoudMode } from "@/lib/capabilities";

/* ── How each permission mode looks ──
   An icon per mode, in the text colour; only the modes that run without
   asking (Bypass and co.) tint the icon red. */
export type ModeTone = "neutral" | "violet" | "teal" | "amber" | "red";
export function modeLook(id: string): { tone: ModeTone; Icon: LucideIcon } {
  if (isLoudMode(id)) return { tone: "red", Icon: ShieldAlert };
  if (id === "acceptEdits" || id === "build") return { tone: "violet", Icon: PencilLine };
  if (id === "plan") return { tone: "teal", Icon: ListChecks };
  if (id === "auto") return { tone: "amber", Icon: Zap };
  return { tone: "neutral", Icon: ShieldCheck };
}

/** The one word a mode shows as in the bar; the menu keeps the full names. */
export const MODE_WORD: Record<string, string> = {
  default: "Ask", acceptEdits: "Edits", plan: "Plan", auto: "Auto", bypassPermissions: "Bypass",
  untrusted: "Ask", "on-request": "On request", never: "Never ask", build: "Build",
};
