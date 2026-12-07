//! The Browser panel: a native child webview inside the main window, its
//! element-select script, and the commands that drive it. setup() in lib.rs
//! uses `read_embedded_page` and `navigate_embedded_page` for the browser
//! bridges.

// ── browser EMBED (native child webview, IN-PANEL) ──────────────────
// A real native WKWebView overlaid INSIDE the main window at the Browser
// panel's rectangle. Same window — no separate OS window. A real (non-
// headless) engine ⇒ sharp on retina, fast, and no bot captcha. The React
// panel reports its slot's logical rect; we position the child webview
// there and keep it in sync on scroll / resize. Login state + a site's
// remembered theme PERSIST across launches via a fixed profile id.
/// The Browser panel's webview label. The vendored runtime builds the webview
/// with this label without Tauri IPC (`IPC_FREE_WEBVIEW_LABEL`, see
/// vendor/tauri-runtime-wry/FLEETIFY_PATCH.md), so the two must stay equal;
/// the startup_window tests check it.
pub(crate) const BROWSER_EMBED_LABEL: &str = "browser-embed";
const BROWSER_EMBED_PROFILE: [u8; 16] = *b"fleetbrowser0001";
// A CURRENT Safari UA so sites (Google) serve their MODERN layout instead of
// the legacy fallback the bare WKWebView UA gets. Kept as Safari (NOT Chrome)
// so it matches the real WKWebView engine — no fingerprint mismatch, no bot
// captcha.
const BROWSER_EMBED_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Safari/605.1.15";
// The content script hands data back to the app (read in on_navigation, never
// via page IPC) by navigating to `https://fleet.internal/<kind>/<payload>`;
// on_navigation matches the host and path exactly (panel_navigation), reads
// the payload, and cancels the navigation. A full navigation reliably fires
// the navigation delegate (WKWebView does NOT fire it for same-document hash
// changes). `.internal` is reserved, so the host is never a real site.
const SENTINEL_HOST: &str = "fleet.internal";
const PICK_PATH: &str = "/pick/";
const META_PATH: &str = "/meta/";
const READ_PATH: &str = "/read/";

/// Whether the user has Select armed in the Browser panel, as the renderer
/// last set it (`browser_embed_set_select`). The panel takes a pick message
/// only while it is, and a picked element or a dismissal turns it off.
static SELECT_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Arms or disarms Select for the panel's navigation handler
/// ([`SELECT_ARMED`]).
fn set_select_armed(on: bool) {
    SELECT_ARMED.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// Whether Select is armed ([`SELECT_ARMED`]).
fn select_armed() -> bool {
    SELECT_ARMED.load(std::sync::atomic::Ordering::SeqCst)
}
// Element-select overlay, injected at document-start on every page. Exposes
// window.__fleetStartSelect(mode)/__fleetStopSelect(); modes are 'ask' (a
// press opens an action box: copy CSS/XPath/HTML, or add the element and an
// optional prompt to the chat, where they wait in the composer for the user
// to send) and 'copy:<kind>' (every press copies that representation and the
// picker stays armed). Picking triggers on
// window-capture pointerdown — see PRESS_EVT inside for why. Right-click in either mode opens a one-off menu
// (ask / copy css / xpath / component / html / text). Every capture carries a
// rich payload (selector, xpath, rect, attrs, curated computed styles,
// React/Vue component + dev source when detectable). Everything posts back
// via the fragment sentinel; {action:"copy"|"dismiss"} messages ride the
// same channel.
// Its first line is the marker the vendored runtime keeps it by: the panel
// gets no Tauri initialization scripts, only the app's marked ones
// (`IPC_FREE_SCRIPT_MARKER`).
pub(crate) const SELECT_JS: &str = r#"/* fleetify:browser-embed */
(function () {
  if (window.__fleetSelInit) return; window.__fleetSelInit = true;
  var active = false, mode = 'ask', box = null, last = null, promptHost = null, menuHost = null, bubbleHost = null, swallowClick = false, promptKey = null, cursorStyle = null;
  // Where the pointer last pressed or moved, for the bubble a failed copy shows.
  var lastX = 20, lastY = 20;
  // Press beats click: pages like YouTube and Google sign-in install their
  // own document-level delegation long before the user arms Select, and
  // same-node capture listeners run in registration order — a late
  // document-level click listener loses that race (stopImmediatePropagation
  // in their handlers kills it outright). Window capture runs before any
  // document listener regardless of when it registered, and reacting on the
  // press also survives pages that re-render on mousedown.
  var PRESS_EVT = window.PointerEvent ? 'pointerdown' : 'mousedown';
  // Force the crosshair on EVERY element while picking: body.style.cursor
  // alone loses to any element's own cursor CSS (links, buttons, :hover
  // rules). Our box/menu live in shadow roots, which document styles never
  // reach, so they keep their normal cursors. The body fallback below stays
  // for pages whose CSP blocks injected <style> elements.
  function applyCursor() {
    if (cursorStyle) return;
    try {
      cursorStyle = document.createElement('style');
      cursorStyle.textContent = '*, *:hover { cursor: crosshair !important; }';
      (document.head || document.documentElement).appendChild(cursorStyle);
    } catch (_) { cursorStyle = null; }
  }
  function clearCursor() {
    if (cursorStyle) { try { cursorStyle.remove(); } catch (_) {} cursorStyle = null; }
  }
  function ensureBox() {
    if (box) return box;
    box = document.createElement('div');
    box.style.cssText = 'position:fixed;z-index:2147483647;pointer-events:none;border:2px solid #4c8dff;background:rgba(76,141,255,0.18);border-radius:3px;transition:left .08s ease,top .08s ease,width .08s ease,height .08s ease;display:none;left:0;top:0;width:0;height:0;box-shadow:0 0 0 1px rgba(76,141,255,0.5);';
    (document.documentElement || document.body).appendChild(box);
    return box;
  }
  function cssPath(el) {
    if (!el) return '';
    if (el.id) return '#' + el.id;
    var parts = [];
    while (el && el.nodeType === 1 && parts.length < 5) {
      var sel = el.nodeName.toLowerCase();
      if (el.className && typeof el.className === 'string') {
        var c = el.className.trim().split(/\s+/).slice(0, 2).join('.');
        if (c) sel += '.' + c;
      }
      var p = el.parentNode;
      if (p && p.children) {
        var sibs = Array.prototype.filter.call(p.children, function (s) { return s.nodeName === el.nodeName; });
        if (sibs.length > 1) sel += ':nth-of-type(' + (sibs.indexOf(el) + 1) + ')';
      }
      parts.unshift(sel);
      el = el.parentNode;
    }
    return parts.join(' > ');
  }
  function xPath(el) {
    if (!el || el.nodeType !== 1) return '';
    var parts = [], anchored = false;
    while (el && el.nodeType === 1) {
      if (el.id) { parts.unshift('*[@id="' + el.id + '"]'); anchored = true; break; }
      var idx = 1, sib = el.previousElementSibling;
      while (sib) { if (sib.nodeName === el.nodeName) idx++; sib = sib.previousElementSibling; }
      parts.unshift(el.nodeName.toLowerCase() + '[' + idx + ']');
      el = el.parentElement;
    }
    return (anchored ? '//' : '/') + parts.join('/');
  }
  function attrInfo(el) {
    try {
      var out = {}, keep = ['id', 'class', 'data-testid', 'aria-label', 'role', 'name', 'type', 'placeholder', 'href', 'src', 'alt', 'title', 'for'];
      for (var i = 0; i < keep.length; i++) {
        var v = el.getAttribute && el.getAttribute(keep[i]);
        if (v) out[keep[i]] = String(v).slice(0, 200);
      }
      if (el.tagName === 'INPUT' && el.type !== 'password' && el.value) out.value = String(el.value).slice(0, 120);
      return out;
    } catch (_) { return null; }
  }
  // Curated computed styles — the ones that explain how the element looks.
  // Defaults are filtered so a plain <div> contributes almost nothing.
  function styleInfo(el) {
    try {
      var cs = getComputedStyle(el), out = {};
      var keys = ['display', 'position', 'width', 'height', 'padding', 'margin', 'color', 'background-color', 'font-size', 'font-weight', 'line-height', 'text-align', 'border', 'border-radius', 'gap', 'flex-direction', 'justify-content', 'align-items', 'opacity', 'overflow', 'z-index'];
      for (var i = 0; i < keys.length; i++) {
        var v = cs.getPropertyValue(keys[i]);
        if (!v || v === 'auto' || v === 'normal' || v === 'none' || v === 'visible' || v === 'static' || v === 'stretch' || v === '1' || v === '0px' || v === 'rgba(0, 0, 0, 0)' || v.indexOf('0px none') === 0 || v.indexOf('0px 0px') === 0) continue;
        out[keys[i]] = v;
      }
      return out;
    } catch (_) { return null; }
  }
  // Framework sniffing, best effort and dev-leaning: React fibers hang off a
  // __reactFiber$ key on the DOM node (component names survive any build that
  // keeps function names; file:line only in dev via _debugSource); Vue 3
  // exposes __vueParentComponent. Never throws on plain pages — every miss
  // just returns null and the payload stays selector-only.
  function frameworkInfo(el) {
    try {
      var node = el, key = null, hop = 0, k;
      while (node && hop < 4 && !key) {
        for (k in node) { if (k.indexOf('__reactFiber$') === 0) { key = k; break; } }
        if (!key) { node = node.parentElement; hop++; }
      }
      if (key) {
        var f = node[key], names = [], src = null, guard = 0, t, n, s, fn, i2;
        while (f && guard < 60) {
          t = f.type; n = null;
          if (typeof t === 'function') n = t.displayName || t.name || null;
          else if (t && typeof t === 'object') n = t.displayName || (t.render && (t.render.displayName || t.render.name)) || null;
          if (n && n !== 'Fragment' && names.indexOf(n) < 0 && names.length < 6) names.push(n);
          if (!src && f._debugSource) {
            s = f._debugSource; fn = String(s.fileName || '').replace(/\\/g, '/');
            i2 = fn.indexOf('/src/');
            if (i2 >= 0) fn = fn.slice(i2 + 1);
            src = fn + (s.lineNumber ? ':' + s.lineNumber : '');
          }
          f = f.return; guard++;
        }
        if (names.length || src) return { component: names[0] || null, tree: names, source: src };
      }
      var v = el.__vueParentComponent || (el.parentElement && el.parentElement.__vueParentComponent);
      if (v) {
        var vn = [], c = v, g = 0, ty, n2, vsrc = null;
        while (c && g < 10) {
          ty = c.type || {}; n2 = ty.name || ty.__name || null;
          if (n2 && vn.indexOf(n2) < 0 && vn.length < 6) vn.push(n2);
          if (!vsrc && ty.__file) vsrc = ty.__file;
          c = c.parent; g++;
        }
        if (vn.length || vsrc) return { component: vn[0] || null, tree: vn, source: vsrc };
      }
    } catch (_) {}
    return null;
  }
  function buildInfo(el) {
    var r = el ? el.getBoundingClientRect() : { left: 0, top: 0, width: 0, height: 0 };
    var info = {
      selector: cssPath(el),
      xpath: xPath(el),
      tag: el ? el.nodeName.toLowerCase() : '',
      text: el ? (el.innerText || el.textContent || '').trim().slice(0, 2000) : '',
      url: location.href, t: Date.now(),
      rect: { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) },
      html: el ? String(el.outerHTML || '').slice(0, 1500) : ''
    };
    if (el) {
      var a = attrInfo(el); if (a && Object.keys(a).length) info.attrs = a;
      var st = styleInfo(el); if (st && Object.keys(st).length) info.styles = st;
      var fw = frameworkInfo(el);
      if (fw) {
        if (fw.component) info.component = fw.component;
        if (fw.tree && fw.tree.length) info.componentTree = fw.tree;
        if (fw.source) info.source = fw.source;
      }
    }
    return info;
  }
  function highlightEl(el) {
    var r = el.getBoundingClientRect(), b = ensureBox();
    b.style.display = 'block';
    b.style.left = r.left + 'px'; b.style.top = r.top + 'px';
    b.style.width = r.width + 'px'; b.style.height = r.height + 'px';
  }
  function onMove(e) {
    if (!active) return;
    lastX = e.clientX; lastY = e.clientY;
    var el = document.elementFromPoint(e.clientX, e.clientY);
    if (!el || el === last) return;
    if (el === menuHost || el === promptHost || el === bubbleHost) return;
    last = el;
    highlightEl(el);
  }
  function send(info) {
    try { location.href = 'https://fleet.internal/pick/' + encodeURIComponent(JSON.stringify(info)); } catch (_) {}
  }
  var KIND_LABEL = { css: 'CSS selector', xpath: 'XPath', component: 'component', html: 'HTML', text: 'text' };
  function copyValue(kind, info, el) {
    if (kind === 'css') return info.selector;
    if (kind === 'xpath') return info.xpath;
    if (kind === 'html') return String((el && el.outerHTML) || info.html || '').slice(0, 20000);
    if (kind === 'text') return info.text || '';
    if (kind === 'component') {
      if (info.source) return info.source;
      var t = (info.componentTree || []).slice();
      t.reverse();
      return t.join(' > ');
    }
    return '';
  }
  function hideBubble() {
    if (bubbleHost) { try { bubbleHost.remove(); } catch (_) {} bubbleHost = null; }
  }
  // Cursor-anchored toast for the box-less copy paths (copy mode + the
  // right-click menu) — confirmation without opening any UI.
  function showBubble(x, y, label) {
    hideBubble();
    bubbleHost = document.createElement('div');
    bubbleHost.style.cssText = 'position:fixed;z-index:2147483647;left:0;top:0;width:0;height:0;';
    (document.documentElement || document.body).appendChild(bubbleHost);
    var root = bubbleHost.attachShadow ? bubbleHost.attachShadow({ mode: 'open' }) : bubbleHost;
    var b = document.createElement('div');
    var left = Math.max(8, Math.min(x + 12, window.innerWidth - 180));
    var top = Math.max(8, y - 34);
    b.setAttribute('style', 'position:fixed;left:' + left + 'px;top:' + top + 'px;max-width:300px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font:11.5px -apple-system,BlinkMacSystemFont,Inter,system-ui,sans-serif;background:#1c1c1c;color:#d9d9d9;border:1px solid #3a3a3a;border-radius:7px;padding:5px 9px;box-shadow:0 6px 20px rgba(0,0,0,0.4);opacity:1;transition:opacity .25s ease .8s;');
    b.textContent = label;
    root.appendChild(b);
    setTimeout(function () { try { b.style.opacity = '0'; } catch (_) {} }, 30);
    setTimeout(hideBubble, 1200);
  }
  // Copy in THIS document — it owns the OS focus and the user gesture while
  // the user interacts with the embedded page, so the app's document is
  // unfocused and its async Clipboard API would reject (NotAllowedError).
  // Order: sync execCommand inside the gesture (works on any origin, plain
  // http included) → this page's navigator.clipboard (secure contexts) →
  // a caught last-resort message to the app, which takes it only while
  // Select is armed in a copy mode; in ask mode a bubble says the copy
  // failed instead. Returns false when it has already failed.
  function copyFailed(v) {
    if (mode.indexOf('copy:') === 0) { send({ action: 'copy', kind: 'fallback', value: v }); return true; }
    showBubble(lastX, lastY, "Couldn't copy: the page blocks the clipboard");
    return false;
  }
  function copyToClipboard(value) {
    var v = String(value == null ? '' : value);
    var ok = false;
    try {
      var ta = document.createElement('textarea');
      ta.value = v;
      ta.setAttribute('readonly', '');
      ta.style.cssText = 'position:fixed;left:-9999px;top:0;opacity:0;';
      (document.body || document.documentElement).appendChild(ta);
      ta.select();
      ta.setSelectionRange(0, v.length);
      ok = !!(document.execCommand && document.execCommand('copy'));
      ta.remove();
    } catch (_) { ok = false; }
    if (ok) return true;
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(v).catch(function () { copyFailed(v); });
        return true;
      }
    } catch (_) {}
    return copyFailed(v);
  }
  function doCopy(kind, info, el, x, y) {
    lastX = x; lastY = y;
    if (copyToClipboard(String(copyValue(kind, info, el) || ''))) showBubble(x, y, '✓ Copied ' + (KIND_LABEL[kind] || kind));
  }
  function hideMenu() {
    if (menuHost) { try { menuHost.remove(); } catch (_) {} menuHost = null; }
  }
  // Right-click menu: one-off actions at the cursor, independent of the
  // sticky mode. Copy items leave the picker armed.
  function showMenu(info, el, x, y) {
    hideMenu(); hidePrompt();
    menuHost = document.createElement('div');
    menuHost.style.cssText = 'position:fixed;z-index:2147483647;left:0;top:0;width:0;height:0;';
    (document.documentElement || document.body).appendChild(menuHost);
    var root = menuHost.attachShadow ? menuHost.attachShadow({ mode: 'open' }) : menuHost;
    var wrap = document.createElement('div');
    var W = 214;
    var left = Math.max(8, Math.min(x, window.innerWidth - W - 8));
    var top = Math.max(8, Math.min(y, window.innerHeight - 236));
    wrap.setAttribute('style', 'position:fixed;left:' + left + 'px;top:' + top + 'px;width:' + W + 'px;font:12.5px -apple-system,BlinkMacSystemFont,Inter,system-ui,sans-serif;background:#1c1c1c;color:#d9d9d9;border:1px solid #3a3a3a;border-radius:9px;padding:4px;box-shadow:0 10px 30px rgba(0,0,0,0.45);box-sizing:border-box;');
    wrap.addEventListener('mousedown', function (ev) { ev.stopPropagation(); });
    var head = document.createElement('div');
    head.setAttribute('style', 'font:10.5px ui-monospace,SFMono-Regular,Menlo,monospace;color:#4c8dff;padding:4px 8px 6px;border-bottom:1px solid #2c2c2c;margin:0 0 3px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;');
    head.textContent = info.selector || info.tag || 'element';
    wrap.appendChild(head);
    function item(label, fn) {
      var it = document.createElement('button');
      it.textContent = label;
      it.setAttribute('style', 'display:block;width:100%;text-align:left;font:inherit;background:transparent;border:none;color:#d9d9d9;padding:5px 8px;border-radius:6px;cursor:pointer;');
      it.addEventListener('mouseenter', function () { it.style.background = 'rgba(255,255,255,0.07)'; });
      it.addEventListener('mouseleave', function () { it.style.background = 'transparent'; });
      it.addEventListener('click', function (ev) { ev.preventDefault(); ev.stopPropagation(); fn(); });
      wrap.appendChild(it);
    }
    item('Ask about element…', function () {
      hideMenu();
      var rect = el ? el.getBoundingClientRect() : { left: 20, top: 20, bottom: 20 };
      stopPicking(true);
      showPrompt(info, rect, el);
    });
    item('Copy CSS selector', function () { hideMenu(); doCopy('css', info, el, x, y); });
    item('Copy XPath', function () { hideMenu(); doCopy('xpath', info, el, x, y); });
    if (info.component || info.source) item('Copy component', function () { hideMenu(); doCopy('component', info, el, x, y); });
    item('Copy outer HTML', function () { hideMenu(); doCopy('html', info, el, x, y); });
    if (info.text) item('Copy text', function () { hideMenu(); doCopy('text', info, el, x, y); });
    root.appendChild(wrap);
    // No outside-close listener needed: any press outside the menu host is
    // handled by onPress, which closes the menu without picking.
  }
  // Element action box, anchored at the picked element. Lives in a shadow
  // root so the host page's CSS cannot restyle it and ours cannot leak out.
  // It has to be injected INTO the page rather than drawn in the app: the
  // native webview renders above the app's DOM, so a React box at these
  // coordinates would be hidden behind the page. One box, two intents: copy
  // a representation (CSS/XPath/HTML), or add the element, with whatever
  // prompt was typed, to the chat. Adding never sends: the page can reach
  // this box, so the user sends from the app's own composer.
  function hidePrompt() {
    if (promptKey) { document.removeEventListener('keydown', promptKey, true); promptKey = null; }
    if (promptHost) { try { promptHost.remove(); } catch (_) {} promptHost = null; }
  }
  function showPrompt(info, rect, el) {
    hidePrompt();
    promptHost = document.createElement('div');
    promptHost.style.cssText = 'position:fixed;z-index:2147483647;left:0;top:0;width:0;height:0;';
    (document.documentElement || document.body).appendChild(promptHost);
    var root = promptHost.attachShadow ? promptHost.attachShadow({ mode: 'open' }) : promptHost;
    var wrap = document.createElement('div');
    // Clamp into the viewport: an element near the right or bottom edge must
    // not push the composer off-screen.
    var W = 324, H = 128;
    var left = Math.max(8, Math.min(rect.left, window.innerWidth - W - 8));
    var top = rect.bottom + 8;
    if (top + H > window.innerHeight - 8) top = Math.max(8, rect.top - H - 8);
    wrap.setAttribute('style', 'position:fixed;left:' + left + 'px;top:' + top + 'px;width:' + W + 'px;' +
      'font:13px -apple-system,BlinkMacSystemFont,Inter,system-ui,sans-serif;' +
      'background:#1c1c1c;color:#e8e8e8;border:1px solid #3a3a3a;border-radius:10px;' +
      'box-shadow:0 10px 30px rgba(0,0,0,0.45);padding:9px;box-sizing:border-box;');
    var ta = document.createElement('textarea');
    // Add to chat: the element becomes a chip in the composer and the typed
    // prompt, if any, waits in its input.
    function finish() { info.prompt = ta.value.trim(); hidePrompt(); if (box) box.style.display = 'none'; send(info); }
    // Dismissing must also un-arm the app's Select pill — the picking
    // listeners are already gone, so without telling the app the pill would
    // stay lit until the next manual toggle. Idempotent: the document-level
    // Escape below and the textarea's own Escape can both fire for one key.
    function dismiss() {
      if (!promptHost) return;
      hidePrompt(); if (box) box.style.display = 'none';
      try { location.href = 'https://fleet.internal/pick/' + encodeURIComponent(JSON.stringify({ action: 'dismiss' })); } catch (_) {}
    }
    // Box-wide Escape, focus-independent: the picking listeners are gone once
    // the box opens, so without a document-level handler Esc only worked
    // while the textarea kept focus. Removed again in hidePrompt.
    promptKey = function (ev) {
      if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); dismiss(); }
    };
    document.addEventListener('keydown', promptKey, true);
    var head = document.createElement('div');
    head.setAttribute('style', 'display:flex;align-items:center;gap:6px;margin:0 0 6px;');
    var tag = document.createElement('div');
    tag.setAttribute('style', 'flex:1;min-width:0;font:11px ui-monospace,SFMono-Regular,Menlo,monospace;color:#4c8dff;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;');
    tag.textContent = info.selector || info.tag || 'element';
    tag.setAttribute('title', info.selector || '');
    head.appendChild(tag);
    if (info.component) {
      var badge = document.createElement('div');
      badge.setAttribute('style', 'flex-shrink:0;max-width:110px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font:10.5px ui-monospace,SFMono-Regular,Menlo,monospace;color:#9a9a9a;border:1px solid #333;border-radius:4px;padding:1px 5px;');
      badge.textContent = '<' + info.component + '>';
      badge.setAttribute('title', (info.componentTree || []).join(' < ') + (info.source ? '\n' + info.source : ''));
      head.appendChild(badge);
    }
    var closeB = document.createElement('button');
    closeB.textContent = '×';
    closeB.setAttribute('title', 'Dismiss (Esc)');
    closeB.setAttribute('style', 'flex-shrink:0;background:transparent;border:none;color:#8a8a8a;font-size:15px;line-height:1;cursor:pointer;padding:0 2px;');
    closeB.addEventListener('click', dismiss);
    head.appendChild(closeB);
    ta.setAttribute('placeholder', 'Ask about this element…');
    ta.setAttribute('style', 'width:100%;height:44px;resize:none;box-sizing:border-box;background:#111;color:#e8e8e8;' +
      'border:1px solid #333;border-radius:6px;padding:6px 8px;font:inherit;font-size:12.5px;outline:none;');
    var row = document.createElement('div');
    row.setAttribute('style', 'display:flex;align-items:center;gap:4px;margin-top:7px;');
    // Copy buttons copy in-page (see copyToClipboard — the app's document is
    // unfocused while the user is in this webview, so its Clipboard API
    // would reject). The box stays open so copying and asking aren't
    // mutually exclusive; focus returns to the textarea afterwards.
    function mkCopy(label, get, title) {
      var b = document.createElement('button');
      b.textContent = label;
      b.setAttribute('title', title);
      b.setAttribute('style', 'font:inherit;font-size:11px;padding:3px 7px;border-radius:5px;cursor:pointer;background:transparent;color:#9a9a9a;border:1px solid #333;');
      b.addEventListener('click', function () {
        var copied = copyToClipboard(String(get() || ''));
        try { ta.focus(); } catch (_) {}
        b.textContent = copied ? '✓' : '✕';
        setTimeout(function () { b.textContent = label; }, 900);
      });
      return b;
    }
    var copies = document.createElement('div');
    copies.setAttribute('style', 'display:flex;gap:4px;margin-right:auto;');
    copies.appendChild(mkCopy('CSS', function () { return info.selector; }, 'Copy CSS selector'));
    copies.appendChild(mkCopy('XPath', function () { return info.xpath; }, 'Copy XPath'));
    copies.appendChild(mkCopy('HTML', function () { return String((el && el.outerHTML) || info.html || '').slice(0, 20000); }, 'Copy outer HTML'));
    row.appendChild(copies);
    function mkBtn(label, primary) {
      var b = document.createElement('button');
      b.textContent = label;
      b.setAttribute('style', 'font:inherit;font-size:12px;padding:4px 12px;border-radius:6px;cursor:pointer;' +
        (primary ? 'background:#4c8dff;color:#fff;border:1px solid #4c8dff;' : 'background:transparent;color:#aaa;border:1px solid #3a3a3a;'));
      return b;
    }
    // Text labels only, never markup from an HTML string: YouTube and the
    // Google sign-in pages enforce Trusted Types (require-trusted-types-for
    // 'script'), where assigning a plain string as element markup THROWS and
    // the box never appears. Guarded by a test that bans the setter outright.
    var add = mkBtn('Add to chat', true);
    add.setAttribute('title', 'Add the element and your prompt to the chat (Enter)');
    add.addEventListener('click', finish);
    // Enter adds, Shift+Enter is a newline, Escape cancels — the composer
    // convention the rest of the app already uses.
    ta.addEventListener('keydown', function (ev) {
      if (ev.key === 'Enter' && !ev.shiftKey) { ev.preventDefault(); finish(); }
      else if (ev.key === 'Escape') { ev.preventDefault(); dismiss(); }
      ev.stopPropagation();
    }, true);
    // Escape must also work when a copy/action button holds focus.
    wrap.addEventListener('keydown', function (ev) {
      if (ev.key === 'Escape') { ev.preventDefault(); dismiss(); }
      ev.stopPropagation();
    });
    row.appendChild(add);
    wrap.appendChild(head); wrap.appendChild(ta); wrap.appendChild(row);
    root.appendChild(wrap);
    try { ta.focus(); } catch (_) {}
  }
  // The pick trigger (see PRESS_EVT above for why press, why window).
  function onPress(e) {
    if (!active) return;
    // Events over our own shadow hosts (menu / box / toast) retarget to the
    // host — never treat them as page picks, and never swallow their input.
    if (e.target === menuHost || e.target === promptHost || e.target === bubbleHost) return;
    if (typeof e.button === 'number' && e.button !== 0) return;
    e.preventDefault();
    if (e.stopImmediatePropagation) e.stopImmediatePropagation(); else e.stopPropagation();
    // Eat the click this press composes so the page never acts on a pick.
    swallowClick = true;
    // A press outside the open right-click menu closes it without picking.
    if (menuHost) { hideMenu(); return; }
    // A page-specific throw anywhere below would otherwise die silently and
    // read as "clicking does nothing" — surface it to the app's log instead.
    try {
      var el = document.elementFromPoint(e.clientX, e.clientY) || last;
      var info = buildInfo(el);
      if (mode !== 'ask') {
        var kind = mode.slice(5);
        if (kind === 'component' && !info.component && !info.source) {
          copyToClipboard(info.selector);
          showBubble(e.clientX, e.clientY, 'No component — copied CSS selector');
        } else {
          doCopy(kind, info, el, e.clientX, e.clientY);
        }
        return; // stay armed — copy mode is for collecting several in a row
      }
      var rect = el ? el.getBoundingClientRect() : { left: 20, top: 20, bottom: 20 };
      // Keep the highlight up so the user can still see what they picked
      // while typing; only the picking listeners go away.
      stopPicking(true);
      showPrompt(info, rect, el);
    } catch (err) {
      send({ action: 'error', message: 'pick failed: ' + String((err && err.message) || err) });
    }
  }
  // Permanent window-capture click swallower: consumes the click composed
  // from a handled press — including the one trailing an ask-pick, which
  // arrives after picking already stopped. No-ops whenever idle.
  function onClickSwallow(e) {
    if (!active && !swallowClick) return;
    if (e.target === menuHost || e.target === promptHost || e.target === bubbleHost) return;
    swallowClick = false;
    e.preventDefault();
    if (e.stopImmediatePropagation) e.stopImmediatePropagation(); else e.stopPropagation();
  }
  window.addEventListener('click', onClickSwallow, true);
  function onContext(e) {
    if (!active) return;
    e.preventDefault(); e.stopPropagation();
    if (e.target === menuHost || e.target === promptHost || e.target === bubbleHost) return;
    try {
      var el = document.elementFromPoint(e.clientX, e.clientY);
      if (!el) return;
      last = el;
      highlightEl(el);
      showMenu(buildInfo(el), el, e.clientX, e.clientY);
    } catch (err) {
      send({ action: 'error', message: 'menu failed: ' + String((err && err.message) || err) });
    }
  }
  function onKey(e) {
    if (!active) return;
    if (e.key !== 'Escape') return;
    e.preventDefault(); e.stopPropagation();
    if (menuHost) { hideMenu(); return; }
    stop();
    // Un-arm the app's Select pill too — the listeners are already gone.
    send({ action: 'dismiss' });
  }
  function start(m) {
    // Mode is applied even when already active — the app live-switches by
    // re-invoking with the new mode.
    mode = typeof m === 'string' && m ? m : 'ask';
    if (active) return;
    active = true;
    hidePrompt(); hideMenu();
    window.addEventListener(PRESS_EVT, onPress, true);
    window.addEventListener('mousemove', onMove, true);
    window.addEventListener('contextmenu', onContext, true);
    window.addEventListener('keydown', onKey, true);
    applyCursor();
    if (document.body) document.body.style.cursor = 'crosshair';
  }
  function stopPicking(keepHighlight) {
    active = false; last = null;
    hideMenu();
    clearCursor();
    window.removeEventListener(PRESS_EVT, onPress, true);
    window.removeEventListener('mousemove', onMove, true);
    window.removeEventListener('contextmenu', onContext, true);
    window.removeEventListener('keydown', onKey, true);
    if (box && !keepHighlight) box.style.display = 'none';
    if (document.body) document.body.style.cursor = '';
  }
  function stop() { stopPicking(false); hidePrompt(); hideMenu(); hideBubble(); }
  window.__fleetStartSelect = start;
  window.__fleetStopSelect = stop;
  var metaSent = false;
  function postMeta() {
    if (metaSent) return; metaSent = true;
    try {
      var link = document.querySelector('link[rel~="icon"], link[rel="shortcut icon"], link[rel="apple-touch-icon"]');
      var icon = (link && link.href) || (location.origin && location.origin !== 'null' ? location.origin + '/favicon.ico' : '');
      location.href = 'https://fleet.internal/meta/' + encodeURIComponent(JSON.stringify({ title: document.title || '', url: location.href, icon: icon }));
    } catch (e) {}
  }
  if (document.readyState === 'complete') postMeta();
  else window.addEventListener('load', postMeta);
})();"#;

/// What the Browser panel's navigation handler does with a navigation.
#[derive(Debug, PartialEq, Eq)]
enum PanelNavigation {
    /// Let it load.
    Load,
    /// Cancel it.
    Refuse,
    /// Cancel it, and hand `payload` to the app as `event`. `ends_pick`: the
    /// message is a picked element or a dismissal, after which Select is off.
    Message {
        event: &'static str,
        payload: String,
        ends_pick: bool,
    },
}

/// Whether a pick message (its URL-encoded JSON `payload`) ends the pick: a
/// picked element or a dismissal does, a copy or an error report doesn't.
/// An unreadable one doesn't either; the renderer drops it.
fn pick_ends_selection(payload: &str) -> bool {
    let Ok(json) = percent_encoding::percent_decode_str(payload).decode_utf8() else {
        return false;
    };
    let Ok(message) = serde_json::from_str::<serde_json::Value>(&json) else {
        return false;
    };
    message.is_object()
        && !matches!(
            message.get("action").and_then(|a| a.as_str()),
            Some("copy" | "error")
        )
}

/// The URL a `browser_embed_*` command, or the agent's `navigate`, asked the
/// panel to open, once the browser URL policy allows it
/// (`fleetify_backend::services::browser_url`).
fn embed_url(raw: &str) -> Result<tauri::Url, String> {
    fleetify_backend::services::browser_url::check_open(raw).map_err(|refusal| refusal.to_string())
}

/// What the Browser panel does with a navigation to `url`, with Select armed
/// or not (`select_armed`).
///
/// A navigation to the sentinel host is always cancelled. It is a message
/// only when it is exactly `https://fleet.internal/<kind>/<payload>`, and a
/// pick message only while Select is armed. The page can navigate there too,
/// so a pick is trusted no further than the composer it is staged in. The
/// handler can't tell the page from its frames, so that isn't checked.
fn panel_navigation(url: &tauri::Url, select_armed: bool) -> PanelNavigation {
    if url.host_str() == Some(SENTINEL_HOST) {
        let exact = url.scheme() == "https" && url.port().is_none();
        let path = url.path();
        let message =
            |event: &'static str, payload: &str, ends_pick: bool| PanelNavigation::Message {
                event,
                payload: payload.to_string(),
                ends_pick,
            };
        return match (exact, path) {
            (true, p) if p.starts_with(PICK_PATH) && select_armed => {
                let payload = &p[PICK_PATH.len()..];
                message("browser-embed:pick", payload, pick_ends_selection(payload))
            }
            (true, p) if p.starts_with(META_PATH) => {
                message("browser-embed:meta", &p[META_PATH.len()..], false)
            }
            (true, p) if p.starts_with(READ_PATH) => {
                message("browser-embed:read", &p[READ_PATH.len()..], false)
            }
            _ => PanelNavigation::Refuse,
        };
    }
    // Everything else follows the browser URL policy. The handler also sees
    // the page's frames on macOS and Linux and can't tell them apart, which
    // is why the page variant lets the documents frames use through.
    match fleetify_backend::services::browser_url::check_page_navigation(url) {
        Ok(()) => PanelNavigation::Load,
        Err(refusal) => {
            tracing::warn!(target: "browser", %refusal, "the Browser panel refused a navigation");
            PanelNavigation::Refuse
        }
    }
}

/// The Browser panel's webview for `url`, with Select disarmed: what
/// `browser_embed_create` adds to the main window. `emit` hands a message
/// from the content script to the app as an event; `on_url` gets each
/// loaded page's URL.
fn new_panel<R: tauri::Runtime>(
    url: tauri::Url,
    emit: impl Fn(&'static str, String) + Send + 'static,
    on_url: impl Fn(String) + Send + Sync + 'static,
) -> tauri::webview::WebviewBuilder<R> {
    // A new panel starts with Select off.
    set_select_armed(false);
    tauri::webview::WebviewBuilder::new(BROWSER_EMBED_LABEL, tauri::WebviewUrl::External(url))
        .data_store_identifier(BROWSER_EMBED_PROFILE)
        .user_agent(BROWSER_EMBED_UA)
        // Element-select content script (see SELECT_JS). Runs at document
        // start on every page; the picked element is handed back via a URL
        // fragment sentinel which we read in on_navigation below. It is the
        // only script this webview gets: the vendored runtime gives it no
        // Tauri IPC (see BROWSER_EMBED_LABEL).
        .initialization_script(SELECT_JS)
        .on_navigation(move |url| handle_panel_navigation(url, &emit))
        .on_page_load(move |wv, _payload| {
            if let Ok(u) = wv.url() {
                // Strip our internal sentinel fragments so they never reach the
                // URL bar / history / agent-browser mirror.
                let mut s = u.to_string();
                if let Some(i) = s.find("#__fleet") {
                    s.truncate(i);
                }
                on_url(s);
            }
        })
}

/// The panel's navigation handler: whether `url` loads. The content script
/// hands data back by NAVIGATING to a sentinel host; we read it here, hand
/// it on through `emit` and CANCEL the navigation, so the page never
/// actually changes. A full navigation reliably fires this delegate —
/// same-document hash changes do NOT on WKWebView. It reads the armed state
/// ([`select_armed`]), and a picked element or a dismissal disarms it.
fn handle_panel_navigation(url: &tauri::Url, emit: &dyn Fn(&'static str, String)) -> bool {
    match panel_navigation(url, select_armed()) {
        PanelNavigation::Load => true,
        PanelNavigation::Refuse => false,
        PanelNavigation::Message {
            event,
            payload,
            ends_pick,
        } => {
            if ends_pick {
                set_select_armed(false);
            }
            emit(event, payload);
            false
        }
    }
}

/// Arms Select in `mode`, or disarms it, and the page script that does the
/// same in the panel: what `browser_embed_set_select` evaluates there. The
/// mode is interpolated into that script, so only the known modes pass;
/// anything else is `ask`.
fn apply_select(on: bool, mode: Option<&str>) -> String {
    set_select_armed(on);
    if on {
        let mode = match mode {
            Some("copy:css") => "copy:css",
            Some("copy:xpath") => "copy:xpath",
            Some("copy:component") => "copy:component",
            Some("copy:html") => "copy:html",
            Some("copy:text") => "copy:text",
            _ => "ask",
        };
        format!("window.__fleetStartSelect && window.__fleetStartSelect('{mode}')")
    } else {
        "window.__fleetStopSelect && window.__fleetStopSelect()".to_string()
    }
}

/// Disarms Select for a panel that is closing: what `browser_embed_close`
/// does first.
fn panel_closing() {
    set_select_armed(false);
}

#[tauri::command]
pub async fn browser_embed_create(
    app: tauri::AppHandle,
    url: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> serde_json::Value {
    use tauri::{Emitter, LogicalPosition, LogicalSize, Manager};
    let pos = LogicalPosition::new(x, y);
    let size = LogicalSize::new(width.max(1.0), height.max(1.0));
    let parsed = match embed_url(&url) {
        Ok(u) => u,
        Err(error) => return serde_json::json!({ "ok": false, "error": error }),
    };
    // Reuse if already present → just navigate + reposition.
    if let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) {
        let _ = wv.navigate(parsed);
        let _ = wv.set_position(pos);
        let _ = wv.set_size(size);
        return serde_json::json!({ "ok": true, "reused": true });
    }
    let window = match app.get_window("main") {
        Some(w) => w,
        None => return serde_json::json!({ "ok": false, "error": "no main window" }),
    };
    let app_nav = app.clone();
    let app_pick = app.clone();
    let builder = new_panel(
        parsed,
        move |event, payload| {
            let _ = app_pick.emit(event, payload);
        },
        move |url| {
            let _ = app_nav.emit("browser-embed:url", url);
        },
    );
    match window.add_child(builder, pos, size) {
        Ok(_) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "error": format!("add_child: {e}") }),
    }
}

#[tauri::command]
pub async fn browser_embed_navigate(app: tauri::AppHandle, url: String) -> serde_json::Value {
    use tauri::Manager;
    if let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) {
        match embed_url(&url) {
            Ok(u) => {
                let _ = wv.navigate(u);
                serde_json::json!({ "ok": true })
            }
            Err(error) => serde_json::json!({ "ok": false, "error": error }),
        }
    } else {
        serde_json::json!({ "ok": false, "error": "no embed webview" })
    }
}

/// The app's own loopback ports (the backend's, and in a debug build the dev
/// server's), which the browser URL policy refuses. The renderer's copy of
/// the policy (ui/src/lib/browser-url.ts) asks for them: in a debug build the
/// app loads from the dev server, so its own origin doesn't show the
/// backend's port.
#[tauri::command]
pub fn browser_url_app_ports() -> Vec<u16> {
    fleetify_backend::services::browser_url::app_ports()
}

#[tauri::command]
pub async fn browser_embed_set_bounds(
    app: tauri::AppHandle,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> serde_json::Value {
    use tauri::{LogicalPosition, LogicalSize, Manager};
    if let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) {
        // One set_bounds instead of set_position + set_size: each message is
        // a full webview relayout on Linux (GTK allocate cascade), and the
        // renderer pushes bounds from a per-frame loop while the panel
        // resizes — the pair doubled that cost for no benefit.
        let _ = wv.set_bounds(tauri::Rect {
            position: LogicalPosition::new(x, y).into(),
            size: LogicalSize::new(width.max(1.0), height.max(1.0)).into(),
        });
    }
    serde_json::json!({ "ok": true })
}

/// Read the OPEN panel page's rendered text straight from the native webview —
/// the exact page the user sees (a real browser engine, so it has whatever the
/// user loaded). Returns None if no page is open or it doesn't answer in time.
/// The backend's `read_page` calls this (via `set_embedded_reader`) so the
/// agent reads what's actually on screen, not the separate headless CDP page.
pub async fn read_embedded_page(
    app: tauri::AppHandle,
) -> Option<fleetify_backend::services::browser::EmbeddedPage> {
    use base64::Engine as _;
    use tauri::{Listener, Manager};
    let wv = app.get_webview(BROWSER_EMBED_LABEL)?;
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let tx = std::sync::Mutex::new(Some(tx));
    let id = app.once("browser-embed:read", move |event| {
        if let Ok(mut g) = tx.lock() {
            if let Some(tx) = g.take() {
                let _ = tx.send(event.payload().to_string());
            }
        }
    });
    // Capture innerText, UTF-8-safe + URL-safe base64 it (btoa alone chokes on
    // non-Latin1 like Chinese; +/ would get mangled in a URL fragment), and
    // hand it back through the swallowed-hash channel read in on_navigation.
    let js = "(function(){try{var t=document.body?(document.body.innerText||''):'';\
var d={url:location.href,title:document.title||'',text:t.slice(0,30000)};\
var b=btoa(unescape(encodeURIComponent(JSON.stringify(d)))).replace(/\\+/g,'-').replace(/\\//g,'_');\
location.href='https://fleet.internal/read/'+b;\
}catch(e){}})()";
    if wv.eval(js).is_err() {
        app.unlisten(id);
        return None;
    }
    let payload = match tokio::time::timeout(std::time::Duration::from_secs(4), rx).await {
        Ok(Ok(p)) => p,
        _ => {
            app.unlisten(id);
            return None;
        }
    };
    app.unlisten(id);
    // event.payload() is the emitted value JSON-serialized → a quoted string.
    let b64: String = serde_json::from_str(&payload).unwrap_or(payload);
    let bytes = base64::engine::general_purpose::URL_SAFE
        .decode(b64.trim())
        .ok()?;
    let json = String::from_utf8(bytes).ok()?;
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    Some(fleetify_backend::services::browser::EmbeddedPage {
        url: v
            .get("url")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string(),
        title: v
            .get("title")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string(),
        text: v
            .get("text")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string(),
    })
}

/// Navigate the OPEN panel webview and wait for it to load — lets the agent's
/// `navigate` browse like the user (real engine, no WAF block). Returns the
/// loaded URL + title, or None if no page is open / it doesn't load in time.
pub async fn navigate_embedded_page(
    app: tauri::AppHandle,
    url: String,
) -> Option<(String, String)> {
    use tauri::{Listener, Manager};
    // The backend checked it already; the panel checks what it opens itself.
    let parsed = embed_url(&url).ok()?;
    let wv = app.get_webview(BROWSER_EMBED_LABEL)?;
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let tx = std::sync::Mutex::new(Some(tx));
    let id = app.once("browser-embed:url", move |event| {
        if let Ok(mut g) = tx.lock() {
            if let Some(tx) = g.take() {
                let _ = tx.send(event.payload().to_string());
            }
        }
    });
    if wv.navigate(parsed).is_err() {
        app.unlisten(id);
        return None;
    }
    let loaded = tokio::time::timeout(std::time::Duration::from_secs(8), rx)
        .await
        .ok()
        .and_then(|r| r.ok());
    app.unlisten(id);
    // The browser-embed:url payload is a JSON-serialized string.
    let loaded_url = loaded
        .and_then(|p| serde_json::from_str::<String>(&p).ok())
        .unwrap_or(url);
    // Give late-rendering pages a moment before a follow-up read.
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    Some((loaded_url, String::new()))
}

#[tauri::command]
pub async fn browser_embed_set_select(
    app: tauri::AppHandle,
    on: bool,
    mode: Option<String>,
) -> serde_json::Value {
    use tauri::Manager;
    let js = apply_select(on, mode.as_deref());
    if let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) {
        let _ = wv.eval(&js);
    }
    serde_json::json!({ "ok": true })
}

/// Browser history / reload controls. `action` ∈ "back" | "forward" |
/// "reload". Driven through the page's own history so it works across origins
/// (the webview's session history list).
#[tauri::command]
pub async fn browser_embed_nav(app: tauri::AppHandle, action: String) -> serde_json::Value {
    use tauri::Manager;
    let js = match action.as_str() {
        "back" => "window.history.back()",
        "forward" => "window.history.forward()",
        "reload" => "window.location.reload()",
        other => return serde_json::json!({ "ok": false, "error": format!("bad action: {other}") }),
    };
    if let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) {
        let _ = wv.eval(js);
    }
    serde_json::json!({ "ok": true })
}

/// Open the embedded webview's developer tools (dev/debug builds only).
#[tauri::command]
pub async fn browser_embed_devtools(app: tauri::AppHandle) -> serde_json::Value {
    use tauri::Manager;
    if let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) {
        #[cfg(any(debug_assertions, feature = "devtools"))]
        wv.open_devtools();
        #[cfg(not(any(debug_assertions, feature = "devtools")))]
        let _ = wv;
    }
    serde_json::json!({ "ok": true })
}

/// Clear the embedded webview's cookies + cache + local storage.
#[tauri::command]
pub async fn browser_embed_clear_data(app: tauri::AppHandle) -> serde_json::Value {
    use tauri::Manager;
    if let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) {
        match wv.clear_all_browsing_data() {
            Ok(_) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
        }
    } else {
        serde_json::json!({ "ok": false, "error": "no embed webview" })
    }
}

/// A picture of the page in the Browser panel, as PNG: for "Save
/// screenshot" (`save`: written to the Downloads folder, its path returned)
/// and for marking up (the image handed back, base64, for the renderer to
/// draw on and stage in the composer). macOS only: WKWebView's own snapshot.
#[tauri::command]
pub async fn browser_embed_snapshot(
    app: tauri::AppHandle,
    save: Option<bool>,
) -> serde_json::Value {
    use base64::Engine as _;
    use tauri::Manager;
    let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) else {
        return serde_json::json!({ "ok": false, "error": "no page is open" });
    };
    let png = match snapshot_png(&wv).await {
        Ok(png) => png,
        Err(e) => return serde_json::json!({ "ok": false, "error": e }),
    };
    let mut out = serde_json::json!({
        "ok": true,
        "png": base64::engine::general_purpose::STANDARD.encode(&png),
    });
    if save.unwrap_or(false) {
        let dir = match app.path().download_dir() {
            Ok(d) => d,
            Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }),
        };
        let stamp = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S");
        let path = dir.join(format!("Fleetify screenshot {stamp}.png"));
        if let Err(e) = std::fs::write(&path, &png) {
            return serde_json::json!({ "ok": false, "error": e.to_string() });
        }
        out["path"] = serde_json::Value::String(path.to_string_lossy().into_owned());
    }
    out
}

/// Saves a PNG the Browser panel made (a screenshot the user marked up) to the
/// Downloads folder, and returns its path. Only PNG data is written: the bytes
/// must start with the PNG signature.
#[tauri::command]
pub async fn browser_save_png(app: tauri::AppHandle, png: String) -> serde_json::Value {
    use base64::Engine as _;
    use tauri::Manager;
    let bytes = match base64::engine::general_purpose::STANDARD.decode(png.trim()) {
        Ok(b) => b,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }),
    };
    if !bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return serde_json::json!({ "ok": false, "error": "not a PNG image" });
    }
    let dir = match app.path().download_dir() {
        Ok(d) => d,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }),
    };
    let stamp = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S");
    let path = dir.join(format!("Fleetify screenshot {stamp}.png"));
    match std::fs::write(&path, &bytes) {
        Ok(()) => serde_json::json!({ "ok": true, "path": path.to_string_lossy() }),
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
    }
}

/// The panel page as PNG bytes, from WKWebView's snapshot on the main thread.
#[cfg(target_os = "macos")]
async fn snapshot_png(wv: &tauri::Webview) -> Result<Vec<u8>, String> {
    let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<u8>, String>>();
    wv.with_webview(move |platform| snapshot::take(platform.inner(), tx))
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        rx.recv_timeout(std::time::Duration::from_secs(10))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|_| "the page took too long to capture".to_string())?
}

#[cfg(not(target_os = "macos"))]
async fn snapshot_png(_wv: &tauri::Webview) -> Result<Vec<u8>, String> {
    Err("screenshots of the browser panel are macOS-only for now".into())
}

#[cfg(target_os = "macos")]
mod snapshot {
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::sync::{mpsc::Sender, Mutex};

    /// `-[WKWebView takeSnapshotWithConfiguration:completionHandler:]`, the image sent back as PNG.
    pub fn take(webview: *mut std::ffi::c_void, tx: Sender<Result<Vec<u8>, String>>) {
        let wk = webview.cast::<AnyObject>();
        if wk.is_null() {
            let _ = tx.send(Err("no page is open".into()));
            return;
        }
        let tx = Mutex::new(Some(tx));
        let done = RcBlock::new(move |image: *mut AnyObject, _error: *mut AnyObject| {
            let Some(tx) = tx.lock().ok().and_then(|mut slot| slot.take()) else {
                return;
            };
            let png = if image.is_null() {
                None
            } else {
                // SAFETY: `image` is the NSImage WebKit hands the handler, alive for the call.
                unsafe { png_of(image) }
            };
            let _ = tx.send(png.ok_or_else(|| "the page could not be captured".to_string()));
        });
        // SAFETY: `wk` is the panel's WKWebView, and this runs on the main thread (`with_webview`).
        unsafe {
            let _: () = msg_send![wk, takeSnapshotWithConfiguration: std::ptr::null_mut::<AnyObject>(), completionHandler: &*done];
        }
    }

    /// NSImage → TIFF → NSBitmapImageRep → PNG bytes.
    unsafe fn png_of(image: *mut AnyObject) -> Option<Vec<u8>> {
        let tiff: *mut AnyObject = msg_send![image, TIFFRepresentation];
        if tiff.is_null() {
            return None;
        }
        let rep: *mut AnyObject = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
        if rep.is_null() {
            return None;
        }
        let props: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
        // NSBitmapImageFileTypePNG
        let data: *mut AnyObject =
            msg_send![rep, representationUsingType: 4usize, properties: props];
        if data.is_null() {
            return None;
        }
        let len: usize = msg_send![data, length];
        // `-[NSData bytes]` returns `const void *`. objc2 checks the declared
        // type against the method's encoding in a debug build, and any other
        // pointer type panics there, inside WebKit's completion handler.
        let bytes: *const std::ffi::c_void = msg_send![data, bytes];
        if bytes.is_null() || len == 0 {
            return None;
        }
        Some(std::slice::from_raw_parts(bytes.cast::<u8>(), len).to_vec())
    }
}

#[tauri::command]
pub async fn browser_embed_close(app: tauri::AppHandle) -> serde_json::Value {
    use tauri::Manager;
    panel_closing();
    if let Some(wv) = app.get_webview(BROWSER_EMBED_LABEL) {
        let _ = wv.close();
    }
    serde_json::json!({ "ok": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav(url: &str) -> PanelNavigation {
        nav_armed(url, false)
    }

    fn nav_armed(url: &str, armed: bool) -> PanelNavigation {
        panel_navigation(&url.parse().expect("a URL"), armed)
    }

    /// The pick message the content script sends for `json`.
    fn pick_url(json: &str) -> String {
        let enc = percent_encoding::utf8_percent_encode(json, percent_encoding::NON_ALPHANUMERIC);
        format!("https://fleet.internal/pick/{enc}")
    }

    #[test]
    fn the_panel_takes_a_pick_only_from_the_sentinel_host_while_select_is_armed() {
        let pick = pick_url(r#"{"selector":"a","prompt":"hi"}"#);
        let payload = pick
            .trim_start_matches("https://fleet.internal/pick/")
            .to_string();
        assert_eq!(
            nav_armed(&pick, true),
            PanelNavigation::Message {
                event: "browser-embed:pick",
                payload,
                ends_pick: true,
            }
        );
        // Not armed: cancelled, and the app hears nothing.
        assert_eq!(nav_armed(&pick, false), PanelNavigation::Refuse);
        // The marker anywhere but the sentinel host's path is no message.
        for url in [
            format!("https://example.com/?next={pick}"),
            "https://example.com/fleet.internal/pick/%7B%7D".to_string(),
            "https://fleet.internal.example.com/pick/%7B%7D".to_string(),
            "http://fleet.internal/pick/%7B%7D".to_string(),
            "https://fleet.internal:8443/pick/%7B%7D".to_string(),
        ] {
            assert!(
                !matches!(nav_armed(&url, true), PanelNavigation::Message { .. }),
                "{url}"
            );
        }
    }

    #[test]
    fn copy_and_error_messages_leave_select_armed() {
        for json in [
            r#"{"action":"copy","kind":"fallback","value":"x"}"#,
            r#"{"action":"error","message":"pick failed"}"#,
        ] {
            assert!(
                matches!(
                    nav_armed(&pick_url(json), true),
                    PanelNavigation::Message {
                        ends_pick: false,
                        ..
                    }
                ),
                "{json}"
            );
        }
        assert!(matches!(
            nav_armed(&pick_url(r#"{"action":"dismiss"}"#), true),
            PanelNavigation::Message {
                ends_pick: true,
                ..
            }
        ));
    }

    #[test]
    fn the_meta_and_read_channels_need_no_armed_select() {
        assert!(matches!(
            nav("https://fleet.internal/meta/%7B%7D"),
            PanelNavigation::Message {
                event: "browser-embed:meta",
                ..
            }
        ));
        assert!(matches!(
            nav("https://fleet.internal/read/eyJ1cmwiOiIifQ"),
            PanelNavigation::Message {
                event: "browser-embed:read",
                ..
            }
        ));
        // Anything else on the sentinel host is cancelled.
        assert_eq!(
            nav_armed("https://fleet.internal/other", true),
            PanelNavigation::Refuse
        );
    }

    #[test]
    fn the_panel_loads_only_what_the_url_policy_allows() {
        for url in [
            "https://example.com/",
            "http://localhost:5173/",
            "about:blank",
            "about:srcdoc",
            "data:text/html,hi",
        ] {
            assert_eq!(nav(url), PanelNavigation::Load, "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "chrome://settings",
            "http://169.254.169.254/latest/meta-data/",
            "http://metadata.google.internal/",
        ] {
            assert_eq!(nav(url), PanelNavigation::Refuse, "{url}");
        }
    }

    /// The body of the `pub async fn` named `name` in this file.
    fn body_of(name: &str) -> &'static str {
        let code = include_str!("browser_embed.rs");
        let start = code
            .find(&format!("pub async fn {name}("))
            .unwrap_or_else(|| panic!("browser_embed.rs has {name}"));
        let rest = &code[start..];
        &rest[..rest.find("\n}\n").expect("the function ends")]
    }

    #[test]
    fn the_panel_commands_go_through_the_select_seams() {
        assert!(body_of("browser_embed_create").contains("new_panel("));
        assert!(body_of("browser_embed_close").contains("panel_closing();"));
        assert!(body_of("browser_embed_set_select").contains("apply_select(on, mode.as_deref())"));
    }

    /// Every step that touches the armed state, in one test: they share it.
    #[test]
    fn creating_closing_and_set_select_drive_what_the_handler_takes() {
        let url = |s: &str| -> tauri::Url { s.parse().expect("a URL") };
        let pick = url(&pick_url(r#"{"selector":"a"}"#));
        let emitted = std::sync::Mutex::new(Vec::<&'static str>::new());
        let emit = |event: &'static str, _payload: String| emitted.lock().unwrap().push(event);
        let count = || emitted.lock().unwrap().len();

        // set_select arms: the handler takes a pick, hands it on, and the
        // pick disarms.
        let js = apply_select(true, Some("copy:css"));
        assert!(js.contains("__fleetStartSelect('copy:css')"), "{js}");
        assert!(select_armed());
        assert!(
            !handle_panel_navigation(&pick, &emit),
            "the pick navigation loaded"
        );
        assert_eq!(count(), 1);
        assert!(!select_armed(), "a picked element left Select armed");
        // Disarmed, a pick is cancelled and nothing is handed on.
        assert!(!handle_panel_navigation(&pick, &emit));
        assert_eq!(count(), 1);
        // A page loads as the URL policy says.
        assert!(handle_panel_navigation(&url("https://example.com/"), &emit));
        assert!(!handle_panel_navigation(&url("file:///etc/passwd"), &emit));

        // An unknown mode is never put into the page's script.
        let js = apply_select(true, Some("x'); alert(1); ('"));
        assert!(js.contains("__fleetStartSelect('ask')"), "{js}");
        let js = apply_select(false, None);
        assert!(js.contains("__fleetStopSelect"), "{js}");
        assert!(!select_armed());

        // Closing the panel disarms.
        apply_select(true, None);
        panel_closing();
        assert!(!select_armed(), "closing the panel left Select armed");

        // A new panel starts disarmed.
        apply_select(true, None);
        let _panel = new_panel::<tauri::Wry>(url("https://example.com/"), |_, _| {}, |_| {});
        assert!(!select_armed(), "a new panel started with Select armed");
    }

    #[test]
    fn the_renderer_gets_the_apps_ports_from_the_url_policy() {
        fleetify_backend::services::browser_url::set_app_ports(vec![8765, 3000]);
        assert_eq!(browser_url_app_ports(), [8765, 3000]);
    }

    #[test]
    fn the_panel_commands_open_only_what_the_url_policy_allows() {
        assert!(embed_url("https://example.com/").is_ok());
        assert!(embed_url("about:blank").is_ok());
        for url in [
            "file:///etc/passwd",
            "data:text/html,hi",
            "javascript:alert(1)",
            "http://169.254.169.254/",
            "not a url",
        ] {
            assert!(embed_url(url).is_err(), "{url}");
        }
    }
}
