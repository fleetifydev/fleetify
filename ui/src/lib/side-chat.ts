/**
 * Side chat: questions asked about a session beside its chat, answered once each by the
 * session's own agent from what the session has done so far (`POST
 * /api/sessions/{id}/side-question`). The agent's turn goes on undisturbed and nothing is
 * added to the session. A side chat lives for as long as the app runs, one per session.
 */
import { create } from "zustand";
import { API_BASE, apiFetch } from "@/lib/api/client";

export interface SideTurn {
  id: string;
  question: string;
  answer: string;
  state: "asking" | "done" | "error" | "stopped";
  error?: string;
}

interface SideChatState {
  bySession: Record<string, SideTurn[]>;
  ask: (sessionId: string, question: string) => void;
  stop: (sessionId: string) => void;
  clear: (sessionId: string) => void;
}

/* The answer being read, per session, so it can be stopped. */
const inFlight = new Map<string, AbortController>();

const patchTurn = (sid: string, id: string, p: Partial<SideTurn> | ((t: SideTurn) => Partial<SideTurn>)) =>
  useSideChat.setState(s => ({
    bySession: {
      ...s.bySession,
      [sid]: (s.bySession[sid] ?? []).map(t => (t.id === id ? { ...t, ...(typeof p === "function" ? p(t) : p) } : t)),
    },
  }));

export const useSideChat = create<SideChatState>((set, get) => ({
  bySession: {},
  ask: (sid, question) => {
    const q = question.trim();
    if (!q || inFlight.has(sid)) return;
    const earlier = (get().bySession[sid] ?? [])
      .filter(t => t.state === "done" && t.answer)
      .map(t => ({ question: t.question, answer: t.answer }));
    const id = crypto.randomUUID();
    set(s => ({ bySession: { ...s.bySession, [sid]: [...(s.bySession[sid] ?? []), { id, question: q, answer: "", state: "asking" }] } }));
    const ctl = new AbortController();
    inFlight.set(sid, ctl);
    void (async () => {
      try {
        const res = await apiFetch(`${API_BASE}/sessions/${encodeURIComponent(sid)}/side-question`, {
          method: "POST",
          headers: { "Content-Type": "application/json", Accept: "text/event-stream" },
          body: JSON.stringify({ question: q, earlier }),
          signal: ctl.signal,
        });
        if (!res.ok || !res.body) {
          const text = await res.text().catch(() => "");
          patchTurn(sid, id, { state: "error", error: text.trim() || `The question could not be asked (${res.status}).` });
          return;
        }
        let ended = false;
        await readSse(res.body, (event, data) => {
          if (event === "delta" && typeof data.text === "string") {
            patchTurn(sid, id, t => ({ answer: t.answer + data.text }));
          } else if (event === "done") {
            ended = true;
            patchTurn(sid, id, { state: "done" });
          } else if (event === "error") {
            ended = true;
            patchTurn(sid, id, { state: "error", error: String(data.error || "The agent could not answer.") });
          }
        });
        if (!ended) patchTurn(sid, id, t => (t.state === "asking" ? { state: t.answer ? "done" : "error", error: t.answer ? undefined : "The answer was cut off." } : {}));
      } catch (e) {
        if (ctl.signal.aborted) patchTurn(sid, id, { state: "stopped" });
        else patchTurn(sid, id, { state: "error", error: e instanceof Error ? e.message : String(e) });
      } finally {
        if (inFlight.get(sid) === ctl) inFlight.delete(sid);
      }
    })();
  },
  stop: (sid) => { inFlight.get(sid)?.abort(); },
  clear: (sid) => {
    inFlight.get(sid)?.abort();
    set(s => { const next = { ...s.bySession }; delete next[sid]; return { bySession: next }; });
  },
}));

/** Read a server-sent event stream, calling `on` with each event's name and JSON data. */
async function readSse(body: ReadableStream<Uint8Array>, on: (event: string, data: Record<string, unknown>) => void): Promise<void> {
  const reader = body.getReader();
  const dec = new TextDecoder();
  let buf = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buf += dec.decode(value, { stream: true }).replace(/\r\n/g, "\n");
    let cut: number;
    while ((cut = buf.indexOf("\n\n")) >= 0) {
      const chunk = buf.slice(0, cut);
      buf = buf.slice(cut + 2);
      let event = "message";
      const data: string[] = [];
      for (const line of chunk.split("\n")) {
        if (line.startsWith("event:")) event = line.slice(6).trim();
        else if (line.startsWith("data:")) data.push(line.slice(5).replace(/^ /, ""));
      }
      if (!data.length) continue;
      try { on(event, JSON.parse(data.join("\n"))); } catch { /* a ping, or not JSON */ }
    }
  }
}
