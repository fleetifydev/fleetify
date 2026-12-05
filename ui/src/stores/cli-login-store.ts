/**
 * CLI agent sign-ins in progress, one per agent and account, shared by every
 * surface that shows one: the provider cards in Settings and onboarding, an
 * account's row, and the in-chat sign-in card. Starting a sign-in that is
 * already running joins it, so two surfaces never run two logins.
 *
 * The agent's own login runs out of sight (`agent_login_default`). This
 * store reads its output for what the user needs — the sign-in URL, a device
 * code, a prompt for a code pasted back from the browser — and asks the
 * backend every few seconds whether the agent is signed in yet
 * (`/api/agents/{id}/auth`), which catches a browser that finished while the
 * CLI still waits. The login process is stopped soon after (agy would
 * otherwise go on to run its prompt) and the scan is refreshed.
 *
 * Sign-ins that don't run a login — a provider key (Hermes), a Gemini key —
 * report their success here too (`markSignedIn`), so whatever waits on an
 * agent's sign-in (a chat turn to resume) hears about every kind.
 *
 * Timers live here, not in components, so a sign-in survives a card being
 * collapsed or remounted.
 */
import { create } from "zustand";
import { providers as providersApi } from "@/lib/providers-api";
import { lastOutputLine, parseLoginOutput } from "@/lib/cli-login-output";
import { useAgentScanStore } from "@/stores/agent-scan-store";

export type LoginPhase = "starting" | "waiting" | "checking" | "success" | "error" | "cancelled";

export interface CliLogin {
  key: string;
  provider: string;
  /** The account signing in; absent = System. */
  accountId?: string;
  phase: LoginPhase;
  /** The sign-in page, in case the agent couldn't open the browser. */
  url: string | null;
  /** A device code to confirm in the browser. */
  code: string | null;
  /** The agent waits for a code pasted back from the browser. */
  asksForCode: boolean;
  codeSent: boolean;
  signedInAs: string | null;
  error: string | null;
}

/** The store key for an agent's sign-in on an account. */
export function loginKey(provider: string, accountId?: string | null): string {
  return `${provider}::${accountId && accountId !== "system" ? accountId : "system"}`;
}

/** A sign-in that hasn't finished yet. */
export function isSigningIn(login: CliLogin | undefined): boolean {
  return !!login && (login.phase === "starting" || login.phase === "waiting" || login.phase === "checking");
}

interface CliLoginState {
  logins: Record<string, CliLogin>;
  /** Start (or join) the agent's sign-in for an account. */
  start: (provider: string, accountId?: string | null) => Promise<void>;
  /** Send a code the browser showed to the waiting login. */
  submitCode: (key: string, code: string) => Promise<void>;
  /** Stop a running sign-in. */
  cancel: (key: string) => void;
  /** Forget a finished sign-in. */
  dismiss: (key: string) => void;
  /** An agent was signed in without a login process (a key was saved). */
  markSignedIn: (provider: string, accountId?: string | null) => void;
}

const OUTPUT_POLL_MS = 400;
const STATUS_POLL_MS = 2500;
/** A sign-in left waiting (the user walked away) is stopped after this. */
const LIFETIME_MS = 15 * 60 * 1000;
/** How long a success stays shown before the entry is dropped. */
const SUCCESS_LINGER_MS = 6000;
/** After a sign-in shows up, how long its login may finish on its own
 *  (writing its config) before it is stopped. */
const EXIT_GRACE_MS = 3000;
/** Output reads in a row that find the process gone before it counts as
 *  ended (its exit is normally reported first). */
const GONE_READS = 5;

interface Runtime {
  ptyId?: string;
  intervals: ReturnType<typeof setInterval>[];
  timeouts: ReturnType<typeof setTimeout>[];
  unsubExit?: () => void;
  exited: boolean;
  /** Settled: succeeded, failed or cancelled. */
  settled: boolean;
  /** `finish` is checking how the process ended. */
  finishing: boolean;
  goneReads: number;
  lastOutput: string;
  /** Whether the agent counted as signed in before this login began (null
   *  until known). If it did, the status poll proves nothing — a stale or
   *  revoked login can still look signed in — and only a clean exit does. */
  wasSignedIn: boolean | null;
}
const runtimes = new Map<string, Runtime>();

function clearTimers(rt: Runtime): void {
  for (const t of rt.intervals) clearInterval(t);
  for (const t of rt.timeouts) clearTimeout(t);
  rt.intervals = [];
  rt.timeouts = [];
}

/** Stop following a login; kill its process unless it already ended. */
function release(rt: Runtime, kill: boolean): void {
  clearTimers(rt);
  rt.unsubExit?.();
  rt.unsubExit = undefined;
  if (kill && rt.ptyId && !rt.exited) void window.electronAPI?.ptyKill(rt.ptyId);
}

const blankLogin = (key: string, provider: string, accountId?: string): CliLogin => ({
  key,
  provider,
  accountId,
  phase: "starting",
  url: null,
  code: null,
  asksForCode: false,
  codeSent: false,
  signedInAs: null,
  error: null,
});

export const useCliLoginStore = create<CliLoginState>((set, get) => {
  const patch = (key: string, p: Partial<CliLogin>) =>
    set((s) => (s.logins[key] ? { logins: { ...s.logins, [key]: { ...s.logins[key]!, ...p } } } : s));

  const lingerThenDismiss = (key: string) => {
    setTimeout(() => {
      if (get().logins[key]?.phase === "success") get().dismiss(key);
    }, SUCCESS_LINGER_MS);
  };

  const succeed = (key: string, rt: Runtime) => {
    if (rt.settled) return;
    rt.settled = true;
    clearTimers(rt);
    patch(key, { phase: "success", error: null });
    void useAgentScanStore.getState().refresh(true);
    lingerThenDismiss(key);
    // Let the login finish on its own first (it may still be writing its
    // config); agy, signed in, would go on to run its prompt — stop it.
    if (!rt.exited) setTimeout(() => release(rt, true), EXIT_GRACE_MS);
    else release(rt, false);
  };

  const fail = (key: string, rt: Runtime, error: string) => {
    if (rt.settled) return;
    rt.settled = true;
    release(rt, true);
    patch(key, { phase: "error", error });
  };

  /** Apply what the login printed (the whole output so far). */
  const readOutput = (key: string, rt: Runtime, data: string) => {
    if (!data || data === rt.lastOutput) return;
    rt.lastOutput = data;
    const o = parseLoginOutput(data);
    patch(key, { url: o.url, code: o.code, asksForCode: o.asksForCode, signedInAs: o.signedInAs });
  };

  /** The login process ended (or vanished): did it sign the agent in? */
  const finish = async (key: string, rt: Runtime, exitCode: number | null) => {
    if (rt.settled || rt.finishing) return;
    rt.finishing = true;
    rt.exited = true;
    release(rt, false);
    patch(key, { phase: "checking" });
    // Its last lines say why, if it failed.
    if (rt.ptyId) {
      const last = await window.electronAPI?.ptyBuffer?.(rt.ptyId).catch(() => null);
      if (last?.data) readOutput(key, rt, last.data);
      if (exitCode === null && typeof last?.exitCode === "number") exitCode = last.exitCode;
    }
    const login = get().logins[key];
    const status = login ? await providersApi.agentAuthStatus(login.provider, login.accountId) : null;
    if (rt.settled) return;
    // Signed in now, and either the login says it worked or the agent
    // wasn't signed in before it.
    if (status?.authenticated && (exitCode === 0 || rt.wasSignedIn === false)) {
      succeed(key, rt);
      return;
    }
    const said = lastOutputLine(rt.lastOutput);
    fail(
      key,
      rt,
      exitCode === 0
        ? "The sign-in finished, but the agent still isn't signed in."
        : said
          ? `The sign-in stopped: ${said}`
          : exitCode === null
            ? "The sign-in stopped."
            : `The sign-in exited with code ${exitCode}.`,
    );
  };

  return {
    logins: {},

    start: async (provider, accountId) => {
      const key = loginKey(provider, accountId);
      if (isSigningIn(get().logins[key])) return;
      const prev = runtimes.get(key);
      if (prev) {
        prev.settled = true;
        release(prev, true);
      }
      const account = accountId && accountId !== "system" ? accountId : undefined;
      const rt: Runtime = {
        intervals: [],
        timeouts: [],
        exited: false,
        settled: false,
        finishing: false,
        goneReads: 0,
        lastOutput: "",
        wasSignedIn: null,
      };
      runtimes.set(key, rt);
      set((s) => ({ logins: { ...s.logins, [key]: blankLogin(key, provider, account) } }));

      // Where the agent stands before the login: read alongside starting it.
      void providersApi.agentAuthStatus(provider, account).then((s) => {
        rt.wasSignedIn = !!s?.authenticated;
      });
      const res = await providersApi.startAgentLogin(provider, account ?? null);
      if (runtimes.get(key) !== rt || rt.settled) {
        // Cancelled (or restarted) while it was starting.
        if (res.ok && res.pty_id) void window.electronAPI?.ptyKill(res.pty_id);
        return;
      }
      if (!res.ok || !res.pty_id) {
        fail(key, rt, (!res.ok && res.error) || "The sign-in couldn't start.");
        return;
      }
      const ptyId = res.pty_id;
      rt.ptyId = ptyId;
      patch(key, { phase: "waiting" });
      const api = window.electronAPI;
      if (!api) {
        fail(key, rt, "Signing in needs the desktop app.");
        return;
      }

      rt.unsubExit = api.onPtyExit(ptyId, ({ exitCode }) => {
        rt.exited = true;
        void finish(key, rt, exitCode);
      });
      // The output: read the whole buffer each time (the URL is printed
      // before any listener could register; the buffer has it all).
      rt.intervals.push(
        setInterval(() => {
          void (async () => {
            const r = await api.ptyBuffer?.(ptyId).catch(() => null);
            if (!r || rt.settled || rt.finishing) return;
            readOutput(key, rt, r.data);
            if (r.exited) {
              // It ended and its exit event never came.
              void finish(key, rt, typeof r.exitCode === "number" ? r.exitCode : null);
            } else if (!r.ok) {
              rt.goneReads += 1;
              if (rt.goneReads >= GONE_READS) void finish(key, rt, null);
            } else {
              rt.goneReads = 0;
            }
          })();
        }, OUTPUT_POLL_MS),
      );
      // The agent itself: signed in yet? Only telling when it wasn't
      // signed in before.
      rt.intervals.push(
        setInterval(() => {
          if (rt.wasSignedIn !== false || rt.settled || rt.finishing) return;
          void (async () => {
            const status = await providersApi.agentAuthStatus(provider, account);
            if (status?.authenticated && !rt.settled && !rt.finishing) succeed(key, rt);
          })();
        }, STATUS_POLL_MS),
      );
      rt.timeouts.push(
        setTimeout(() => fail(key, rt, "The sign-in timed out. Try again when you're ready."), LIFETIME_MS),
      );
    },

    submitCode: async (key, code) => {
      const rt = runtimes.get(key);
      const text = code.trim();
      if (!rt?.ptyId || !text) return;
      const res = await providersApi.submitLoginInput(rt.ptyId, text);
      if (res.ok) patch(key, { codeSent: true, error: null });
      else patch(key, { error: res.error || "Couldn't send the code." });
    },

    cancel: (key) => {
      const rt = runtimes.get(key);
      if (rt) {
        rt.settled = true;
        release(rt, true);
      }
      patch(key, { phase: "cancelled" });
    },

    dismiss: (key) => {
      const rt = runtimes.get(key);
      if (rt && !rt.settled) {
        rt.settled = true;
        release(rt, true);
      }
      runtimes.delete(key);
      set((s) => {
        if (!s.logins[key]) return s;
        const next = { ...s.logins };
        delete next[key];
        return { logins: next };
      });
    },

    markSignedIn: (provider, accountId) => {
      const key = loginKey(provider, accountId);
      const prev = runtimes.get(key);
      if (prev && !prev.settled) {
        prev.settled = true;
        release(prev, true);
      }
      runtimes.delete(key);
      const account = accountId && accountId !== "system" ? accountId : undefined;
      set((s) => ({
        logins: { ...s.logins, [key]: { ...blankLogin(key, provider, account), phase: "success" } },
      }));
      void useAgentScanStore.getState().refresh(true);
      lingerThenDismiss(key);
    },
  };
});

/** Test seam: forget every sign-in and stop their timers. */
export function resetCliLoginStoreForTests(): void {
  for (const rt of runtimes.values()) {
    rt.settled = true;
    release(rt, false);
  }
  runtimes.clear();
  useCliLoginStore.setState({ logins: {} });
}
