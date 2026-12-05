//! Reading and driving the page: navigation, reading, element tools,
//! screenshots.

use super::*;

/// Clone the live page handle (lazy-launching the browser first).
pub(super) async fn page() -> Result<Page> {
    ensure().await?;
    touch_activity();
    let g = state().lock().await;
    Ok(g.as_ref().expect("ensured").page.clone())
}

pub(super) async fn snapshot(p: &Page) -> Value {
    let url = p.url().await.ok().flatten().unwrap_or_default();
    let title = p.get_title().await.ok().flatten().unwrap_or_default();
    json!({ "url": url, "title": title })
}

/// Whether the agent may read from, or run script in, the page at `url`. A
/// page can navigate itself, and no `navigate` call checked where it went,
/// so the tools that return page content check the URL it is on now against
/// the URL policy ([`url_policy::check_page_navigation`]). No URL yet is
/// the blank start page.
///
/// Follow-up: this checks the page's own URL only. The headless page's
/// frames and sub-requests aren't checked; frame-level checks or CDP
/// `Fetch` interception would cover them.
pub(super) fn readable(url: Option<&str>) -> Result<()> {
    let Some(raw) = url.filter(|u| !u.is_empty()) else {
        return Ok(());
    };
    let url = url::Url::parse(raw).map_err(|_| anyhow!("the current page has no usable URL"))?;
    url_policy::check_page_navigation(&url)
        .map_err(|e| anyhow!("the current page can't be read: {e}"))
}

/// The live page, once [`readable`] allows the URL it is on.
pub(super) async fn readable_page() -> Result<Page> {
    // Tests stand in a page URL here: they have no Chrome to launch.
    #[cfg(test)]
    if let Some(url) = tests::stand_in_page_url() {
        readable(Some(&url))?;
        return Err(anyhow!("no browser in this test"));
    }
    let p = page().await?;
    readable(p.url().await.ok().flatten().as_deref())?;
    Ok(p)
}

pub async fn navigate(url: &str) -> Result<Value> {
    // The URL policy (url_policy) comes first, for the panel and
    // for CDP alike, so a refused URL never launches or moves either.
    let url = url_policy::check_open(url).map_err(|e| anyhow!("navigate refused: {e}"))?;
    let url = url.as_str();
    tracing::info!(target: "browser", "navigate -> {url}");
    // Prefer the panel's native webview (real engine ⇒ reaches WAF-protected
    // pages a headless Chromium is blocked on). Falls back to CDP when no
    // panel page is open.
    if let Some((u, t)) = navigate_embedded(url).await {
        tracing::info!(target: "browser", "navigated (panel): {u}");
        return Ok(json!({ "url": u, "title": t, "source": "panel" }));
    }
    let p = page().await?;
    p.goto(url).await.map_err(|e| {
        tracing::error!(target: "browser", "goto failed: {e}");
        anyhow!("navigate: {e}")
    })?;
    let _ = p.wait_for_navigation().await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let snap = snapshot(&p).await;
    tracing::info!(target: "browser", "navigated: {snap}");
    Ok(snap)
}

pub async fn back() -> Result<Value> {
    let p = page().await?;
    let _ = p.evaluate("history.back()").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(snapshot(&p).await)
}

pub async fn forward() -> Result<Value> {
    let p = page().await?;
    let _ = p.evaluate("history.forward()").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(snapshot(&p).await)
}

pub async fn reload() -> Result<Value> {
    let p = page().await?;
    p.reload().await.map_err(|e| anyhow!("reload: {e}"))?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    Ok(snapshot(&p).await)
}

pub async fn read(format: &str) -> Result<Value> {
    // Prefer the page the USER actually has open in the panel (native
    // webview). It's a real browser engine, so it has whatever the user
    // loaded — including pages a headless Chromium would be WAF-blocked on.
    // Falls through to the CDP page when no panel page is open.
    if format != "html" {
        if let Some(ep) = read_embedded().await {
            readable(Some(&ep.url))?;
            let raw = ep.text;
            let content: String = raw.chars().take(40_000).collect();
            let truncated = content.len() < raw.len();
            return Ok(json!({
                "format": "text",
                "content": content,
                "truncated": truncated,
                "url": ep.url,
                "title": ep.title,
                "source": "panel",
            }));
        }
    }
    let p = readable_page().await?;
    let raw = if format == "html" {
        p.content().await.map_err(|e| anyhow!("content: {e}"))?
    } else {
        p.evaluate("document.body ? document.body.innerText : ''")
            .await
            .map_err(|e| anyhow!("read text: {e}"))?
            .into_value::<String>()
            .unwrap_or_default()
    };
    let content: String = raw.chars().take(40_000).collect();
    let truncated = content.len() < raw.len();
    Ok(json!({ "format": format, "content": content, "truncated": truncated, "source": "cdp" }))
}

pub async fn click_selector(selector: &str) -> Result<Value> {
    let p = page().await?;
    let el = p
        .find_element(selector)
        .await
        .map_err(|e| anyhow!("no element for selector {selector:?}: {e}"))?;
    el.click().await.map_err(|e| anyhow!("click: {e}"))?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(json!({ "clicked": selector }))
}

pub async fn fill_selector(selector: &str, value: &str) -> Result<Value> {
    let p = page().await?;
    let el = p
        .find_element(selector)
        .await
        .map_err(|e| anyhow!("no element for selector {selector:?}: {e}"))?;
    let _ = el.click().await;
    el.type_str(value).await.map_err(|e| anyhow!("type: {e}"))?;
    Ok(json!({ "filled": selector }))
}

/// Inspector hover: the element under (x, y) in CSS-viewport coords →
/// `{ selector, tag, rect }`. The panel draws a highlight box from `rect`.
pub async fn hover_at(x: f64, y: f64) -> Result<Value> {
    let p = page().await?;
    let js = format!("{}({x},{y})", INSPECT_FN);
    let v = p
        .evaluate(js)
        .await
        .map_err(|e| anyhow!("hover: {e}"))?
        .into_value::<Value>()
        .unwrap_or(Value::Null);
    Ok(v)
}

/// Inspector pick: like `hover_at` but returns the full rich payload — same
/// shape as `inspect_selector`, resolved by point instead of selector.
pub async fn pick_at(x: f64, y: f64) -> Result<Value> {
    let p = page().await?;
    let js = format!("{ELEMENT_INFO_JS}(document.elementFromPoint({x},{y}))");
    let v = p
        .evaluate(js)
        .await
        .map_err(|e| anyhow!("pick: {e}"))?
        .into_value::<Value>()
        .unwrap_or(Value::Null);
    Ok(v)
}

/// Agent-facing `inspect` tool: rich element info for the first match of a
/// CSS selector on the shared page. Errors when nothing matches so the agent
/// gets a real signal instead of a silent null.
pub async fn inspect_selector(selector: &str) -> Result<Value> {
    let p = readable_page().await?;
    let sel = serde_json::to_string(selector).map_err(|e| anyhow!("selector: {e}"))?;
    let js = format!("{ELEMENT_INFO_JS}(document.querySelector({sel}))");
    let v = p
        .evaluate(js)
        .await
        .map_err(|e| anyhow!("inspect: {e}"))?
        .into_value::<Value>()
        .unwrap_or(Value::Null);
    if v.is_null() {
        return Err(anyhow!("no element matches selector: {selector}"));
    }
    Ok(v)
}

/// In-page helper for hover only: resolve the element at a point to a
/// stable-ish CSS selector + bounding rect. Deliberately light — it runs on
/// every mousemove; picks and the agent's `inspect` use `ELEMENT_INFO_JS`.
const INSPECT_FN: &str = r#"(function(x,y){
  var el=document.elementFromPoint(x,y);
  if(!el)return null;
  function sel(e){
    if(e.id)return e.tagName.toLowerCase()+'#'+e.id;
    var c='';
    if(e.classList&&e.classList.length)c='.'+Array.prototype.slice.call(e.classList,0,2).join('.');
    var t=e.tagName.toLowerCase()+c;
    if(e.parentElement&&document.querySelectorAll(t).length>1){
      var sibs=Array.prototype.filter.call(e.parentElement.children,function(s){return s.tagName===e.tagName;});
      if(sibs.length>1)t+=':nth-of-type('+(sibs.indexOf(e)+1)+')';
    }
    return t;
  }
  var r=el.getBoundingClientRect();
  return {selector:sel(el),tag:el.tagName.toLowerCase(),rect:{x:r.left,y:r.top,w:r.width,h:r.height}};
})"#;

/// Rich element info, given an Element: selector path, xpath, rect, key
/// attributes, curated computed styles, and React/Vue component + dev source
/// when detectable. The payload shape matches what the embedded Browser
/// pane's picker captures — keep in lockstep with `SELECT_JS` in
/// `src-tauri/src/shell/ipc/mod.rs`.
const ELEMENT_INFO_JS: &str = r#"(function (el) {
  if (!el || el.nodeType !== 1) return null;
  function cssPath(e) {
    if (!e) return '';
    if (e.id) return '#' + e.id;
    var parts = [];
    while (e && e.nodeType === 1 && parts.length < 5) {
      var sel = e.nodeName.toLowerCase();
      if (e.className && typeof e.className === 'string') {
        var c = e.className.trim().split(/\s+/).slice(0, 2).join('.');
        if (c) sel += '.' + c;
      }
      var p = e.parentNode;
      if (p && p.children) {
        var sibs = Array.prototype.filter.call(p.children, function (s) { return s.nodeName === e.nodeName; });
        if (sibs.length > 1) sel += ':nth-of-type(' + (sibs.indexOf(e) + 1) + ')';
      }
      parts.unshift(sel);
      e = p;
    }
    return parts.join(' > ');
  }
  function xPath(e) {
    if (!e || e.nodeType !== 1) return '';
    var parts = [], anchored = false;
    while (e && e.nodeType === 1) {
      if (e.id) { parts.unshift('*[@id="' + e.id + '"]'); anchored = true; break; }
      var idx = 1, sib = e.previousElementSibling;
      while (sib) { if (sib.nodeName === e.nodeName) idx++; sib = sib.previousElementSibling; }
      parts.unshift(e.nodeName.toLowerCase() + '[' + idx + ']');
      e = e.parentElement;
    }
    return (anchored ? '//' : '/') + parts.join('/');
  }
  function attrInfo(e) {
    try {
      var out = {}, keep = ['id', 'class', 'data-testid', 'aria-label', 'role', 'name', 'type', 'placeholder', 'href', 'src', 'alt', 'title', 'for'];
      for (var i = 0; i < keep.length; i++) {
        var v = e.getAttribute && e.getAttribute(keep[i]);
        if (v) out[keep[i]] = String(v).slice(0, 200);
      }
      if (e.tagName === 'INPUT' && e.type !== 'password' && e.value) out.value = String(e.value).slice(0, 120);
      return out;
    } catch (_) { return null; }
  }
  function styleInfo(e) {
    try {
      var cs = getComputedStyle(e), out = {};
      var keys = ['display', 'position', 'width', 'height', 'padding', 'margin', 'color', 'background-color', 'font-size', 'font-weight', 'line-height', 'text-align', 'border', 'border-radius', 'gap', 'flex-direction', 'justify-content', 'align-items', 'opacity', 'overflow', 'z-index'];
      for (var i = 0; i < keys.length; i++) {
        var v = cs.getPropertyValue(keys[i]);
        if (!v || v === 'auto' || v === 'normal' || v === 'none' || v === 'visible' || v === 'static' || v === 'stretch' || v === '1' || v === '0px' || v === 'rgba(0, 0, 0, 0)' || v.indexOf('0px none') === 0 || v.indexOf('0px 0px') === 0) continue;
        out[keys[i]] = v;
      }
      return out;
    } catch (_) { return null; }
  }
  function frameworkInfo(e) {
    try {
      var node = e, key = null, hop = 0, k;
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
      var v = e.__vueParentComponent || (e.parentElement && e.parentElement.__vueParentComponent);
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
  var r = el.getBoundingClientRect();
  var info = {
    selector: cssPath(el),
    xpath: xPath(el),
    tag: el.nodeName.toLowerCase(),
    text: (el.innerText || el.textContent || '').trim().slice(0, 2000),
    url: location.href,
    rect: { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) },
    html: String(el.outerHTML || '').slice(0, 1500)
  };
  var a = attrInfo(el); if (a && Object.keys(a).length) info.attrs = a;
  var st = styleInfo(el); if (st && Object.keys(st).length) info.styles = st;
  var fw = frameworkInfo(el);
  if (fw) {
    if (fw.component) info.component = fw.component;
    if (fw.tree && fw.tree.length) info.componentTree = fw.tree;
    if (fw.source) info.source = fw.source;
  }
  return info;
})"#;

pub async fn eval(script: &str) -> Result<Value> {
    let p = readable_page().await?;
    let v = p
        .evaluate(script)
        .await
        .map_err(|e| anyhow!("eval: {e}"))?
        .into_value::<Value>()
        .unwrap_or(Value::Null);
    Ok(json!({ "result": v }))
}

pub async fn screenshot_b64() -> Result<String> {
    let p = readable_page().await?;
    let bytes = p
        .screenshot(
            ScreenshotParams::builder()
                .format(CaptureScreenshotFormat::Png)
                .build(),
        )
        .await
        .map_err(|e| anyhow!("screenshot: {e}"))?;
    use base64::Engine as _;
    Ok(base64::engine::general_purpose::STANDARD.encode(&bytes))
}
