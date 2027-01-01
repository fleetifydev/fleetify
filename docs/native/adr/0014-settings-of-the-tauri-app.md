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

Since the amendment below, the native app reads the storage of 0.4.0 itself (1). What follows is the
decision as it was, and still holds for builds of the Tauri app since then.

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
- Not carried over, since the native apps have no place for it: the looks of Fleet's map, its
  "live" island, reports, and cost limits of single sessions.
- Both parts can go with the Tauri app, some releases after the native apps took its place.

## Amendment 2027-01-01: the native app reads what 0.4.0 left

**Decision:** option 1 takes the place of option 3. No Tauri release comes between 0.4.0 and the
first native one, so nobody would have run one that writes the values down. Handing over stays for
those who ran a build from `main`: where there is a `web-view-state.json`, it is taken and the web
view's storage isn't looked at.

- **When.** Only the installed app looks, in a release build without `FLEETIFY_HOME`, and only as long
  as there is no `ui-state.json`. It waits for five seconds at most.
- **Which origin** is no guess: 0.4.0 loaded its page from `http://127.0.0.1:<port>`, and the port is
  the one the native app's backend has too, 8765 or what `FLEETIFY_BACKEND_PORT` says.
- **Where and how** (`crates/fleetify-host/src/old_settings/web_view.rs`):

  | | Place | Format |
  |---|---|---|
  | Linux | `$XDG_DATA_HOME/com.fleetify.app/localstorage/` | SQLite, one file for each origin |
  | macOS | `~/Library/WebKit/com.fleetify.app/WebsiteData/`, in `Default/*/*/LocalStorage/` with the origin in a file beside, or in `LocalStorage/` on older systems | the same |
  | Windows | `%LOCALAPPDATA%\com.fleetify.app\EBWebView\Default\` | `Local Storage\leveldb`, or the SQLite file `LocalStorage` |

  Chromium is moving from the one format to the other: version 161 makes a new profile with SQLite,
  leaves an older one with its LevelDB, and can move that over. WebView2 updates itself, so both are out there.
- **Nothing there is changed.** The files are copied into a private temporary folder until none has
  changed meanwhile, at most 128 MB of them. The copy is read and removed.
- **A failure is a warning in the log,** without values, and the app starts with its usual settings. It
  doesn't try again once it has a `ui-state.json`.
- **Libraries.** SQLite was there already. New are `ruzstd`, since Chromium packs longer values in its
  SQLite file with zstd, and `snap` for the blocks of a LevelDB. The LevelDB itself has a small reader
  of our own, which only reads. `rusty-leveldb` writes to a database as it opens it, panics on some
  broken ones, and brings four crates of its own.
- **The servers that 0.4.0 kept in the page's storage** come over as well. They wait in `ui-state.json`
  until somebody is signed in, and the backend then saves them as it does for the Tauri app's page
  (`RemoteServers::take_old`). 0.4.0 kept no passwords with them. What it hid of `~/.ssh/config` stays behind.

**The price** is the one named above: nobody promises to keep these formats. They only have to hold
for the web views that 0.4.0 ran in, and the code goes when nobody updates from that any more.
The formats were taken from files that WebKitGTK 2.52 and Chromium 161 wrote.

**Not tried yet:** macOS and Windows themselves. The places there are worked out from the sources of
Tauri and wry and from how WebKit and WebView2 are known to name their folders. The format of the
files is that of the same engines on Linux.
