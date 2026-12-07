/**
 * The Side chat pane: ask about the session while its agent keeps working. The session's own
 * agent answers each question once, from what the session has done so far, with no tools;
 * nothing is added to the chat (lib/side-chat.ts).
 *
 * It speaks the chat's language: the composer is the chat's box (same frame, same send
 * button, bottom-aligned with it), the questions are the chat's bubbles. Empty, it offers the
 * questions people ask most, one click each.
 */
import { useContext, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ArrowUp, RotateCcw, Square, MessagesSquare } from "lucide-react";
import { useSideChat, type SideTurn } from "@/lib/side-chat";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { MarkdownBody } from "@/components/chat/message/markdown-body";
import { PaneHeader, PaneSlotContext, PaneBtn } from "./pane-kit";

const EMPTY: SideTurn[] = [];

const SUGGESTIONS = [
  "What is the agent doing right now?",
  "Summarize what has been done so far",
  "Which files has it changed, and why?",
  "What is left to do?",
];

export function SideChatView({ sessionId }: { sessionId: string | null }) {
  const turns = useSideChat(s => (sessionId ? s.bySession[sessionId] ?? EMPTY : EMPTY));
  const ask = useSideChat(s => s.ask);
  const stop = useSideChat(s => s.stop);
  const clear = useSideChat(s => s.clear);
  const working = useChatStore(s => (sessionId ? s.sessions[sessionId]?.isStreaming ?? false : false));
  const msgCount = useChatStore(s => (sessionId ? s.sessions[sessionId]?.messages.length ?? 0 : 0));
  const title = useAppStore(s => (sessionId ? s.sessions.find(x => x.id === sessionId)?.title : undefined));
  const slot = useContext(PaneSlotContext);
  const [draft, setDraft] = useState("");
  const [focused, setFocused] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const asking = turns.some(t => t.state === "asking");

  // Cmd+; asks for the field
  useEffect(() => {
    const focus = () => input.current?.focus();
    window.addEventListener("fleet:focus-side-chat", focus);
    return () => window.removeEventListener("fleet:focus-side-chat", focus);
  }, []);
  // the field grows with what is typed, up to a point
  useLayoutEffect(() => {
    const el = input.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 180)}px`;
    el.style.overflowY = el.scrollHeight > 180 ? "auto" : "hidden";
  }, [draft]);
  // follow the answer as it is written, unless the user scrolled up
  const last = turns[turns.length - 1];
  useEffect(() => {
    const el = list.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [turns.length, last?.answer, last?.state]);

  const send = (text = draft) => {
    if (!sessionId || asking || !text.trim()) return;
    ask(sessionId, text);
    setDraft("");
    stick.current = true;
    input.current?.focus();
  };

  const newChat = turns.length > 0 && sessionId && (
    <button type="button" className="chat-head-btn" title="New side chat" aria-label="New side chat"
      onClick={() => { clear(sessionId); input.current?.focus(); }} onMouseDown={e => e.preventDefault()}>
      <RotateCcw size={15} strokeWidth={1.75} />
    </button>
  );
  const sendState = asking ? "stop" : draft.trim() ? "ready" : "idle";

  return (
    <div className="sc">
      {slot && newChat && createPortal(newChat, slot)}
      {!slot && (
        <PaneHeader title="Side chat" view="side">
          {turns.length > 0 && sessionId && <PaneBtn title="New side chat" onClick={() => clear(sessionId)}><RotateCcw size={14} /></PaneBtn>}
        </PaneHeader>
      )}
      <div ref={list} className="sc-list scroll-subtle"
        onScroll={e => { const el = e.currentTarget; stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40; }}>
        {turns.length === 0 ? (
          <div className="sc-intro">
            <span className="sc-intro__icon"><MessagesSquare size={17} strokeWidth={1.6} /></span>
            <div className="sc-intro__title">Ask on the side</div>
            <div className="sc-intro__text">
              {working ? "The agent keeps working while you ask. " : ""}
              The session’s agent answers from what it has done so far. Nothing here goes into the chat.
            </div>
            <div className="sc-suggest">
              {SUGGESTIONS.map(s => (
                <button key={s} type="button" className="sc-suggest__item" disabled={!sessionId || msgCount === 0}
                  onClick={() => send(s)} onMouseDown={e => e.preventDefault()}>{s}</button>
              ))}
            </div>
          </div>
        ) : (
          <div className="sc-turns">
            {turns.map(t => <SideTurnView key={t.id} turn={t} />)}
          </div>
        )}
      </div>
      <div className="sc-foot">
        <div className={`sc-box${focused ? " is-focus" : ""}`} onClick={() => input.current?.focus()}>
          <textarea
            ref={input}
            className="sc-input"
            rows={1}
            value={draft}
            disabled={!sessionId}
            placeholder={title ? `Ask about “${title}”` : "Ask about this session"}
            onChange={e => setDraft(e.target.value)}
            onFocus={() => setFocused(true)}
            onBlur={() => setFocused(false)}
            onKeyDown={e => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); send(); }
            }}
          />
          <div className="sc-bar">
            <span className="sc-bar__ctx">
              {working && <span className="sc-live" title="The session's agent is working" />}
              <span>{working ? "Agent working" : "Side chat"}</span>
              <span className="sc-bar__sep">·</span>
              <span>no tools, not saved to the chat</span>
            </span>
            <button type="button" className="ci-send" data-state={sendState}
              title={asking ? "Stop" : "Ask"} aria-label={asking ? "Stop" : "Ask"}
              onClick={e => { e.stopPropagation(); if (asking) { if (sessionId) stop(sessionId); } else send(); }}
              onMouseDown={e => e.preventDefault()}>
              {asking ? <Square size={9} fill="currentColor" strokeWidth={0} /> : <ArrowUp size={15} strokeWidth={2.2} />}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

function SideTurnView({ turn: t }: { turn: SideTurn }) {
  return (
    <div className="sc-turn">
      <div className="sc-q">{t.question}</div>
      <div className="sc-a">
        {t.answer ? <MarkdownBody text={t.answer} />
          : t.state === "asking" ? <span className="sc-thinking"><span className="sc-thinking__dot" />Reading the session…</span> : null}
        {t.state === "error" && <div className="sc-err">{t.error}</div>}
        {t.state === "stopped" && <div className="sc-dim">Stopped</div>}
      </div>
    </div>
  );
}
