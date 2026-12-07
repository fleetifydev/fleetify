/**
 * XtermShell — a single live shell rendered with @xterm/xterm and
 * driven through the Electron main-process node-pty bridge.
 *
 * Strict-mode safe: effects mount → clean up → mount again. Each run
 * builds a fresh Terminal + PTY and the cleanup tears both down. The
 * `disposed` flag inside the async PTY spawn handles the race where
 * a strict-mode cleanup arrives BEFORE ptySpawn resolves — when that
 * happens the freshly-spawned PTY is killed immediately.
 */
import { useEffect, useRef } from "react";

import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import "@xterm/xterm/css/xterm.css";
import { openLink } from "@/lib/links";
import { getPlatform } from "@/lib/utils";
import { feedPtyChunk } from "@/stores/dev-server-store";

/** The terminal's colours, on the panel's own surface (--card), in the app's theme: calm IDE tones with a blue cursor, as Claude's terminal. */
function termTheme() {
  const root = document.documentElement;
  const bg = getComputedStyle(root).getPropertyValue("--card").trim() || (root.classList.contains("dark") ? "#0c0c0c" : "#f7f7f8");
  if (!root.classList.contains("dark")) {
    return {
      background: bg, foreground: "#1f2328", cursor: "#1f6feb", cursorAccent: "#ffffff", selectionBackground: "rgba(31,111,235,0.18)",
      black: "#24292f", red: "#cf222e", green: "#1a7f37", yellow: "#9a6700", blue: "#0969da", magenta: "#8250df", cyan: "#1b7c83", white: "#6e7781",
      brightBlack: "#57606a", brightRed: "#a40e26", brightGreen: "#116329", brightYellow: "#7d4e00", brightBlue: "#218bff", brightMagenta: "#a475f9", brightCyan: "#3192aa", brightWhite: "#8c959f",
    };
  }
  return {
    background: bg, foreground: "#e4e4e4", cursor: "#4f8ff7", cursorAccent: "#ffffff", selectionBackground: "rgba(90,150,255,0.28)",
    black: "#2e2e2e", red: "#f47c7c", green: "#8fcf62", yellow: "#e6c06a", blue: "#5ea2ff", magenta: "#c49bff", cyan: "#5ccfe0", white: "#d4d4d4",
    brightBlack: "#6b6b6b", brightRed: "#ff9a9a", brightGreen: "#a9e07f", brightYellow: "#f2d48a", brightBlue: "#86baff", brightMagenta: "#d6b8ff", brightCyan: "#86e1ee", brightWhite: "#ffffff",
  };
}

/** Whether `el` shows. A shell out of sight (another tab or shell in front, under `display: none`) measures
 *  nothing, and a fit there sizes it, and its PTY, to a few cells from its unrendered `100%`. */
function shows(el: HTMLElement | null): boolean {
  return !!el && el.clientWidth > 0 && el.clientHeight > 0;
}

/** What the pane around a shell can ask of it (its menu's actions). */
export interface XtermApi {
  clear: () => void;
  selectAll: () => void;
  /** the whole scrollback as text */
  text: () => string;
  focus: () => void;
}

interface Props {
  cwd?: string;
  shell?: string;
  /** the font size, live (the pane's "Font size" setting) */
  fontSize?: number;
  apiRef?: React.MutableRefObject<XtermApi | null>;
  /** the shell's process ended */
  onExit?: () => void;
  /** a shell process started: the first, or a new one when `cwd` changed */
  onSpawn?: () => void;
}

export function XtermShell({ cwd, shell, fontSize = 13, apiRef, onExit, onSpawn }: Props) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const fontRef = useRef(fontSize);
  fontRef.current = fontSize;
  const onExitRef = useRef(onExit);
  onExitRef.current = onExit;
  const onSpawnRef = useRef(onSpawn);
  useEffect(() => { onSpawnRef.current = onSpawn; });
  const barRef = useRef<HTMLDivElement | null>(null);
  const thumbRef = useRef<HTMLDivElement | null>(null);
  const scrollToRef = useRef<((ratio: number) => void) | null>(null);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    // ── 1. Build the xterm instance ──
    // SF Mono at 13 with room between rows, as Claude's and Terminal.app's
    // read; a blue block cursor that turns to an outline when unfocused.
    const term = new Terminal({
      fontFamily: '"SF Mono", "SFMono-Regular", ui-monospace, "Menlo", "Monaco", "Consolas", monospace',
      fontSize: fontRef.current,
      fontWeight: "400",
      fontWeightBold: "600",
      lineHeight: 1.32,
      letterSpacing: 0,
      cursorBlink: true,
      cursorStyle: "block",
      cursorInactiveStyle: "outline",
      scrollback: 10000,
      allowProposedApi: true,
      macOptionIsMeta: true,
      macOptionClickForcesSelection: true,
      drawBoldTextInBrightColors: false,
      minimumContrastRatio: 1,
      theme: termTheme(),
    });
    termRef.current = term;

    const fitAddon = new FitAddon();
    fitRef.current = fitAddon;
    term.loadAddon(fitAddon);
    // ⌘K clears, as in Terminal.app; elsewhere Ctrl+Shift+K (the label: terminal-view.tsx): the Windows and Super
    // keys are the system's, and Ctrl+K is the shell's own (kill to the end of the line)
    const mac = getPlatform() === "mac";
    term.attachCustomKeyEventHandler(e => {
      const chord = mac ? e.metaKey && !e.shiftKey : e.ctrlKey && e.shiftKey && !e.metaKey;
      if (e.type === "keydown" && chord && !e.altKey && (e.key === "k" || e.key === "K")) { term.clear(); return false; }
      return true;
    });
    if (apiRef) {
      apiRef.current = {
        clear: () => term.clear(),
        selectAll: () => term.selectAll(),
        focus: () => term.focus(),
        text: () => {
          const buf = term.buffer.active;
          const out: string[] = [];
          for (let i = 0; i < buf.length; i++) out.push(buf.getLine(i)?.translateToString(true) ?? "");
          while (out.length && !out[out.length - 1]) out.pop();
          return out.join("\n");
        },
      };
    }
    // The addon's own handler opens a link with window.open, which the
    // webview refuses: links go to the system browser instead.
    term.loadAddon(new WebLinksAddon((_event, uri) => openLink(uri)));

    term.open(container);

    // ── The scrollbar: a thin overlay that shows while scrolling or under the pointer (the native one is hidden) ──
    let fade: number | null = null;
    const syncBar = () => {
      const track = barRef.current, thumb = thumbRef.current;
      if (!track || !thumb) return;
      const buf = term.buffer.active;
      const total = buf.length, rows = term.rows, max = total - rows;
      if (max <= 0) { track.classList.remove("is-scrollable"); return; }
      track.classList.add("is-scrollable");
      const H = track.clientHeight;
      const th = Math.max(28, Math.round((H * rows) / total));
      thumb.style.height = `${th}px`;
      thumb.style.transform = `translateY(${Math.round((buf.viewportY / max) * (H - th))}px)`;
    };
    const flash = () => {
      const track = barRef.current;
      if (!track) return;
      track.classList.add("is-active");
      if (fade) window.clearTimeout(fade);
      fade = window.setTimeout(() => track.classList.remove("is-active"), 900);
    };
    const onScrollDisposable = term.onScroll(() => { syncBar(); flash(); });
    const onWriteDisposable = term.onWriteParsed(() => syncBar());
    scrollToRef.current = (ratio: number) => {
      const buf = term.buffer.active;
      term.scrollToLine(Math.round(Math.max(0, Math.min(1, ratio)) * Math.max(0, buf.length - term.rows)));
    };

    // the terminal follows the app's light / dark theme as it changes
    const themeWatch = new MutationObserver(() => { term.options.theme = termTheme(); });
    themeWatch.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
    // (Previously printed an "xterm mounted · requested cwd: …" line
    // for debugging. Removed — the shell prompt itself shows the cwd,
    // so the banner only added noise on every terminal open.)

    // ── 2. Spawn the PTY ──
    let ptyId: string | null = null;
    let unsubData: (() => void) | null = null;
    let unsubExit: (() => void) | null = null;
    let disposed = false;

    const onDataDisposable = term.onData(d => {
      if (ptyId) window.electronAPI?.ptyWrite(ptyId, d);
    });

    // Tell the shell its new size once a resize has settled, and only when it changed:
    // every SIGWINCH makes zsh redraw its prompt, and a burst of them mid-drag garbles it.
    let sent = "";
    let resizeTimer: number | null = null;
    const onResizeDisposable = term.onResize(({ cols: c, rows: r }) => {
      if (resizeTimer) window.clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(() => {
        resizeTimer = null;
        const key = `${c}x${r}`;
        if (ptyId && key !== sent) { sent = key; window.electronAPI?.ptyResize(ptyId, c, r); }
      }, 80);
      syncBar();
    });

    // Wait one rAF + microtask cycle so xterm's renderer has measured
    // its cell box against the real container before we spawn the PTY.
    // Spawning earlier baked the prompt at 80×24 (the constructor
    // defaults); the later resize only nudges the shell — long zsh /
    // starship prompts that overflow 80 cols had already wrapped, so
    // the redraw left visual garbage like overlapping path segments.
    // Spawn once the pane has settled at its size: the panel slides open
    // over ~300 ms, and a shell started mid-slide drew its prompt at a width
    // it then had to redraw, which leaves wrapped prompts garbled. Measure
    // each frame until two frames agree (at most ~500 ms). A shell out of
    // sight waits until it shows (the resize observer below wakes it): it
    // would otherwise start at the few cells a hidden fit gives.
    let wake: (() => void) | null = null;
    const waitForFit = (): Promise<{ cols: number; rows: number }> =>
      new Promise((resolve) => {
        let last = "", same = 0, frames = 0;
        const step = () => {
          if (!shows(container)) { wake = step; return; }
          try { fitAddon.fit(); } catch { /* not measured yet */ }
          const key = `${term.cols}x${term.rows}`;
          same = key === last ? same + 1 : 0;
          last = key;
          if (same >= 2 || ++frames > 30) {
            resolve({ cols: Math.max(20, term.cols || 80), rows: Math.max(5, term.rows || 24) });
            return;
          }
          requestAnimationFrame(step);
        };
        requestAnimationFrame(step);
      });

    (async () => {
      const api = window.electronAPI;
      if (!api?.ptySpawn) {
        term.write("\x1b[31m[error] window.electronAPI.ptySpawn is missing — preload.cjs may not be loaded.\x1b[0m\r\n");
        return;
      }
      try {
        const { cols, rows } = await waitForFit();
        if (disposed) return;
        const res = await api.ptySpawn({ cols, rows, cwd, shell });
        if (disposed) {
          // Effect was cleaned up while we were awaiting. Kill the
          // freshly-born shell so it doesn't leak.
          if (res && res.ok) api.ptyKill(res.id);
          return;
        }
        if (!res || !res.ok) {
          const err = (res as { error?: string } | undefined)?.error ?? "unknown error";
          term.write(`\x1b[31m[error] ptySpawn failed: ${err}\x1b[0m\r\n`);
          term.write("\x1b[2mTip: hard-restart the app. If the issue persists, check that the Tauri pty_spawn command is registered.\x1b[0m\r\n");
          return;
        }
        ptyId = res.id;
        onSpawnRef.current?.();
        sent = `${cols}x${rows}`;
        // a size that changed while the shell was starting
        if (term.cols !== cols || term.rows !== rows) { sent = `${term.cols}x${term.rows}`; api.ptyResize(ptyId, term.cols, term.rows); }
        // (Previously echoed "shell cwd: …" — silenced for the same
        // reason as the mount banner. The prompt + main.cjs logs are
        // the source of truth if cwd resolution ever needs debugging.)

        unsubData = api.onPtyData(ptyId, chunk => {
          term.write(chunk);
          // Sniff for a dev-server boot banner so the Preview pane can frame it.
          // Piggybacks on the subscription the terminal already needs — no
          // second listener, and no Rust change, because pty.rs already streams
          // every chunk to the renderer.
          if (cwd) feedPtyChunk(cwd, chunk);
        });
        unsubExit = api.onPtyExit(ptyId, ({ exitCode, signal }) => {
          term.write(`\r\n\x1b[2mProcess exited${exitCode ? ` with code ${exitCode}` : ""}${signal ? ` (${signal})` : ""}. Restart it from the terminal’s menu.\x1b[0m\r\n`);
          onExitRef.current?.();
        });
      } catch (e: unknown) {
        const msg = e instanceof Error ? e.message : String(e);
        term.write(`\x1b[31m[error] ${msg}\x1b[0m\r\n`);
        term.write("\x1b[2mHard-restart Electron so the new main.cjs (with PTY handlers) loads:\x1b[0m\r\n");
        term.write("\x1b[2m  pkill -9 -f \"frontend/node_modules/electron\" && sleep 1 && make dev\x1b[0m\r\n");
      }
    })();

    // ── 3. Resize observer ──
    const ro = new ResizeObserver(() => {
      // a hidden terminal (another one in front) measures 0: keep its size
      if (!shows(container)) return;
      try { fitAddon.fit(); } catch { /* ignore transient zero-sized states */ }
      syncBar();
      // a shell that waited to show before it starts
      if (wake) { const next = wake; wake = null; requestAnimationFrame(next); }
    });
    ro.observe(container);

    // ── 4. Cleanup ──
    return () => {
      disposed = true;
      if (resizeTimer) window.clearTimeout(resizeTimer);
      if (fade) window.clearTimeout(fade);
      onScrollDisposable.dispose();
      onWriteDisposable.dispose();
      scrollToRef.current = null;
      themeWatch.disconnect();
      ro.disconnect();
      unsubData?.();
      unsubExit?.();
      onDataDisposable.dispose();
      onResizeDisposable.dispose();
      if (ptyId) window.electronAPI?.ptyKill(ptyId);
      if (apiRef) apiRef.current = null;
      termRef.current = null;
      fitRef.current = null;
      try { term.dispose(); } catch { /* already disposed */ }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cwd, shell]);

  // The font size changes live. A shell out of sight is fitted to it when it
  // shows (its resize observer).
  useEffect(() => {
    const term = termRef.current;
    if (!term || term.options.fontSize === fontSize) return;
    term.options.fontSize = fontSize;
    if (!shows(containerRef.current)) return;
    try { fitRef.current?.fit(); } catch { /* not measured yet */ }
  }, [fontSize]);

  // Drag the thumb, or press the track to jump there.
  const onTrackDown = (e: React.PointerEvent<HTMLDivElement>) => {
    const track = barRef.current, thumb = thumbRef.current;
    if (!track || !thumb || !scrollToRef.current) return;
    e.preventDefault();
    const r = track.getBoundingClientRect();
    const th = thumb.offsetHeight;
    const span = Math.max(1, r.height - th);
    let grab = th / 2;
    if (e.target === thumb) {
      grab = e.clientY - thumb.getBoundingClientRect().top;
    }
    const go = (y: number) => scrollToRef.current?.((y - r.top - grab) / span);
    go(e.clientY);
    track.classList.add("is-drag");
    track.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => go(ev.clientY);
    const up = () => {
      track.classList.remove("is-drag");
      track.removeEventListener("pointermove", move);
      track.removeEventListener("pointerup", up);
      track.removeEventListener("pointercancel", up);
      termRef.current?.focus();
    };
    track.addEventListener("pointermove", move);
    track.addEventListener("pointerup", up);
    track.addEventListener("pointercancel", up);
  };

  return (
    <div className="xt" style={{ position: "relative", width: "100%", height: "100%", background: "var(--card)" }}>
      {/* The padding is the host's, and the terminal opens in the box inside it: the fit addon sizes the terminal
          to the box it opens in, and counted padding there as room for a row and columns more than show. */}
      <div
        className="xt__host"
        style={{
          width: "100%", height: "100%",
          padding: "12px 16px 6px 18px",
          boxSizing: "border-box",
        }}
      >
        <div ref={containerRef} style={{ width: "100%", height: "100%" }} />
      </div>
      <div ref={barRef} className="xt__bar" onPointerDown={onTrackDown} aria-hidden>
        <div ref={thumbRef} className="xt__thumb" />
      </div>
    </div>
  );
}
