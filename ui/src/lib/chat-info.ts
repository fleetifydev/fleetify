/**
 * What a chat's composer knows that the session's details panel shows too:
 * how full the model's context is. The composer reports it as it computes
 * it (chat-input.tsx); the panel reads it (session-details.tsx).
 */
import { create } from "zustand";

export interface ContextReading { percent: number; used?: number; max?: number }
export interface UsageReading { inputTotal: number; outputTotal: number; cacheReadTotal: number; cacheWriteTotal: number; turns: number; costUsd?: number }

export const useChatInfo = create<{
  context: Record<string, ContextReading>;
  setContext: (sessionId: string, r: ContextReading) => void;
  usage: Record<string, UsageReading>;
  setUsage: (sessionId: string, u: UsageReading) => void;
}>((set) => ({
  context: {},
  usage: {},
  setUsage: (sessionId, u) => set((st) => {
    const prev = st.usage[sessionId];
    if (prev && prev.turns === u.turns && prev.inputTotal === u.inputTotal && prev.outputTotal === u.outputTotal
      && prev.cacheReadTotal === u.cacheReadTotal && prev.cacheWriteTotal === u.cacheWriteTotal && prev.costUsd === u.costUsd) return st;
    return { usage: { ...st.usage, [sessionId]: u } };
  }),
  setContext: (sessionId, r) => set((st) => {
    const prev = st.context[sessionId];
    if (prev && prev.percent === r.percent && prev.used === r.used && prev.max === r.max) return st;
    return { context: { ...st.context, [sessionId]: r } };
  }),
}));
