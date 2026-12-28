# ADR-0014: The settings of the Tauri app

- **Status:** Proposed
- **Date:** 2026-12-27
- **Related:** [0003](0003-process-model.md), [0010](0010-packaging-signing-updates.md), [0011](0011-identity-and-secrets.md)

## Context

Sessions, sign-ins and `fleet.config.json` are shared by both apps. The rest of what a user
picks is not: about 40 values, from the theme to the routines and the browser's bookmarks,
are in the `localStorage` of the Tauri app's page. The native apps keep the same in
`ui-state.json` (`crates/fleetify-host/src/ui_state.rs`). Without a move, a user's routines
would stop and the app would look as on its first day.

## Options

| | Linux | Windows | macOS |
|---|---|---|---|
| Web view | WebKitGTK | WebView2 | WKWebView |
| Its storage | an SQLite file for each origin, text in UTF-16 | Chromium's LevelDB, locked while it is in use | an SQLite file in folders named after salted hashes |

1. **Read these files in the native apps.** Three readers for formats that nobody promises to
   keep, one more dependency for LevelDB, and a guess at which origin is the right one: the
   page's address has the backend's port in it.
2. **Open a hidden web view on the old profile** and ask the page. It needs the engine, the
   profile and the address of the Tauri app, all of which the native apps leave behind.
3. **Have the Tauri app write the values down** while it runs. It reads its own storage, the
   way it always does, and the file is the same on each system.

## Decision

**The Tauri app hands the values over** (3). Nothing outside a web view's own page reads its
storage, so there is no format to guess and no profile to damage. The price is that a user has to
have run a Tauri release with it once. [ADR-0010](0010-packaging-signing-updates.md) needs such
a release anyway, for the home's lock.

- **Writing.** `src-tauri/src/hand-over.js` runs in the main window's page. Five seconds after
  the page loaded, when the window loses the focus, when it closes and once a minute, it
  hands the values to a command if one has changed. The command writes `web-view-state.json` beside
  `fleet.config.json`, for the user's eyes only. A debug build writes it only into a
  `FLEETIFY_HOME` of its own.
- **Reading.** A native app takes the file in when it opens `ui-state.json`, before anything
  reads that, and then deletes it (`crates/fleetify-host/src/old_settings.rs`).
- **What is there stays.** Only a value that `ui-state.json` doesn't have yet is added, so
  reading a file twice changes nothing. A `ui-state.json` that can't be read is left alone too.
- **Each value is checked.** One that the page itself wouldn't understand counts as the
  usual one. The rest still comes over.
- **Nothing secret.** `NAMES` lists what may be written. Tokens and keys were never in the page's
  storage. Left out are the parts of API keys that Settings shows, who is signed in, the
  account names in the usage, and the analytics' own IDs. The log only has names.
- **No agent gets more freedom.** Fleet's mode "Auto" comes over as "Co-pilot", unless the
  page's own switch for acting without asking was on as well. A routine whose schedule can't be read
  runs only by hand. Routines keep the time of their last run, or they would all start at once.

## Consequences

- A user who goes back to the Tauri app finds it as it was. What they change there from then on
  doesn't come over again.
- The servers that 0.4.0 kept in the page's storage need nothing here: a later Tauri release
  moves them into the backend by itself.
- Not carried over, since the native apps have no place for it: the looks of Fleet's map, its
  "live" island, reports, and cost limits of single sessions.
- Both parts can go with the Tauri app, some releases after the native apps took its place.
