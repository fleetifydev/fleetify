# Native apps: Phase 2 (screens)

> **Status (2026-12-24):** the window's layout and the sidebar are written for
> Windows and Linux (`build/gpui-layout`). Next: the chat, then settings, then
> the other pages. The macOS app still has M5's placeholder window.

[Phase 1](README.md) laid the ground: the core without Tauri, the view models, the
design's values and two apps that start. This phase builds today's screens again
in GPUI and SwiftUI, [with the same design](adr/0009-design-and-motion-tokens.md#the-same-design).

## Rules

Phase 1's [rules](README.md#rules-for-this-phase) stay, but for rule 3 ("No
screens"). A screen is done when it matches the Tauri app's side by side: same
window size, both themes, same scale, with its hover, focus, empty, loading and
error states and its motion. What a screen leaves out is listed here.

Today's defects aren't copied. Each is listed below, and fixed in the React UI
on its own.

## Order

| Screen | GPUI | SwiftUI |
|---|---|---|
| Window layout and sidebar | [written](#window-layout-and-sidebar) | to do |
| Chat, with its composer | to do | to do |
| Settings | to do | to do |
| Fleet's map and chat | to do | to do |
| Routines, Plugins, Library | to do | to do |
| Command palette, feedback, first-run tour | to do | to do |

## Window layout and sidebar

| Where | What |
|---|---|
| `apps/gpui/src/shell.rs`, `title_bar.rs` | The window: title bar, sidebar, page, edges to resize it by |
| `apps/gpui/src/sidebar/` | The sidebar: pages, session list, menus, session card, account row |
| `apps/gpui/src/overlays.rs` | What opens over the window: one menu, the dialogs, the card. Gives the keyboard back afterwards |
| `apps/gpui/src/ui/` | The parts all screens are drawn with: text, icons, buttons, menus, dialogs, motion, scrolling |
| `apps/gpui/src/state.rs` | What the views share, and the commands on the core's runtime |
| `crates/fleetify-viewmodel/src/navigation.rs` | Pages, and the way back and forward |
| `crates/fleetify-host/src/ui_state.rs` | What the user picked, kept in `ui-state.json` next to the settings |
| `crates/fleetify-host/src/session_removal.rs` | Deleting a session with what belongs to it |
| `scripts/native/gpui-icons.mjs`, `geist-fonts.py` | Write `apps/gpui/assets` |

The sidebar does what today's does: open, rename, pin, archive, delete, stop,
restart, reset and fork a session, search, sort, group and fold, drag to reorder
and to pin, change its width, and pick the theme.

### What it leaves out

- **Pages.** The page area names what belongs there. "New session", Search
  (Ctrl+K), Library, Settings, feedback and the account's settings say that they
  aren't here yet.
- **In the sidebar:** the usage line and bars with their cost, the read-only
  sections (sessions of other backends, "On other devices"), Export, and the
  models' display names: the card shows the model's ID.
- **At the window's bottom right:** the first-run tour, and the notice that an
  agent waits.
- **Motion:** the cross-fade between Fleet's map and chat, which comes with those
  pages, and the slight growing of a menu or dialog as it opens. GPUI can't scale
  an element.

### What differs on purpose

- **Tooltips** are the app's own; today they are the browser's.
- **Renaming and resetting** ask in the app's own dialog; today the web view's
  `prompt` and `confirm` do.
- **The session menu and the delete dialog show whole.** Today they are cut off at
  the sidebar's edge on Windows and Linux: `.shell-sidebar` has a
  `backdrop-filter`, which makes it the frame for what is fixed inside it.
- **Fleet's three lines** are crisp while an agent works. Chromium blurs them
  while they are animated.
- **"Open in" names the system's own app** for folders: File Explorer on Windows
  and Files on Linux. Today it says Finder everywhere.
- **Shortcuts wait** while a menu or a dialog is open, and Tab stays in it. Today
  Tab goes on to the window behind.
- **On Windows, the Maximize button** doesn't make a window smaller again from the
  keyboard. GPUI has no call for that; the mouse does it.

### Checked

On Linux, on an X server without a screen, at 1500 × 960 and scale 1, against
today's UI in Chromium with the same ten sessions from the same backend. Pictures
of both were compared pixel by pixel.

- **Both themes:** the sidebar at rest, the session menu, the delete dialog, the
  account menu and its themes, the sort menu.
- **Dark only:** the list's menu, a hovered and an open session, the session card,
  search, folded groups, the narrowest sidebar, the sidebar hidden, a session that
  is dragged.
- **The keyboard:** Tab stops where it does today, in the same order, with the same
  rings.

What is left are the edges of letters and icons, and in places a pixel where
Chromium rounds each box and GPUI each length.

**Processor time,** as a share of one core, in an optimised development build at
1500 × 960 and scale 1:

| | 10 sessions | 110 sessions |
|---|---|---|
| Nothing moves | 1 % | 1 % |
| Two agents at work: their spinners and Fleet's mark turn | 12 % | 13 % |

That is the app's own thread. The drawing itself took most of another core on top
while something moved, because the test machine's hidden display has no GPU and
draws in software; how much a real one takes isn't measured. The core's threads
don't count here either: with 110 sessions they took 8 to 14 %, whether or not an
agent worked, because the list is asked for anew every 5 seconds (`REFRESH` in
`sessions/vm.rs`).

What moves all the time has to be drawn by a view of its own, laid over the one it
belongs to, as `FleetUnderway` (`ui/mark.rs`) is: GPUI draws a view anew for each
frame of an animation in it, and with the mark inside the sidebar 110 sessions
took 40 %. A turning or fading SVG needs none of that: GPUI moves those itself
(`with_timed_transformation`), as the spinners do.

**Not checked:** Windows, Wayland, a real GPU, other scales than 1, sign-in, and a
screen reader.
