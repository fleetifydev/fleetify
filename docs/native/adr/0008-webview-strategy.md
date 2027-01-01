# ADR-0008: Web views (Browser and previews)

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0001](0001-ui-per-platform.md), [0003](0003-process-model.md), [0011](0011-identity-and-secrets.md), [0013](0013-minimum-os.md)

> **2027-01-01:** the macOS app has its `WKWebView`. In the GPUI app a page opens in the user's own
> browser, on Windows too, and wry is no dependency.

## Context

The native UIs draw everything themselves, but two things stay web content:
the **Browser panel** (any site, beside the chat) and **previews** of web pages
and local dev servers.

Today (`src-tauri/src/shell/browser_embed.rs`) the Browser panel is a native
child webview inside the main window, labelled `browser-embed`, with its own
data profile and a Safari user agent. A content script adds element selection;
the page hands results back only by navigating to a sentinel host
(`fleet.internal`, paths `/pick/`, `/meta/`, `/read/`) that the shell
intercepts and never loads. The backend's browser bridges read and steer the
panel's page through the shell (`read_embedded_page`,
`navigate_embedded_page`). Agents' own browsing runs on the backend's shared
headless Chromium (`crates/browser-mcp`), not in the panel.

Two of the patches in `vendor/tauri-runtime-wry/FLEETIFY_PATCH.md`
are security properties this ADR must keep:

1. **postmessage-ipc:** a frame inside the app can't use the app page's
   permissions.
2. **ipc-free-webview:** the Browser panel's webview gets no Tauri IPC at all.

Their common purpose: **web content never gets the app's capabilities or its
token.** The third patch positions child webviews on Linux, where WebKitGTK
would otherwise stack them under the content.

## Options

1. **One bundled engine everywhere** (Chromium through CEF): the same
   behaviour on every OS, at the cost of a large download and our own engine
   updates and security fixes.
2. **The platform web views:** WKWebView on macOS, WebView2 (Windows) and
   WebKitGTK (Linux) through wry, which is what Tauri uses today.
3. **No embedded web view:** open pages in the system browser and let agents
   keep the headless browser. Simplest, but loses the panel beside the chat
   and the element picker.

## Decision

- **macOS:** `WKWebView`, hosted in the SwiftUI view hierarchy.
- **Windows and Linux:** wry inside the GPUI window (WebView2 on Windows,
  WebKitGTK on Linux).
- **The security property, restated for native apps:**
  - The app's UI is no longer web content, so there is no app page whose
    permissions a frame could borrow; property 1 holds by construction.
  - A browser web view registers **no channel that can run app code or reach
    app state**. The only way back from the page is a **data-only** channel for
    the element picker and the page reader (the sentinel navigation, or a
    message handler that accepts only those schema-checked payloads), which
    the core treats as untrusted input. Property 2 holds.
  - The backend's `ApiToken` and the user's tokens are **never** injected into,
    stored in or reachable from a browser web view. The backend's access guard
    refuses requests that carry a web page's `Origin` and requests without the
    token ([ADR-0003](0003-process-model.md)); a native build lists no web
    origin in `app_origins`.
  - The browser keeps its own persistent data store (cookies, storage),
    separate from anything else the app keeps, and the "clear data" action
    clears only it.
- **Where the logic goes:** URL checks, the sentinel protocol, the picker's
  payload parsing and the bridges to the backend move into the core
  (`fleetify-desktop`); each UI only hosts the web view and forwards
  navigation decisions and payloads.

## Risks

- **Linux embedding.** wry builds a WebKitGTK view either into a GTK container
  or, on X11 only, as a child of a native window. A GPUI window is not a GTK
  window, and on Wayland neither path places a web view inside it. Options, to
  be tested in M6 and later: an X11 child window (X11 and XWayland sessions);
  a separate GTK window for the browser (Wayland compositors don't let an app
  position it next to the main window); offscreen web rendering shown as a
  GPUI texture; and, as the fallback, opening the page in the system browser
  while agents keep using the headless browser. The Linux Browser panel may
  ship later than the other platforms'.
- **GTK on Linux:** wry needs GTK 3 and WebKitGTK 4.1 at run time, and a GTK
  main loop alongside GPUI's event loop. Integrating the two loops is part of
  the same M6 investigation.
- **Positioning and focus** of a native child web view over GPUI-drawn
  content (overlaps, popups, keyboard focus) must be handled per platform; the
  legacy app needed a runtime patch for the same problem on Linux.
