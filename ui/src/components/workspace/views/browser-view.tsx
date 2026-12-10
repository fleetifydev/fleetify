/**
 * BrowserView — the embedded native browser pane.
 *
 * Moved verbatim out of workspace-panel.tsx, which held every workspace view
 * in one 6,700-line file. This commit is a pure move: no behaviour change, so
 * the feature diff that follows is readable on its own.
 */

import { useState, useEffect, useRef, useCallback, useContext, createContext } from "react";
import {
  ArrowLeft, ArrowRight, Globe, Search, Star, ChevronDown, ChevronLeft, ChevronRight, Check, X, ExternalLink,
  MoreHorizontal, History, MousePointer2, Server, Pencil, Square, Type, Undo2, RotateCw,
} from "lucide-react";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { PaneEmpty, PaneSearch } from "@/components/workspace/panes/pane-kit";
import { useIsInPane, usePaneSessionId } from "@/components/chat/pane-session-context";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import {
  SELECT_MODES, copyTextSafe, parsePickPayload, parseSelectMode, pickToRefDetail,
  selectModeMenuLabel, type SelectMode,
} from "@/lib/element-ref";
import { withApiTokenQuery } from "@/lib/api-token";
import { browserUrlAllowed } from "@/lib/browser-url";
import { useAppStore } from "@/stores/app-store";
import { openExternalUrl } from "@/lib/links";
import { useBrowserPage } from "@/lib/browser-page";
import { useDevServers } from "@/lib/dev-servers";
import { OPEN_BROWSER_EVENT, takePendingBrowserUrl } from "@/lib/browser-open";
import { setManualUrl } from "@/stores/dev-server-store";
import { AnnotateLayer, exportMarked, type Mark, type MarkTool } from "./browser-annotate";

/* ── Browser pane ──
   Address bar + a slot that hosts a REAL native child webview overlaid
   INSIDE this panel (same window — no separate OS window). A non-headless
   engine ⇒ sharp on retina, fast, and no bot captcha. We report the slot's
   logical rect to the shell, which positions the native webview there and we
   keep it glued on resize/layout changes. Known cost: dragging the whole app
   window repaints the child webview a beat late — inherent to native child
   webviews on macOS, the price of an embedded real browser. */
type TauriInvoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
function tauriInvoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> {
  const inv = (window as unknown as { __TAURI__?: { core?: { invoke?: TauriInvoke } } }).__TAURI__?.core?.invoke;
  return inv ? inv(cmd, args) : Promise.reject(new Error("Tauri invoke unavailable"));
}

type HistEntry = { url: string; title: string; ts: number };
function looksLikeUrl(s: string): boolean {
  const t = s.trim();
  if (/^https?:\/\//i.test(t)) return true;
  if (/\s/.test(t)) return false;
  if (/^localhost(:\d+)?(\/|$)/i.test(t)) return true;
  return /^[^\s./]+\.[^\s]{2,}/.test(t); // host.tld[/...]
}
function resolveTarget(raw: string): string {
  const t = raw.trim();
  if (looksLikeUrl(t)) {
    if (/^https?:\/\//i.test(t)) return t;
    // Loopback hosts get http: dev servers speak plain http, and a https://
    // guess just buys a TLS error before the user retypes the scheme.
    const loopback = /^(localhost|127(?:\.\d{1,3}){3}|0\.0\.0\.0)(:\d+)?([/?#]|$)/i.test(t);
    return (loopback ? "http://" : "https://") + t;
  }
  return "https://www.google.com/search?q=" + encodeURIComponent(t);
}
type ViewportId = "responsive" | "desktop" | "tablet" | "mobile";
const VIEWPORTS: { id: ViewportId; label: string; size?: string; width?: number }[] = [
  { id: "responsive", label: "Responsive" },
  { id: "desktop", label: "Desktop", size: "1280", width: 1280 },
  { id: "tablet", label: "Tablet", size: "820", width: 820 },
  { id: "mobile", label: "Mobile", size: "390", width: 390 },
];

function hostOf(url: string): string { try { return new URL(url).host; } catch { return url; } }

/** Whether the panel holding this view is shown. The main right panel stays
 *  mounted while closed (app-shell.tsx), and the native webview paints above
 *  the DOM, so a closed panel tucks it away. A split pane unmounts its panel
 *  on close, so it needs no provider. */
const BrowserHostOpenContext = createContext(true);

/* There is one native webview, and every mounted BrowserView places it: the
   main right panel's and a split pane's, each over its own slot. */
type Bounds = { x: number; y: number; width: number; height: number };
type EmbedView = { wantsShown: () => boolean; reshow: () => void };
const embedViews = new Set<EmbedView>();
/** The view whose slot the native webview is over; null while it's tucked away. */
let embedHolder: EmbedView | null = null;
let boundsInFlight = false;
let boundsNext: Bounds | null = null;

/** Sends `b` to the native webview. Nothing orders two requests in flight in
 *  the shell, so a tuck sent just before a restore could land after it and
 *  leave the page collapsed. So one goes at a time, and a rect asked for
 *  meanwhile replaces any still waiting: the last one asked for lands last. */
function pushBounds(b: Bounds) {
  boundsNext = b;
  if (boundsInFlight) return;
  boundsInFlight = true;
  const sendNext = () => {
    const next = boundsNext;
    boundsNext = null;
    if (!next) { boundsInFlight = false; return; }
    void tauriInvoke("browser_embed_set_bounds", next)
      .catch(() => { /* the next rect still goes */ })
      .then(sendNext);
  };
  sendNext();
}

/** The native webview is over `view`'s slot now. */
function holdEmbed(view: EmbedView) {
  embedHolder = view;
}

/** `view` places the native webview over its slot, at `b`. */
function showEmbed(view: EmbedView, b: Bounds) {
  holdEmbed(view);
  pushBounds(b);
}

/** `view` stops showing the page: its panel closed, or a popover opened. A
 *  webview another view placed stays where it is. And if another view still
 *  shows the page, it takes the webview back to its own slot instead of the
 *  webview being tucked away. */
function hideEmbed(view: EmbedView) {
  if (embedHolder !== view) return;
  embedHolder = null;
  const heir = [...embedViews].find((v) => v !== view && v.wantsShown());
  if (heir) heir.reshow();
  else pushBounds({ x: 0, y: 0, width: 1, height: 1 });
}

function addEmbedView(view: EmbedView): () => void {
  embedViews.add(view);
  return () => {
    embedViews.delete(view);
    if (embedHolder === view) embedHolder = null;
  };
}

function BrowserView() {
  const requestClose = useContext(PaneCloseContext);
  const [editUrl, setEditUrl] = useState("");
  const [active, setActive] = useState(false);
  const [selecting, setSelecting] = useState(false);
  // Sticky Select behaviour: ask opens the in-page box, the copy modes put
  // the chosen representation straight on the clipboard per click.
  const [selectMode, setSelectMode] = useState<SelectMode>(() => {
    try { return parseSelectMode(localStorage.getItem("fleet:browser-select-mode")); } catch { return "ask"; }
  });
  const [modeOpen, setModeOpen] = useState(false);
  // Mirrors for the once-registered Tauri event listeners below — the content
  // script re-injects FRESH (unarmed) on every navigation, so the url
  // listener must know the current pill state to re-arm each new page.
  const selectingRef = useRef(false);
  useEffect(() => { selectingRef.current = selecting; }, [selecting]);
  const selectModeRef = useRef<SelectMode>("ask");
  useEffect(() => { selectModeRef.current = selectMode; }, [selectMode]);
  // The session whose composer takes this view's element picks. In a split
  // pane that is the pane's own, so a pick lands in the pane that armed
  // Select even while another pane is focused. Outside a pane it is none,
  // and the single view's one composer takes the pick. A mirror for the
  // once-registered pick listener below.
  const inPane = useIsInPane();
  const paneSessionId = usePaneSessionId();
  const pickSessionRef = useRef<string | null>(null);
  const activeSessionId = useAppStore((s) => s.activeSessionId);
  const servers = useDevServers(inPane ? paneSessionId : activeSessionId);
  const addServer = () => {
    const raw = serverDraft.trim();
    if (!raw) return;
    const url = resolveTarget(raw);
    const sess = useAppStore.getState().sessions.find((x) => x.id === (inPane ? paneSessionId : activeSessionId));
    const cwd = sess ? sess.worktree_path || sess.project_path : null;
    if (cwd) setManualUrl(cwd, url);
    setAddingServer(false); setServersOpen(false);
    go(url);
  };
  useEffect(() => { pickSessionRef.current = inPane ? paneSessionId : null; }, [inPane, paneSessionId]);
  const fullscreen = useAppStore((s) => s.rightPanelFullscreen);
  const setRightPanelFullscreen = useAppStore((s) => s.setRightPanelFullscreen);
  const [urlFocused, setUrlFocused] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [history, setHistory] = useState<HistEntry[]>([]);
  const [histOpen, setHistOpen] = useState(false);
  const [histQuery, setHistQuery] = useState("");
  const [menuOpen, setMenuOpen] = useState(false);
  // marking up: the page frozen into a picture, with pen / rectangle / text drawn on it (browser-annotate.tsx)
  const [markFrame, setMarkFrame] = useState<string | null>(null);
  const [markTool, setMarkTool] = useState<MarkTool>("pen");
  const [marks, setMarks] = useState<Mark[]>([]);
  const [notice, setNotice] = useState<{ text: string; path?: string } | null>(null);
  useEffect(() => { if (!notice) return; const t = window.setTimeout(() => setNotice(null), 5000); return () => window.clearTimeout(t); }, [notice]);
  const [menuPage, setMenuPage] = useState<"main" | "viewport" | "settings">("main");
  const [serversOpen, setServersOpen] = useState(false);
  const [addingServer, setAddingServer] = useState(false);
  const [serverDraft, setServerDraft] = useState("");
  const [viewport, setViewportState] = useState<ViewportId>(() => {
    try { return (localStorage.getItem("fleet:browser-viewport") as ViewportId) || "responsive"; } catch { return "responsive"; }
  });
  const setViewport = (v: ViewportId) => { setViewportState(v); try { localStorage.setItem("fleet:browser-viewport", v); } catch { /* ignore */ } };
  const [typing, setTyping] = useState(false);
  const [bookmarks, setBookmarks] = useState<string[]>(() => {
    try { return JSON.parse(localStorage.getItem("fleet:browser-bookmarks") || "[]") as string[]; } catch { return []; }
  });
  const [showBookmarkBar, setShowBookmarkBar] = useState<boolean>(() => {
    try { return localStorage.getItem("fleet:browser-bookmark-bar") === "1"; } catch { return false; }
  });
  const slotRef = useRef<HTMLDivElement | null>(null);
  const activeRef = useRef(false);
  const hostOpen = useContext(BrowserHostOpenContext);
  const hostOpenRef = useRef(hostOpen);
  const lastRect = useRef("");
  // The native webview renders ABOVE the DOM, so it would occlude our
  // toolbar popovers. While one is open we tuck the webview away.
  const popoverOpenRef = useRef(false);
  // URL mirroring with the agent's backend CDP browser.
  const mirrorWsRef = useRef<WebSocket | null>(null);
  const lastMirror = useRef("");
  // The app's own loopback ports, which the URL policy refuses. The shell
  // knows them all; this page's origin alone doesn't show the backend's in
  // a debug build, where the app loads from the dev server.
  const appPortsRef = useRef<number[]>([]);
  useEffect(() => {
    void tauriInvoke("browser_url_app_ports")
      .then((ports) => {
        if (Array.isArray(ports)) appPortsRef.current = ports.filter((p): p is number => typeof p === "number");
      })
      .catch(() => { /* the shell refuses those URLs itself */ });
  }, []);

  const measure = useCallback(() => {
    const el = slotRef.current;
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.left), y: Math.round(r.top), width: Math.max(1, Math.round(r.width)), height: Math.max(1, Math.round(r.height)) };
  }, []);

  // This view among the views sharing the native webview (embedHolder).
  const embedViewRef = useRef<EmbedView | null>(null);

  // Keep the native webview glued to the slot rect; only push when it moved.
  const syncBounds = useCallback(() => {
    const view = embedViewRef.current;
    if (!activeRef.current || !view) return;
    if (popoverOpenRef.current || !hostOpenRef.current) {
      // Tuck the native webview to a 1px corner so the DOM popover shows,
      // or so it doesn't stay over the chat while its panel is closed.
      if (lastRect.current !== "hidden") {
        lastRect.current = "hidden";
        hideEmbed(view);
      }
      return;
    }
    const b = measure();
    if (!b) return;
    const key = `${b.x},${b.y},${b.width},${b.height}`;
    if (key === lastRect.current) return;
    lastRect.current = key;
    showEmbed(view, b);
  }, [measure]);

  useEffect(() => {
    const view: EmbedView = {
      wantsShown: () => activeRef.current && hostOpenRef.current && !popoverOpenRef.current,
      // Another view moved the webview away from this slot: send this slot's rect again.
      reshow: () => { lastRect.current = ""; syncBounds(); },
    };
    embedViewRef.current = view;
    const remove = addEmbedView(view);
    return () => { remove(); embedViewRef.current = null; };
  }, [syncBounds]);

  // The panel closing or opening moves neither the slot's size nor its
  // position, so sync on the change itself: tuck on close, restore on open.
  useEffect(() => { hostOpenRef.current = hostOpen; syncBounds(); }, [hostOpen, syncBounds]);

  // Create the embedded webview if needed, else navigate the existing one.
  // Every URL the panel opens passes the URL policy first (lib/browser-url;
  // the shell applies it again): the address bar's and the agent's mirror.
  const openOrNavigate = useCallback((url: string) => {
    if (!browserUrlAllowed(url, window.location.origin, appPortsRef.current)) {
      setErr("This address can't be opened in the browser panel.");
      return;
    }
    if (activeRef.current) {
      void tauriInvoke("browser_embed_navigate", { url })
        .then((res) => {
          const r = res as { ok?: boolean; error?: string } | undefined;
          setErr(r?.ok === false ? (r.error ?? "navigation failed") : null);
        })
        .catch((e) => setErr(String(e)));
      return;
    }
    const b = measure() ?? { x: 0, y: 0, width: 800, height: 600 };
    void tauriInvoke("browser_embed_create", { url, ...b })
      .then((res) => {
        const ok = (res as { ok?: boolean } | undefined)?.ok;
        if (ok === false) { setErr((res as { error?: string }).error ?? "open failed"); return; }
        setErr(null); setActive(true); activeRef.current = true;
        // The create placed the webview over this slot, so this view holds
        // it, and syncs from scratch: bounds another view sent may still
        // land after the create, and this slot's, sent through the same
        // queue, land after those. A closed panel tucks it away at once.
        if (embedViewRef.current) holdEmbed(embedViewRef.current);
        lastRect.current = "";
        syncBounds();
      })
      .catch((e) => setErr(String(e)));
  }, [measure, syncBounds]);

  const go = useCallback((raw: string) => {
    const trimmed = raw.trim();
    if (!trimmed) return;
    const target = resolveTarget(trimmed);
    setEditUrl(target);
    setTyping(false);
    setHistOpen(false);
    openOrNavigate(target);
  }, [openOrNavigate]);

  // an address another pane asked to open here (the Tasks pane's dev servers)
  useEffect(() => {
    const take = () => { const u = takePendingBrowserUrl(); if (u) go(u); };
    take();
    window.addEventListener(OPEN_BROWSER_EVENT, take);
    return () => window.removeEventListener(OPEN_BROWSER_EVENT, take);
  }, [go]);

  // Track layout while open; tear the native webview down on unmount.
  useEffect(() => {
    let raf = 0;
    const tick = () => { syncBounds(); raf = requestAnimationFrame(tick); };
    raf = requestAnimationFrame(tick);
    const onResize = () => syncBounds();
    window.addEventListener("resize", onResize);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("resize", onResize);
      activeRef.current = false;
      useBrowserPage.getState().setTitle("");
      useBrowserPage.getState().setIcon("");
      void tauriInvoke("browser_embed_close");
    };
  }, [syncBounds]);

  // Mirror the embedded page's current URL into the address bar.
  useEffect(() => {
    const listen = (window as unknown as { __TAURI__?: { event?: { listen?: (n: string, cb: (e: { payload: unknown }) => void) => Promise<() => void> } } }).__TAURI__?.event?.listen;
    if (!listen) return;
    let un: (() => void) | undefined;
    void listen("browser-embed:url", (e) => {
      if (typeof e.payload !== "string") return;
      const u = e.payload;
      setEditUrl(u);
      useBrowserPage.getState().setTitle(hostOf(u).replace(/^www\./, ""));
      useBrowserPage.getState().setIcon("");
      setHistory((h) => {
        const prev = h.find((en) => en.url === u);
        const rest = h.filter((en) => en.url !== u);
        return [...rest, { url: u, title: prev?.title || hostOf(u), ts: Date.now() }].slice(-200);
      });
      // Panel → agent CDP: keep the agent's browser on the page the user views.
      if (u && u !== lastMirror.current) {
        lastMirror.current = u;
        const ws = mirrorWsRef.current;
        if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "navigate", url: u }));
      }
      // Each navigation injects a FRESH, unarmed content script — while the
      // Select pill is on, re-arm every new page so the pill and the page
      // can never disagree (the old behaviour: pill lit, picker dead).
      if (selectingRef.current) {
        void tauriInvoke("browser_embed_set_select", { on: true, mode: selectModeRef.current });
      }
    }).then((f) => { un = f; });
    return () => { un?.(); };
  }, []);

  // Agent CDP → panel: mirror the backend browser's URL into the native webview.
  // The URL carries the API token, which takes an await: `closed` keeps a
  // socket from opening once the effect is cleaned up.
  useEffect(() => {
    let closed = false;
    let ws: WebSocket | null = null;
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    void withApiTokenQuery(`${proto}//${location.host}/ws/browser-url`).then((url) => {
      if (closed) return;
      try {
        const socket = new WebSocket(url);
        ws = socket;
        mirrorWsRef.current = socket;
        socket.onmessage = (ev) => {
          try {
            const m = JSON.parse(typeof ev.data === "string" ? ev.data : "") as { type?: string; url?: string };
            if (m.type === "url" && typeof m.url === "string" && m.url && m.url !== lastMirror.current
              && browserUrlAllowed(m.url, window.location.origin, appPortsRef.current)) {
              lastMirror.current = m.url;
              setEditUrl(m.url);
              openOrNavigate(m.url);
            }
          } catch { /* ignore */ }
        };
        socket.onclose = () => { if (mirrorWsRef.current === socket) mirrorWsRef.current = null; };
      } catch { /* no mirroring */ }
    });
    return () => {
      closed = true;
      ws?.close();
      if (mirrorWsRef.current === ws) mirrorWsRef.current = null;
    };
  }, [openOrNavigate]);

  // Page titles arrive separately (content script → meta channel) — fold them
  // into the matching history entry.
  useEffect(() => {
    const listen = (window as unknown as { __TAURI__?: { event?: { listen?: (n: string, cb: (e: { payload: unknown }) => void) => Promise<() => void> } } }).__TAURI__?.event?.listen;
    if (!listen) return;
    let un: (() => void) | undefined;
    void listen("browser-embed:meta", (e) => {
      if (typeof e.payload !== "string") return;
      try {
        const m = JSON.parse(decodeURIComponent(e.payload)) as { title?: string; url?: string };
        if (!m.url) return;
        if (!m.title) { useBrowserPage.getState().setIcon(typeof (m as { icon?: unknown }).icon === "string" ? (m as { icon: string }).icon : ""); return; }
        setHistory((h) => h.map((en) => (en.url === m.url ? { ...en, title: m.title as string } : en)));
        useBrowserPage.getState().setTitle(m.title);
        useBrowserPage.getState().setIcon(typeof (m as { icon?: unknown }).icon === "string" ? (m as { icon: string }).icon : "");
      } catch { /* ignore */ }
    }).then((f) => { un = f; });
    return () => { un?.(); };
  }, []);

  // Bookmarks (persisted) + the overflow / history popovers.
  const isBookmarked = bookmarks.includes(editUrl);
  const toggleBookmark = useCallback(() => {
    if (!editUrl) return;
    setBookmarks((prev) => {
      const next = prev.includes(editUrl) ? prev.filter((u) => u !== editUrl) : [editUrl, ...prev].slice(0, 50);
      try { localStorage.setItem("fleet:browser-bookmarks", JSON.stringify(next)); } catch { /* ignore */ }
      return next;
    });
  }, [editUrl]);

  // Responsive toolbar — collapse low-priority controls when the pane is narrow.
  const barRef = useRef<HTMLDivElement | null>(null);
  const [barW, setBarW] = useState(9999);
  useEffect(() => {
    const el = barRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((entries) => { for (const e of entries) setBarW(e.contentRect.width); });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const ultra = barW < 360;     // a narrow panel drops history and the bookmark star from the address field

  // Suggestions show while the user is actively typing a query/URL.
  const showSuggest = urlFocused && typing && editUrl.trim().length > 0;

  // Keep the webview-hide flag in sync with any open overlay (popover or
  // suggestions) — the native webview renders above the DOM.
  // The native webview paints above the page's DOM, so a menu over it needs it tucked away. So the page
  // doesn't vanish while one is open, a picture of it takes its place first: the menu opens over a frozen
  // frame of the page, and the live page comes back when the menu closes.
  const wantOverlay = histOpen || menuOpen || modeOpen || serversOpen || showSuggest || !!markFrame;
  const [freeze, setFreeze] = useState<string | null>(null);
  const [freezeReady, setFreezeReady] = useState(false);
  useEffect(() => {
    if (!wantOverlay) {
      popoverOpenRef.current = false;
      setFreezeReady(false);
      // keep the picture a moment, until the live page is back over it
      const t = window.setTimeout(() => setFreeze(null), 160);
      return () => window.clearTimeout(t);
    }
    if (!activeRef.current) { popoverOpenRef.current = true; return; }
    if (freezeReady) { popoverOpenRef.current = true; return; }
    let off = false;
    void tauriInvoke("browser_embed_snapshot", { save: false })
      .then((res) => {
        if (off) return;
        const r = res as { ok?: boolean; png?: string } | undefined;
        if (r?.ok && r.png) setFreeze(`data:image/png;base64,${r.png}`);
      })
      .catch(() => { /* the menu opens over an empty slot instead */ })
      .finally(() => { if (!off) { setFreezeReady(true); popoverOpenRef.current = true; } });
    return () => { off = true; };
  }, [wantOverlay, freezeReady]);

  // Close the popovers on an outside click / Escape. The Escape listener is
  // on `document`, which runs before every `window` listener, and claims the
  // key: closing a popover must not also stop the chat's stream.
  useEffect(() => {
    if (!histOpen && !menuOpen && !modeOpen && !serversOpen) return;
    const close = () => { setHistOpen(false); setMenuOpen(false); setModeOpen(false); setServersOpen(false); setAddingServer(false); };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      claimEscape(e);
      close();
    };
    window.addEventListener("mousedown", close);
    document.addEventListener("keydown", onKey);
    return () => { window.removeEventListener("mousedown", close); document.removeEventListener("keydown", onKey); };
  }, [histOpen, menuOpen, modeOpen, serversOpen]);

  // Escape leaves full screen. Registered only while full screen is on. Like
  // the popovers above, it claims the key from `document`.
  useEffect(() => {
    if (!fullscreen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") { claimEscape(e); setRightPanelFullscreen(false); }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [fullscreen, setRightPanelFullscreen]);

  // Leaving the pane must not strand the layout in full screen with no way
  // back — the button that exits it lives in this toolbar.
  useEffect(() => () => { useAppStore.getState().setRightPanelFullscreen(false); }, []);

  // Leave marking up: the live page back, the marks dropped.
  const endMark = useCallback(() => { setMarkFrame(null); setMarks([]); setSelecting(false); }, []);
  // Toggle the in-page element picker (content script highlights + posts back).
  const toggleSelect = useCallback(() => {
    if (markFrame) { endMark(); return; }
    if (!activeRef.current) return;
    setSelecting((prev) => {
      const next = !prev;
      void tauriInvoke("browser_embed_set_select", { on: next, mode: selectMode });
      return next;
    });
  }, [selectMode, markFrame, endMark]);

  // Start marking up with `tool`: freeze the page (the picker off meanwhile), or just switch tools.
  const startMark = useCallback((tool: MarkTool) => {
    setMarkTool(tool);
    if (markFrame || !activeRef.current) return;
    if (selectingRef.current) void tauriInvoke("browser_embed_set_select", { on: false, mode: selectModeRef.current });
    void tauriInvoke("browser_embed_snapshot", { save: false }).then((res) => {
      const r = res as { ok?: boolean; png?: string; error?: string } | undefined;
      if (r?.ok && r.png) { setMarks([]); setMarkFrame(`data:image/png;base64,${r.png}`); setSelecting(true); }
      else setNotice({ text: r?.error ? `Couldn't capture the page: ${r.error}` : "Couldn't capture the page" });
    }).catch((e) => setNotice({ text: `Couldn't capture the page: ${String(e)}` }));
  }, [markFrame]);
  const markToChat = useCallback(async () => {
    if (!markFrame) return;
    const dataUrl = await exportMarked(markFrame, marks);
    window.dispatchEvent(new CustomEvent("fleet:add-image", { detail: { dataUrl, name: `${hostOf(editUrl).replace(/^www\./, "") || "page"}.png`, sessionId: pickSessionRef.current } }));
    endMark();
  }, [markFrame, marks, editUrl, endMark]);
  const savePng = useCallback(async (dataUrl?: string) => {
    const res = dataUrl
      ? await tauriInvoke("browser_save_png", { png: dataUrl.split(",")[1] ?? "" })
      : await tauriInvoke("browser_embed_snapshot", { save: true });
    const r = res as { ok?: boolean; path?: string; error?: string } | undefined;
    setNotice(r?.ok && r.path ? { text: "Screenshot saved to Downloads", path: r.path } : { text: `Couldn't save the screenshot${r?.error ? `: ${r.error}` : ""}` });
  }, []);

  // Pick a sticky mode from the ▾ popover; live-switch when already armed.
  const applyMode = useCallback((m: SelectMode) => {
    setSelectMode(m);
    try { localStorage.setItem("fleet:browser-select-mode", m); } catch { /* ignore */ }
    setModeOpen(false);
    if (activeRef.current && selecting) void tauriInvoke("browser_embed_set_select", { on: true, mode: m });
  }, [selecting]);

  // Messages from the in-page element box arrive as URL-encoded JSON. Three
  // kinds: copy (LAST-RESORT clipboard write in a copy mode — the page copies
  // in its own document first, where focus and the user gesture live; this
  // document is usually unfocused at that moment, so the write may
  // legitimately miss and must never surface an unhandled rejection),
  // dismiss (Esc/× in the box — un-arm the Select pill), and a real pick →
  // composer.
  useEffect(() => {
    const listen = (window as unknown as { __TAURI__?: { event?: { listen?: (n: string, cb: (e: { payload: unknown }) => void) => Promise<() => void> } } }).__TAURI__?.event?.listen;
    if (!listen) return;
    let un: (() => void) | undefined;
    void listen("browser-embed:pick", (e) => {
      if (typeof e.payload !== "string") return;
      const msg = parsePickPayload(e.payload);
      if (!msg) return;
      if (msg.action === "copy") {
        // Only while Select is armed in a copy mode, where the picker copies
        // on each click: the page itself can post this message, and must not
        // write the clipboard at any other time. The picker copies in the
        // page first, so this fallback is rarely needed. Select stays armed.
        const copying = selectingRef.current && selectModeRef.current.startsWith("copy:");
        if (copying && typeof msg.value === "string" && msg.value) void copyTextSafe(msg.value);
        return;
      }
      if (msg.action === "error") {
        // The content script caught a page-specific throw — surface it so a
        // dead-feeling click is diagnosable from the renderer log.
        console.error("[browser-select] in-page picker error:", msg.message || "unknown");
        return;
      }
      // Tauri hands every pick to every mounted browser view. Only the view
      // whose Select is armed made it. Another view can be mounted out of
      // sight: the global right panel stays mounted at zero width when
      // closed. The page can only send a pick while armed, because turning
      // Select off closes its box.
      if (!selectingRef.current) return;
      setSelecting(false);
      if (msg.action === "dismiss") return;
      const detail = pickToRefDetail(msg);
      if (!detail) return;
      window.dispatchEvent(new CustomEvent("fleet:add-element-ref", {
        detail: {
          ...detail,
          // Typed into the in-page box that opens at the picked element.
          // Empty when the user added the element without writing anything.
          // It is only staged in the composer: a pick never sends a turn,
          // since the page itself can write and post this message.
          prompt: typeof msg.prompt === "string" ? msg.prompt : "",
          // In a split pane, this pane's composer takes it (pickSessionRef).
          sessionId: pickSessionRef.current,
        },
      }));
    }).then((f) => { un = f; });
    return () => { un?.(); };
  }, []);

  return (
    <div className="pk-tw-browser">
      {/* Toolbar, as Claude's: back, forward, reload, the address in the middle (open outside at its end),
          then Select, the dev servers and the menu. The whole bar is the pane's drag handle; its controls
          stop mousedown so a click never starts a drag. */}
      <div ref={barRef} data-pane-handle="true" className="pk-tw-bbar bw-bar">
        <BrowserNavBtn title="Back" disabled={!active} onClick={() => void tauriInvoke("browser_embed_nav", { action: "back" })}><ArrowLeft size={15} strokeWidth={1.75} /></BrowserNavBtn>
        <BrowserNavBtn title="Forward" disabled={!active} onClick={() => void tauriInvoke("browser_embed_nav", { action: "forward" })}><ArrowRight size={15} strokeWidth={1.75} /></BrowserNavBtn>
        <BrowserNavBtn title="Reload" onClick={() => { if (activeRef.current) void tauriInvoke("browser_embed_nav", { action: "reload" }); else go(editUrl); }}><RotateCw size={14} strokeWidth={1.9} /></BrowserNavBtn>

        <div className={`bw-addr${urlFocused ? " is-focused" : ""}`}>
          {!ultra && (
            <button type="button" className={`bw-addr__btn is-quiet${histOpen ? " is-on" : ""}`} title="History & bookmarks"
              onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }}
              onClick={() => { setHistOpen((v) => !v); setMenuOpen(false); setServersOpen(false); }}>
              <History size={14} />
            </button>
          )}
          <div className="bw-addr__field">
            {!urlFocused && !!editUrl && <div className="bw-addr__text"><UrlText url={editUrl} /></div>}
            <input
              className={`browser-url-input bw-addr__input${urlFocused || !editUrl ? " is-focused" : ""}`}
              value={editUrl}
              onChange={(e) => { setEditUrl(e.target.value); setTyping(true); }}
              onMouseDown={(e) => e.stopPropagation()}
              onFocus={(e) => { setUrlFocused(true); setTyping(false); e.target.select(); }}
              onBlur={() => { setUrlFocused(false); setTyping(false); }}
              onKeyDown={(e) => {
                if (e.key === "Enter") { e.preventDefault(); (e.target as HTMLInputElement).blur(); go(editUrl); }
                else if (e.key === "Escape") { setTyping(false); (e.target as HTMLInputElement).blur(); }
              }}
              placeholder="Search or enter URL"
              spellCheck={false}
            />
          </div>
          {!ultra && !!editUrl && (
            <button type="button" className={`bw-addr__btn is-quiet${isBookmarked ? " is-on" : ""}`} title={isBookmarked ? "Remove bookmark" : "Bookmark"}
              onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }} onClick={toggleBookmark}>
              <Star size={13} fill={isBookmarked ? "currentColor" : "none"} />
            </button>
          )}
          <button type="button" className="bw-addr__btn" title="Open in your browser" disabled={!editUrl}
            onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }}
            onClick={() => { if (editUrl) openExternalUrl(editUrl); }}>
            <ExternalLink size={14} strokeWidth={1.75} />
          </button>

          {showSuggest && (() => {
            const q = editUrl.trim();
            const isUrl = looksLikeUrl(q);
            const ql = q.toLowerCase();
            const matches = history
              .filter((e) => e.url.toLowerCase().includes(ql) || e.title.toLowerCase().includes(ql))
              .slice(-6).reverse();
            return (
              <BrowserPopover suggest>
                <BrowserPopItem onClick={() => go(q)}>
                  {isUrl ? <Globe size={14} /> : <Search size={14} />}
                  <span className="ctx-row__label">
                    {isUrl ? <>Go to <span className="pk-tw-q">{q}</span></> : <>Search Google for <span className="pk-tw-q">{q}</span></>}
                  </span>
                </BrowserPopItem>
                {matches.map((e, i) => (
                  <BrowserPopItem key={`sg-${i}-${e.url}`} onClick={() => go(e.url)}>
                    <Globe size={14} />
                    <span className="ctx-row__label">{e.title || hostOf(e.url)}</span>
                    <span className="ctx-row__note pk-tw-host">{hostOf(e.url)}</span>
                  </BrowserPopItem>
                ))}
              </BrowserPopover>
            );
          })()}
        </div>

        {/* Select: an element of the page into the chat; the chevron picks what a click does */}
        <span className={`bw-sel${selecting ? " is-on" : ""}`}>
          <button
            type="button"
            className="pk-btn bw-sel__main"
            title={selecting
              ? "Cancel select"
              : selectMode === "ask"
                ? "Select an element → composer"
                : `Select: each click copies (${selectModeMenuLabel(selectMode)})`}
            disabled={!active}
            onClick={toggleSelect}
            onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }}
          >
            <MousePointer2 size={15} strokeWidth={1.75} />
          </button>
          <button
            type="button"
            className={`bw-sel__more${modeOpen ? " is-open" : ""}`}
            title="Select mode"
            disabled={!active}
            onClick={() => { setModeOpen((v) => !v); setHistOpen(false); setMenuOpen(false); setServersOpen(false); }}
            onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }}
          >
            <ChevronDown size={11} />
          </button>
        </span>
        <BrowserNavBtn title="Servers" active={serversOpen} onClick={() => { setServersOpen((v) => !v); setMenuOpen(false); setHistOpen(false); setModeOpen(false); }}>
          <Server size={15} strokeWidth={1.75} />
        </BrowserNavBtn>
        <BrowserNavBtn title="More" active={menuOpen} onClick={() => { setMenuOpen((v) => !v); setMenuPage("main"); setHistOpen(false); setServersOpen(false); }}><MoreHorizontal size={15} strokeWidth={1.9} /></BrowserNavBtn>

        {/* History + bookmarks */}
        {histOpen && (() => {
          const q = histQuery.trim().toLowerCase();
          const all = [...history].reverse().filter((e) => !q || e.title.toLowerCase().includes(q) || e.url.toLowerCase().includes(q));
          const now = Date.now();
          const recent = all.filter((e) => now - e.ts < 7 * 864e5);
          const older = all.filter((e) => now - e.ts >= 7 * 864e5);
          const marks = bookmarks.filter((u) => !q || u.toLowerCase().includes(q));
          const row = (e: HistEntry, i: number) => (
            <BrowserPopItem key={`h-${i}-${e.url}`} onClick={() => { setHistOpen(false); go(e.url); }}>
              <Globe size={14} />
              <span className="ctx-row__label">{e.title || hostOf(e.url)}</span>
            </BrowserPopItem>
          );
          return (
            <BrowserPopover left={90} wide>
              <div className="pk-tw-pop__search">
                <PaneSearch value={histQuery} onChange={setHistQuery} placeholder="Search" />
              </div>
              {marks.length > 0 && <div className="pk-tw-cap">Bookmarks</div>}
              {marks.map((u, i) => (
                <BrowserPopItem key={`bm-${i}-${u}`} onClick={() => { setHistOpen(false); go(u); }}>
                  <Star size={13} fill="currentColor" />
                  <span className="ctx-row__label">{u}</span>
                </BrowserPopItem>
              ))}
              {recent.length > 0 && <div className="pk-tw-cap">Last 7 days</div>}
              {recent.map(row)}
              {older.length > 0 && <div className="pk-tw-cap">Older</div>}
              {older.map(row)}
              {all.length === 0 && <div className="ctx-note">No history yet</div>}
            </BrowserPopover>
          );
        })()}

        {/* Servers: the dev servers the terminal and the agent started; a click opens one here */}
        {serversOpen && (
          <BrowserPopover right={40}>
            <div className="pk-tw-cap">Servers</div>
            {servers.length === 0 && <div className="ctx-note">No dev server found yet. Start one in the terminal, or add its address.</div>}
            {servers.map((s) => (
              <BrowserPopItem key={s.url} onClick={() => { setServersOpen(false); go(s.url); }}>
                <span className={`bw-dot${editUrl.replace(/\/$/, "") === s.url.replace(/\/$/, "") ? " is-on" : ""}`} />
                <span className="ctx-row__label">{s.label}</span>
                <span className="ctx-row__note pk-tw-host">{hostOf(s.url)}</span>
              </BrowserPopItem>
            ))}
            <div className="ctx-sep" />
            {addingServer ? (
              <div className="pk-tw-pop__search" onMouseDown={(e) => e.stopPropagation()}>
                <label className="pk-search">
                  <Server size={13} />
                  <input autoFocus value={serverDraft} placeholder="localhost:3000" spellCheck={false}
                    onChange={(e) => setServerDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") { e.preventDefault(); addServer(); }
                      else if (e.key === "Escape") { claimEscape(e.nativeEvent); setAddingServer(false); }
                    }} />
                </label>
              </div>
            ) : (
              <BrowserPopItem onClick={() => { setAddingServer(true); setServerDraft(""); }}>
                <span className="ctx-row__label">Add server</span>
              </BrowserPopItem>
            )}
          </BrowserPopover>
        )}

        {/* The menu, as Claude's: the page, how it is shown, the dev servers, settings, and clearing data */}
        {menuOpen && (
          <BrowserPopover right={6}>
            {menuPage === "viewport" ? (
              <>
                <BrowserPopItem onClick={() => setMenuPage("main")}><ChevronLeft size={14} /><span className="ctx-row__label">Viewport</span></BrowserPopItem>
                <div className="ctx-sep" />
                {VIEWPORTS.map((v) => (
                  <BrowserPopItem key={v.id} onClick={() => { setViewport(v.id); setMenuOpen(false); }}>
                    <span className="ctx-row__label">{v.label}</span>
                    {v.size && <span className="ctx-row__note">{v.size}</span>}
                    {viewport === v.id && <Check size={14} className="ctx-row__tick" />}
                  </BrowserPopItem>
                ))}
              </>
            ) : menuPage === "settings" ? (
              <>
                <BrowserPopItem onClick={() => setMenuPage("main")}><ChevronLeft size={14} /><span className="ctx-row__label">More settings</span></BrowserPopItem>
                <div className="ctx-sep" />
                <button
                  type="button" role="switch" aria-checked={showBookmarkBar} className="ctx-row"
                  onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }}
                  onClick={() => setShowBookmarkBar((v) => { const nv = !v; try { localStorage.setItem("fleet:browser-bookmark-bar", nv ? "1" : "0"); } catch { /* ignore */ } return nv; })}
                >
                  <span className="ctx-row__label">Show bookmark bar</span>
                  <span className={`pk-tw-switch${showBookmarkBar ? " is-on" : ""}`} aria-hidden />
                </button>
                <BrowserPopItem disabled={!active} onClick={() => { setMenuOpen(false); void tauriInvoke("browser_embed_devtools"); }}>
                  <span className="ctx-row__label">Developer tools</span>
                </BrowserPopItem>
                <BrowserPopItem onClick={() => { setMenuOpen(false); setHistory([]); }}>
                  <span className="ctx-row__label">Clear history</span>
                </BrowserPopItem>
                <BrowserPopItem onClick={() => { setMenuOpen(false); requestClose?.("browser"); }}>
                  <span className="ctx-row__label">Close browser</span>
                </BrowserPopItem>
              </>
            ) : (
              <>
                <BrowserPopItem disabled={!editUrl} onClick={() => { setMenuOpen(false); if (editUrl) void navigator.clipboard?.writeText(editUrl); }}>
                  <span className="ctx-row__label">Copy link</span>
                </BrowserPopItem>
                <BrowserPopItem disabled={!active} onClick={() => { setMenuOpen(false); void savePng(); }}>
                  <span className="ctx-row__label">Save screenshot</span>
                </BrowserPopItem>
                <BrowserPopItem disabled={!editUrl} onClick={() => { setMenuOpen(false); if (editUrl) openExternalUrl(editUrl); }}>
                  <span className="ctx-row__label">Open in your browser</span>
                </BrowserPopItem>
                <BrowserPopItem disabled={!active} onClick={() => { setMenuOpen(false); if (activeRef.current) void tauriInvoke("browser_embed_nav", { action: "reload" }); }}>
                  <span className="ctx-row__label">Hard Reload</span>
                </BrowserPopItem>
                <div className="ctx-sep" />
                <BrowserPopItem onClick={() => setMenuPage("viewport")}>
                  <span className="ctx-row__label">Viewport</span>
                  <span className="ctx-row__note">{VIEWPORTS.find((v) => v.id === viewport)?.label}</span>
                  <ChevronRight size={14} className="ctx-row__chev" />
                </BrowserPopItem>
                <BrowserPopItem onClick={() => { setMenuOpen(false); useAppStore.getState().addWorkspaceView("terminal"); }}>
                  <span className="ctx-row__label">Show dev server logs</span>
                </BrowserPopItem>
                <BrowserPopItem onClick={() => setMenuPage("settings")}>
                  <span className="ctx-row__label">More settings</span>
                  <ChevronRight size={14} className="ctx-row__chev" />
                </BrowserPopItem>
                <div className="ctx-sep" />
                <button type="button" className="ctx-row is-danger" disabled={!active}
                  onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }}
                  onClick={() => { setMenuOpen(false); void tauriInvoke("browser_embed_clear_data"); }}>
                  <span className="ctx-row__label">Clear browsing data</span>
                </button>
              </>
            )}
          </BrowserPopover>
        )}

        {/* Select mode (the chevron beside Select) */}
        {modeOpen && (
          <BrowserPopover right={70}>
            {SELECT_MODES.map((m) => (
              <BrowserPopItem key={m} onClick={() => applyMode(m)}>
                <span className="pk-tw-tick">{m === selectMode && <Check size={13} />}</span>
                <span className="ctx-row__label">{selectModeMenuLabel(m)}</span>
              </BrowserPopItem>
            ))}
          </BrowserPopover>
        )}
      </div>

      {showBookmarkBar && (
        <div className="pk-tw-bmbar">
          {bookmarks.length === 0
            ? <span className="pk-tw-bmbar__empty">No bookmarks yet — click the ☆ to add this page</span>
            : bookmarks.map((u, i) => (
              <button type="button" key={`bb-${i}-${u}`} title={u} onClick={() => go(u)} onMouseDown={(e) => e.stopPropagation()} className="pk-tw-bm">
                <Globe size={12} /><span>{hostOf(u)}</span>
              </button>
            ))}
        </div>
      )}

      {active && err && <div role="alert" className="pk-tw-err">{err}</div>}
      {notice && (
        <div className="bw-notice" role="status">
          <span>{notice.text}</span>
          {notice.path && <button type="button" className="bw-notice__btn" onClick={() => void window.electronAPI?.showItemInFolder?.(notice.path!)}>Show in Finder</button>}
        </div>
      )}

      {/* The page area: the native webview is laid over the measured slot. A viewport other than Responsive
          sets the slot's width (a phone's, a tablet's, a desktop's), centred on a quiet backdrop. */}
      <div className={`bw-stage${viewport !== "responsive" ? " is-sized" : ""}`}>
        <div ref={slotRef} className="bw-slot" style={{ width: VIEWPORTS.find((v) => v.id === viewport)?.width ?? "100%" }}>
          {freeze && !markFrame && <img src={freeze} alt="" className="bw-freeze" draggable={false} />}
          {markFrame && <AnnotateLayer frame={markFrame} tool={markTool} marks={marks} onMarks={setMarks} />}
          {!active && (
            <div className="pk-tw-slot-empty">
              {err ? (
                <PaneEmpty icon={<Globe size={18} />} title="Couldn't open the browser" text={<span className="pk-tw-slot-err">{err}</span>} />
              ) : (
                <PaneEmpty icon={<Globe size={18} />} title="No page open"
                  text={servers.length ? "Open one of your dev servers, or type an address above." : "Type a URL above and press Enter — a real browser loads right here."}
                  action={servers.length ? (
                    <span className="bw-open-servers">
                      {servers.slice(0, 3).map((s) => (
                        <button key={s.url} type="button" className="sd-btn" onClick={() => go(s.url)}>
                          <Server size={13} /> {hostOf(s.url)}
                        </button>
                      ))}
                    </span>
                  ) : undefined} />
              )}
            </div>
          )}
        </div>
      </div>

      {/* While Select is armed, as Claude's: pick an element, or mark the page up with pen, box or text */}
      {(selecting || markFrame) && (
        <div className="bw-selbar" role="toolbar" aria-label="Select and mark up">
          <button type="button" className={`bw-selbar__tool${!markFrame ? " is-on" : ""}`} title="Select an element"
            onClick={() => { if (markFrame) { endMark(); window.setTimeout(() => { if (activeRef.current) { setSelecting(true); void tauriInvoke("browser_embed_set_select", { on: true, mode: selectModeRef.current }); } }, 200); } }}>
            <MousePointer2 size={15} />
          </button>
          <button type="button" className={`bw-selbar__tool${markFrame && markTool === "pen" ? " is-on" : ""}`} title="Draw" onClick={() => startMark("pen")}><Pencil size={15} /></button>
          <button type="button" className={`bw-selbar__tool${markFrame && markTool === "rect" ? " is-on" : ""}`} title="Box" onClick={() => startMark("rect")}><Square size={15} /></button>
          <button type="button" className={`bw-selbar__tool${markFrame && markTool === "text" ? " is-on" : ""}`} title="Text" onClick={() => startMark("text")}><Type size={15} /></button>
          {markFrame ? (
            <>
              <span className="bw-selbar__sep" />
              <button type="button" className="bw-selbar__tool" title="Undo" disabled={!marks.length} onClick={() => setMarks((m) => m.slice(0, -1))}><Undo2 size={15} /></button>
              <button type="button" className="bw-selbar__btn" title="Save to Downloads" onClick={() => void exportMarked(markFrame, marks).then((u) => savePng(u))}>Save</button>
              <button type="button" className="bw-selbar__btn is-primary" onClick={() => void markToChat()}>Add to chat</button>
            </>
          ) : (
            <span className="bw-selbar__hint">
              {selectMode === "ask" ? "Click an element to add it to the chat" : `Each click copies ${selectModeMenuLabel(selectMode).toLowerCase()}`}
            </span>
          )}
          <button type="button" className="bw-selbar__x" title={markFrame ? "Discard" : "Stop selecting"} onClick={toggleSelect}><X size={14} /></button>
        </div>
      )}
    </div>
  );
}

/* Icon button for the browser toolbar: the pane kit's (.pk-btn), lit while
   `active` (an open popover, a bookmarked page, full screen). Stops
   mousedown so a click never arms the pane-drag handle on the bar behind it. */
function BrowserNavBtn({
  title, onClick, disabled, active, children,
}: {
  title: string;
  onClick?: () => void;
  disabled?: boolean;
  active?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      className={`pk-btn${active ? " is-on" : ""}`}
      title={title}
      disabled={disabled}
      onClick={disabled ? undefined : onClick}
      onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }}
    >
      {children}
    </button>
  );
}

/* The address as a person reads it, as Claude shows it: the host, then any path dimmed; no scheme, no trailing slash. */
function UrlText({ url }: { url: string }) {
  let host: string, rest = "";
  try {
    const u = new URL(/^https?:\/\//i.test(url) ? url : "https://" + url);
    host = u.host;
    rest = (u.pathname === "/" ? "" : u.pathname.replace(/\/$/, "")) + u.search + u.hash;
  } catch {
    host = url;
  }
  return (
    <span className="pk-tw-url">
      <span className="pk-tw-url__host">{host}</span>
      {rest && <span className="pk-tw-url__dim">{rest}</span>}
    </span>
  );
}

/* A menu (.ctx-menu) dropping from the browser toolbar (history, overflow,
   select mode) or from under the address field (`suggest`). */
function BrowserPopover({ left, right, suggest, wide, children }: { left?: number; right?: number; suggest?: boolean; wide?: boolean; children: React.ReactNode }) {
  return (
    <div
      onMouseDown={(e) => e.stopPropagation()}
      className={`ctx-menu pk-tw-pop${suggest ? " pk-tw-pop--suggest" : ""}${wide ? " pk-tw-pop--wide" : ""}`}
      style={suggest ? undefined : { left, right }}
    >
      {children}
    </div>
  );
}

function BrowserPopItem({ onClick, disabled, children }: { onClick?: () => void; disabled?: boolean; children: React.ReactNode }) {
  return (
    <button
      type="button"
      className="ctx-row"
      onClick={disabled ? undefined : onClick}
      onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); }}
      disabled={disabled}
    >
      {children}
    </button>
  );
}

// resolveTarget is exported for its unit tests only.
export { BrowserView, BrowserHostOpenContext, resolveTarget };
