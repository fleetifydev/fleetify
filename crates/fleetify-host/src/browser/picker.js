// Lets the user pick an element of a web page, in every page of the browser
// beside a chat. It is SELECT_JS of src-tauri/src/shell/browser_embed.rs, but
// for the page's title and icon, which the native apps ask for themselves; one
// of its tests reads it there. It says what was picked by going to
// https://fleet.internal/pick/, which never loads.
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
})();
