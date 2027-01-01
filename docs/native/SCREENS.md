# Native apps: Phase 2 (screens)

> **Status (2026-12-26):** the window's layout, the sidebar, the chat, the page of a
> new session, Fleet's map, chat, panel and planner, the Library, Plugins, connecting
> GitHub, Routines, the command palette, feedback, the splash, signing in, the first
> set-up, the first launch's tour and the settings are written for Windows and Linux.
> The macOS app has the window's layout, the sidebar, the chat with its composer,
> dictation included, the page of a new session, the settings, the Library, and Fleet's
> map and chat with its cards, the control centre, the page of an agent, the panel and
> the planner, the plugins with a page for each, connecting GitHub, the routines, the
command palette with the feedback dialog, the first launch's tour, and signing in and out.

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
| Window layout and sidebar | [written](#window-layout-and-sidebar) | [written](#window-layout-and-sidebar-on-macos) |
| Chat, with its composer | [written](#chat) | [the chat](#chat-on-macos), [the composer](#the-composer-on-macos) |
| A new session | [written](#a-new-session) | [written](#a-new-session-on-macos) |
| Settings | [written](#settings) | [written](#settings-on-macos) |
| Fleet's map, with the composer under it | [written](#fleets-map) | [the map, its cards and the control centre](#fleets-map-on-macos) |
| Fleet's chat, and going into an agent from the map | [written](#fleets-chat-and-going-into-an-agent) | [written](#fleets-chat-and-going-into-an-agent-on-macos) |
| Fleet's panel | [written](#fleets-panel) | [written](#fleets-panel-on-macos) |
| Fleet's planner | [written](#fleets-planner) | [written](#fleets-planner-on-macos) |
| Library | [written](#library) | [written](#library-on-macos) |
| Plugins | [written](#plugins) | [written](#plugins-on-macos) |
| Connecting GitHub | [written](#connecting-github) | [written](#connecting-github-on-macos) |
| Routines | [written](#routines) | [written](#routines-on-macos) |
| Command palette, feedback | [written](#command-palette-and-feedback) | [written](#command-palette-and-feedback-on-macos) |
| The first launch's tour | [written](#the-first-launchs-tour) | [written](#the-first-launchs-tour-on-macos) |
| Splash and signing in | [written](#splash-and-signing-in) | [written](#splash-and-signing-in-on-macos) |
| The first set-up | [written](#the-first-set-up) | [written](#the-first-set-up-on-macos) |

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
| `crates/fleetify-host/src/old_settings.rs` | The same from the Tauri app, taken over once: read from 0.4.0's web view, or handed over by a later build ([ADR-0014](adr/0014-settings-of-the-tauri-app.md)) |
| `crates/fleetify-host/src/session_removal.rs` | Deleting a session with what belongs to it |
| `crates/fleetify-viewmodel/src/chat/export.rs`, `crates/fleetify-host/src/chat_export.rs` | A session's conversation as Markdown or JSON, and saving it |
| `crates/fleetify-viewmodel/src/sessions/used.rs`, `waiting.rs`, `apps/gpui/src/waiting.rs` | What a session has used, on its row and card, and the notice that an agent waits |
| `crates/fleetify-host/src/other_devices.rs`, `apps/gpui/src/sidebar/devices.rs` | "On other devices": the sessions that are open on the account's other installs |
| `scripts/native/gpui-icons.mjs`, `geist-fonts.py`, `math-fonts.py` | Write `apps/gpui/assets` |
| `crates/fleetify-content/src/math.rs`, `apps/gpui/src/ui/math.rs`, `apps/macos/Fleetify/UI/Maths.swift` | A formula's letters and lines in their places, and drawing them |

The sidebar does what today's does: open, rename, pin, archive, delete, stop,
restart, reset and fork a session, search, sort, group and fold, drag to reorder
and to pin, change its width, and pick the theme. An agent that waits where no chat shows
it is named at the window's bottom right, and the system says so while the user is elsewhere.

**Under the agents are those "On other devices":** the sessions that the account's other
installs have open while they are online, with what they are at. They run there, so nothing
here opens them; a device's name leads to its place in the settings. The list is read every
30 seconds while the sidebar shows, and the search looks through it too. The user can fold
it away, which is kept.

### What it leaves out

- **In the sidebar:** the sections of other backends' sessions. This repository's build has
  no such backends, so today's app doesn't show any either.
- **Motion:** the slight growing of a menu or dialog as it opens. GPUI can't scale
  an element.

### What differs on purpose

- **Tooltips** are the app's own; today they are the browser's.
- **An agent that waits** is named also while the settings or the library lie over its chat.
- **Renaming and resetting** ask in the app's own dialog; today the web view's
  `prompt` and `confirm` do.
- **Fleet's three lines** are crisp while an agent works. Chromium blurs them
  while they are animated.
- **"Open in" names the system's own app** for folders: File Explorer on Windows
  and Files on Linux. Today it says Finder everywhere.
- **"Export" has the whole conversation,** and asks where to save it. Today it has what
  the app has loaded: the newest messages at first, and none of a chat that wasn't
  opened. In Markdown, code that has a fence of its own stays in one piece.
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

## Window layout and sidebar on macOS

| Where | What |
|---|---|
| `apps/macos/Fleetify/Window/MainWindow.swift` | The window: clear, where it opens, its buttons in the sidebar's top row, its keys and presses |
| `apps/macos/Fleetify/Window/Shell.swift` | The page beside the sidebar, and what opens over both |
| `apps/macos/Fleetify/Window/Surfaces.swift` | The system's sidebar material, and the parts that move the window |
| `apps/macos/Fleetify/Sidebar/` | The sidebar: pages, session list, menus, session card, account row |
| `apps/macos/Fleetify/UI/` | The parts all screens are drawn with: text, icons, logos, shadows, buttons, menu rows, dialogs, motion |
| `apps/macos/Fleetify/Model/` | What the window shows and does: a copy of the core's list, where the rows are, shortcuts |
| `crates/fleetify-ffi/src/` | What Swift sees of the core for it: the list with its commands, a session's facts, pages and the way back, the theme, the account, editors, git |

It follows what today's app draws on macOS, which differs from Windows and Linux: the
window's buttons lie in the sidebar, there is no title bar, and the sidebar and the
account menu are see-through. The sidebar does what it does in
[the GPUI app](#window-layout-and-sidebar), but for the search field, which nothing
opens on macOS today either. The icons, logos and fonts are the files in
`apps/gpui/assets`.

What isn't here yet says so.

### What it leaves out

- **In the sidebar:** what [the GPUI app's](#what-it-leaves-out) leaves out.
- **The desktop picture's colour** in the light at the window's corner. It is
  Fleetify's blue, as on Windows and Linux.

### What differs on purpose

- **Renaming and resetting** ask in the app's own dialog, as in the GPUI app.
- **The session menu and the delete dialog show whole,** as there.
- **"Export" has the whole conversation,** as there.
- **Shortcuts wait** while a dialog is open.
- **A shortcut takes ⌘ only.** Today Ctrl does the same.

### Checked

On Linux, for lack of a Mac:

- **The Swift code** under Swift 6.4, in Swift 6 mode, against stand-ins for SwiftUI
  and AppKit written for this. That finds a wrong type, not a wrong idea of what
  Apple's does.
- **The model over the real core,** in a program without a window, with eight sample
  sessions: opening a session and the way back and forward, the menu's pin, rename,
  fork and delete, archiving, sorting, grouping and folding, the card's delay, a drag
  onto the place that pins, the theme, and the end.

**Fixed on the way:** a write to an agent that had ended could end the whole macOS
app without a word. Rust's own programs ignore `SIGPIPE`; one that Swift starts has to
ask for it, and `prepare_process` does now.

On a Mac, by CI: `macos-app.yml` builds the app, starts it with three sessions and
keeps pictures of the screen (the run's `macos-pictures`). Next to today's app at the
same size, the sidebar's rows, icons and buttons are in the same places, in dark. Its
text was bolder, as macOS thickens letters unless told not to. The app tells it now,
and the letters are as thin as today's.

**Not checked:** light, menus, dialogs and the session card as drawn, and everything
the pointer and the keyboard do in a window. What to look at first is in
[the guide](README.md#what-to-look-at-first-on-a-mac).

## Chat

| Where | What |
|---|---|
| `apps/gpui/src/chat/mod.rs`, `header.rs`, `menu.rs` | The page of an open session: its head, the transcript, the composer over its end |
| `crates/fleetify-viewmodel/src/panes.rs`, `apps/gpui/src/panes.rs` | Several chats side by side, and what a session does that is dragged over one |
| `apps/gpui/src/chat/transcript.rs`, `message.rs` | The list of messages: which show, how it scrolls and follows, and one message |
| `apps/gpui/src/chat/markdown.rs`, `code.rs`, `ui/rich.rs`, `ui/selection.rs` | Text: markdown, code, tables, and selecting over all of them |
| `apps/gpui/src/chat/steps.rs`, `details.rs` | What an agent did, in rows that open |
| `crates/fleetify-viewmodel/src/chat/turns.rs`, `apps/gpui/src/chat/turn.rs` | The chat's styles and views, and an agent's turn with its steps folded into one line |
| `crates/fleetify-viewmodel/src/remote/attached.rs`, `apps/gpui/src/chat/composer/servers.rs` | The servers whose tools the agent gets: a button before "+", for who has servers, and its menu |
| `crates/fleetify-viewmodel/src/chat/about.rs`, `apps/gpui/src/chat/composer/card.rs` | The card over the presence mark: what the agent did in this chat, how often the user was here lately, what to ask next |
| `apps/gpui/src/chat/cards.rs`, `notices.rs`, `memory.rs` | Cards: files an agent made, pages it read, sign-in, answers to commands |
| `crates/fleetify-viewmodel/src/chat/branches.rs`, `crates/fleetify-host/src/branches.rs`, `apps/gpui/src/chat/composer/branches.rs` | The branches under the composer, with their menus |
| `crates/fleetify-viewmodel/src/chat/pulls.rs`, `crates/fleetify-host/src/branches/pulls.rs`, `apps/gpui/src/chat/composer/pulls.rs` | The pull requests beside them |
| `apps/gpui/src/chat/composer/` | The field, its lists and menus, the run panel, permission and question panels, files |
| `crates/fleetify-viewmodel/src/chat/`, `agents/`, `steps/`, `mentions.rs` | What all of that says, and what a send, an answer or a command does |
| `crates/fleetify-content/` | Markdown as a tree |

A chat is read, followed while the agent works, answered (permissions and
questions) and stopped. A message can queue behind a turn. The composer has slash
commands, `@` files, pasted and dropped files and images, the model, effort and
permission line with its panel, earlier messages with the arrow keys, and dictation
with a menu of microphones.

**Under the composer are the branches** that the session works on. Each opens a menu: to
another branch, to a new one for the session, or to another base for the repository's
branches. Beside them are the lines that the branch's commits change, which open the
workspace's changes, and "Sync main" once the base is behind its remote and can just be
moved on. `chat/branches.rs` in the view models says what shows, and `branches.rs` in
`fleetify-host` asks git every five seconds, and at once when the folder gets another
branch, and does what was picked. Git itself refuses what would lose work.

**On a server, only the modes that it allows can be picked,** from the run panel and with
Shift+Tab. The panel says why the others are off. `remote/run.rs` in the view models knows
what a server allows; the backend decides it again.

**An agent that isn't signed in gets a card that signs it in,** where its turn stopped. Its
own login starts by itself, once for each card, and the card shows what that asks of the user: the
page in the browser, a code to confirm there, or a field for one. Agents that take a key get a
field for it, and those that sign in only in their own window the command to run. Once the user is
signed in, here or anywhere else in the app, every message that waited goes out again and the card
folds away. `chat/agent_sign_in.rs` in the view models says what the card shows, and
`agent_setup.rs` in `fleetify-host` runs the login. Neither writes an address or a code to the log.

**Work that goes to another session shows in the chat it comes from:** that the session is at
it, with the end of what it writes, uses or thinks right now, then what came of it, and what a
session reports by itself. The mark of the session's agent stands beside each, and its name opens
its own chat. `chat/given.rs` in the view models says what they show.

**When Fleet can't tell where a new agent is to work, a card asks:** for one of the user's
servers, for a folder on it, or for one on this computer. An agent that would have more
permissions than the one that asked for it is made only once the user approves it, with all of
its task to read. What was picked stays while the app runs, also when the chat is closed
meanwhile. `chat/spawn.rs` in the view models knows the card, `spawn_cards.rs` in
`fleetify-host` keeps it and makes the agent.

**An image on the web loads once the user presses its button,** as today: its host learns
then that somebody looks at it. `fleetify-desktop` fetches it, never from the user's own
machine or network, and without saying where it is shown.

**What the next message uses up** is in the run panel: the room in the chat, and the windows of
the plan that the agent runs on, each with when it starts over. The ring and the figure under
the composer are the tightest one's. `chat/limits.rs` in the view models puts them together. For
a session on "Auto" the model and the effort are those that its last turn ran with.

**What an agent can reach is in the row** beside "Servers", for one that can be told: "Sandbox"
for what its commands can reach, and "Tools" for which of its tools it may use, asks for, or
never gets. A session that isn't started yet keeps both for its start. `agents/reach.rs` in
the view models says what shows.

**With GitHub connected, the pull requests are there too:** a chip with the one that shows
and the list of all that are open, a ring with its checks, which can be read and run again,
and what can be done with it: open it, merge it, have the session's agent resolve its
conflicts first, or start the next round once a worktree's was merged. Without one,
"Create PR" makes it, with a title and a description that the session's agent writes, or the
user in a dialog. "Review" has the agent read the branch's changes and say in a dialog what
it finds, compared with the base that the row shows; today it is always `main`.
`chat/pulls.rs` in the view models says what shows and when it can be merged, by the same
rules as today, and `branches/pulls.rs` in `fleetify-host` asks GitHub every ten seconds. `making.rs`
beside it makes them.

**The app answers its own commands in the chat:** `/skills`, `/hooks` and `/commands`
list what the agent finds in its folders, `/mcp` the servers as they were found when they
were looked at last, `/diff` shows what isn't committed and `/memory` the CLAUDE.md files.
No agent hears of them. The view models ask the backend (`chat/orders.rs`) and say what is
in each card (`chat/notices.rs`).

**`/help` opens a dialog** with the shortcuts that work in the app, what the user can tell
Fleet, and the commands of each agent. `help.rs` in the view models has the lists.

**`/prompts` opens the saved prompts,** the user's own from the Library and those of the
plugins, to search and to send one. `/prompts <slug>` sends one at once.
`chat/saved_prompts.rs` in the view models finds them.

**At the page's top left is an outline,** a mark for each thing the user said. Under the
pointer the marks list the last sixteen, and a press goes there, or to the start.
`chat/outline.rs` in the view models says what counts.

**Up to four chats stand side by side:** a session that is dragged from the sidebar to a
chat's edge goes beside it, and one in its middle takes its place. Each has its own
workspace, a cross in its header, and an edge to drag. `panes.rs` in the view models has the
rules, and `panes.rs` in the GPUI app and `Chat/PaneGrid.swift` draw them.

**The list button in the header shows the session's details:** where its agent works, with
the user's own rules for it, how full the context is, how the MCP servers stand, the agents
that it started, how long it worked, its dev servers, what it left running, its tools with
every call, the shell's by their program, the files that it wrote and read, and its changes
with their pull request. They are a column beside
the chat, or a card over it while the workspace is open. `chat/details.rs` in the view models
says what is in them, as rows that both apps draw, `programs.rs` and `brands.rs` have the
programs' icons and the servers' logos, and `details.rs` in `fleetify-host` reads the rules,
what the session has used and what changed in the folders of its nested sessions.

The composer's `⋯` and Settings → Theme change how all chats read: Reading, Clean or
Focused, and the view: Normal, Thinking, Verbose or Summary. In Reading and Focused, in
the Normal view, the steps of each turn are folded into "Worked for 42s · 3 steps" under
its answer. Both choices are kept in `ui-state.json`.

**Code has today's colours:** the grammars and themes are Shiki's own
([ADR-0007](adr/0007-content-processing.md#what-changed)). They are found beside the
window's thread, and a block that is still being written keeps those that it has. The two
sides of an edit are coloured by the theme that is on, where today they have the dark
theme's colours in the light one too.

**A session without messages introduces itself,** as today: once it has a folder and its
chat shows, two lines are written, its agent takes a quick look at the project, and the
session gets the name that the agent finds. Whoever writes first is quicker than that. Which
sessions are past it is kept in `ui-state.json`, so one that was cleared doesn't start its
agent by itself. One without a folder has the row of a new session over its composer to pick
one. (`crates/fleetify-host/src/introduction.rs`)

**Math is set as KaTeX does it,** in a line and in a block of its own, with KaTeX's fonts
([ADR-0007](adr/0007-content-processing.md#math), which also says where it differs). What is
copied is its TeX. A README shows math as it is written, as today.

### What it leaves out

These say that they aren't here yet where the user can reach them.

- **In the composer:** the dashed line that runs around the field while a draft is written better. This
  build has nothing that writes it better.
- **Under the composer:** the dialog in which an agent says what to do when a pull request
  couldn't be made. That one never works in today's app either. Why it couldn't is in the
  chat.
- **An SVG image that names another file** doesn't show, and an SVG that is attached has
  its icon in the composer. An agent's text must not make the app open any file.

### What differs on purpose

- **The composer's lines are 22 px high** instead of 21.7, and its text has no
  letter-spacing: GPUI's text area takes neither.
- **Menus and the run panel** fade and shift as they open, without growing.
- **The answers to the app's own commands** stay in the chat until the app is closed. Today
  they go with every return to the chat. The titles have the agent's name, where today's
  have its ID.
- **The card for a new agent** has the light theme's colours in it. Today it is dark there too,
  and hard to read. The agent is in the list at once.
- **The result of work given to a session** has no "Reply" and no "Retry". Today's ask the backend
  for something that it doesn't have, and nothing happens. Neither is there the card on which Fleet
  says what it would do next: no session can be put in the mode for it.
- **`/diff`** also shows what is staged and the new files, as the workspace's changes do.
  Today it says that there is nothing to diff while there are some. It works for a session on
  a server too. `/skills`, `/hooks`, `/commands` and `/memory` say there that they can't
  look, where today they show what is on this computer.
- **`/help`** has the keyboard while it is open; today what is typed goes into the message
  under it. It also lists `/compact` and `/context` for Claude Code and `/compact` for
  Codex, what an agent says itself that it takes when it isn't one of the six listed, and
  says of `/memory` what the app does with it.
- **Commit & push and Merge** ask first when their keys are pressed, and say in the chat what
  they did or why not. Today both happen at once, and a small notice tells of it.
- **Beside other chats:** a session that is open already gets the keyboard when it is opened
  from the sidebar, where today it shows twice. The details are a card in a chat that would
  have no room for its messages beside them, and a press in a chat gives its composer the
  keyboard. The edge between two follows the pointer; today it runs ahead of it.
- **The session's details** say "A server" for a session that works on one, where today's say
  "This Mac" everywhere, and leave out the folder on this computer that it hasn't. What was
  read from the cache and written to it is one number, as the backend counts it. "Create PR"
  asks first, as the button under the composer does, where today it starts at once, and it is
  there when a pull request can be made. A menu without room under its button opens over it.
- **The outline** brings a message under the header; today it ends up behind that.
- **Files that were added** stay for the next message when a command of the app's is sent.
  Today they are gone.
- **A saved prompt** goes out like any other message: it waits behind a turn, and comes back
  to the field when it can't be sent. An empty one says so. While the prompts are read, or
  couldn't be, those of the last time aren't there for Return to send, as they are today.
  The lit row is brought in sight.
- **The presence mark's card** makes room for a suggestion with two lines, where today's
  second line runs into the next one. Its days and prompts also count the chats that
  Fleet's map opened.
- **The head** covers the text behind it instead of blurring it, as today's does for who
  wants less transparency.
- **The serif text of Reading** is in the first of the design's fonts that is installed,
  else in what usually is `serif`: Times New Roman, Liberation Serif, Noto Serif.
- **Slanted text is upright:** the app's Geist has no italics, and GPUI on Linux
  doesn't slant letters itself.
- **A tooltip has one line.**
- **A tool row's background shows whole.** Today it is cut at the message's edges:
  `content-visibility` keeps a message from painting outside its box.
- **The send key stays dark under the pointer** in the light theme. Today its fill
  goes away and leaves a white arrow on light grey.
- **Escape closes the composer's menu** and nothing else. Today it also leaves the
  chat for Fleet.
- **`/effort` names the levels.** Today it prints `[object Object]`.
- **The levels of effort** are those of the session's own agent, where another one
  has a model of the same ID. Today the run panel shows the first agent's.
- **The menu of microphones scrolls** when it is higher than the window, as a sound
  system can list dozens. Today it goes out of the window.
- **Why a dictation failed** stays in the window. Today the end of the line is cut
  off where the composer is near the window's edge.
- **The branch can't change while the agent works,** nor is its base brought up then: the
  agent's files would change under it. Today nothing stops that.
- **A session on a server or in someone else's container** shows no branches. Today the app
  looks for its folder on this computer, and offers to make a repository there.
- **A folder with a commit checked out and no branch** says so. Today it shows the name of
  a branch that isn't there.
- **Merging asks first,** and names the pull request, its branches and what happens to the
  folder. Today one press merges, also a pull request that somebody else made.
- **Merging loses nothing on this computer.** The folder goes to the base as GitHub has it
  then, and the merged branch stays here. Today that branch is deleted, with commits that
  were never pushed, also after merging somebody else's.
- **The next round starts only when it is pressed,** and only when all of the worktree is on
  GitHub. Today it also starts by itself, and what isn't committed is lost.
- **In a narrow chat the row under the composer fits:** the buttons are only icons then, and
  at its narrowest only the session's branch, its pull request, the checks and merging are
  there. Today the row runs out of the composer.
- **No pull request is made unasked.** Today one is made in the background for any branch
  with changes, with everything in the folder, and pushed.
- **"Create PR" says what it commits.** Somebody else's pull request is no reason to hide it:
  the buttons of that one give way until it is picked. It doesn't start from a base with
  commits and no remote, where today's app replaces the history of `main`, nor from one
  where everything is committed, where today's fails and leaves the folder on a new branch.
  And it takes a new name where the branch is there already.
- **"Resolve & merge" merges the pull request it was pressed for,** and only one of the
  session's own branch. Today it merges whichever shows by then.
- **The arrow of the microphone** also shows while the keyboard is on it or on the
  button, and both have a ring then. Today Tab stops at an arrow that nobody sees.

### Checked

As for the sidebar, with a stand-in for the agent's CLI that asks, fails, streams
and calls tools on command.

- **Both themes:** the page at rest, cards and tool rows, the command list, the
  run panel, the plus menu, the permission panel, the answers to `/usage`,
  `/context` and `/plan`.
- **Dark only:** the lists of skills, hooks, commands and MCP servers, a diff that is wider
  and higher than its card, two memory files, and all of them after another chat was open.
- **Dark only:** `/help` in a chat and in a draft: its three parts, scrolled to the end,
  closed by Escape and by a press beside it.
- **Dark only:** the session's details as a column and as a card: a call and a pull request
  that open, rules that are written and saved, the context before and after a turn, and an
  agent that begins and ends; a server's error, a dev server, a command under its program,
  the menu of the changes and "Create PR".
- **Dark only:** the keys to commit and push, merge, pull, open a pull request's page and stop
  all agents, the last one also under the settings.
- **Dark only:** two, three and four chats side by side: dragged to each edge and the middle,
  also over the details, the edge between two, changes beside one of them, and closing one.
- **Dark only:** the outline of a chat with nine messages of the user's: the mark that is
  on, the list, the first one, one in the middle, the last but one and the start.
- **Dark only:** the saved prompts in a chat and in a draft: the keys, a search that finds
  one and one that finds none, sending one, and slugs that aren't there or are empty.
- **Dark only:** opened tool rows, the question panel, a queued message, the file
  list, tooltips, an answer as it streams, earlier messages, a pasted image.
- **Dictation,** in both themes, with silence for a microphone and a stand-in for the
  service that writes it down: the button at rest and with its arrow, the menu,
  listening, writing down, the words where the caret is, and a used-up quota. Dark
  only: a microphone that doesn't open, and the engine on this computer without a
  model.
- **The keyboard:** sending, a new line, the queue, stopping, allowing, the
  permission mode, earlier messages.
- **The styles and views,** dark only: Reading and Focused side by side with today's,
  with a turn opened and closed, and one that ended without an answer. Verbose, Summary
  and the cards in the settings without today's beside them.
- **The branches,** dark only and without today's beside them: both menus, switching, also
  where git refuses, a new branch, another base, syncing, a branch changed from outside,
  a worktree, and the menu while the agent works.
- **The pull requests,** the same way, with a stand-in for GitHub's CLI: the list, the
  checks, running one again, merging, one with conflicts that the agent resolves, one of
  another branch, and the next round, also where a file or a commit is only here. Making
  one, from a branch and from the base, with the dialog and without. A review, with a
  stand-in for the agent.

What is left is at most two pixels up or down in a long message, where the parts of
a pixel that Chromium keeps for each box add up otherwise.

**Not checked:** what the sidebar's list names, dropping files, agents other than
Claude Code, and dictation with a real microphone or a real service.

## Chat on macOS

| Where | What |
|---|---|
| `apps/macos/Fleetify/Chat/ChatPage.swift` | The page of an open session: its head, the transcript, the composer under it |
| `apps/macos/Fleetify/Chat/MessageView.swift` | One message, and the answer that is being written |
| `apps/macos/Fleetify/Chat/Marked.swift`, `Flow.swift` | Markdown, code and tables, and how all of a message's parts follow one another |
| `apps/macos/Fleetify/Chat/Steps.swift`, `StepDetails.swift` | What an agent did, in rows that open |
| `apps/macos/Fleetify/Chat/ChatType.swift`, `TurnFold.swift` | The sizes of each of the chat's styles, and a turn with its steps folded into one line |
| `apps/macos/Fleetify/Chat/Cards.swift`, `Notices.swift` | Cards: files an agent made, pages it read, sign-in, answers to commands |
| `apps/macos/Fleetify/UI/SetText.swift`, `RichText.swift` | Text set with Core Text: lines as high as CSS makes them, links, code in a line |
| `apps/macos/Fleetify/UI/PageTexts.swift`, `PageScroll.swift` | Selecting over all of a page's texts, and a page that follows its end |
| `apps/macos/Fleetify/Model/ChatModel.swift` | What the page shows: a copy of the core's chat, what is open, and the words as they are typed out |
| `crates/fleetify-ffi/src/chat/` | What Swift sees of a chat: its messages as rows and cards, what changed in them, what a tool was given and answered |

A chat is read here, and followed while the agent works. Its name is changed in the
head, and the menu there and in the sidebar can empty it. What is written in it is
[the composer's](#the-composer-on-macos). It has the styles and views of
[the GPUI app's chat](#chat).

SwiftUI's `Text` can't be selected across several of them, and it sets its lines by
the font's own height. So the texts of a message are views of the app's own that draw
with Core Text, and one object knows them all, in their order.

### What it leaves out

- **In the transcript, beside the chat and in its head:** what
  [the GPUI app's](#what-it-leaves-out-2) leaves out.

### What differs on purpose

- **The head** covers the text behind it without a blur, as in the GPUI app.
- **A second-level heading is bold.** Today's weight, 650, isn't among the app's fonts.
- **"Show earlier messages"** counts a folded turn as one.
- **A tool row's background shows whole,** and the answers to the app's own commands differ,
  as in the GPUI app.

### Checked

As for [the sidebar](#window-layout-and-sidebar-on-macos): the Swift code against
stand-ins, and the model over the real core without a window. There, eight sample
sessions with 52 messages were opened one after another: their messages, the markdown
in them, what their tool rows open to, the earlier messages behind the first twelve,
opening the same session twice, and renaming from the chat's menu. Later a session was read
in every style and view: what is folded, what its steps open to, and that the choice is
kept. Then the app's own commands were given in a chat: what each card says, and that all
of them are there after another chat was open. `/help` was opened there too, in a chat and
in a draft, and closed by Escape. The saved prompts were searched and sent there as well,
from their dialog and by their slug. The outline's list was read in a chat with sixteen
messages, and what it opens of the earlier ones. The session's details were read there before
and after a turn, with rules that were saved and a call that opened.

**Fixed on the way:** the core ended the app when something changed in a chat after
its servers had been told. It asked a finished question once more.

**Not checked:** an answer as it streams, in a window; what the pointer and the
keyboard do beyond CI's pictures; very long texts; an agent other than Claude Code.
What to look at first is in [the guide](README.md#what-to-look-at-first-on-a-mac).

## The composer on macOS

| Where | What |
|---|---|
| `apps/macos/Fleetify/Composer/ComposerView.swift` | The whole of it: files and the queued message, panels, the field with its buttons, the line under it |
| `apps/macos/Fleetify/Composer/ComposerField.swift` | The field, an AppKit text view: its keys, what is pasted and dropped, the wash behind a mentioned file |
| `apps/macos/Fleetify/Composer/PresenceMark.swift` | The mark before the field that says what the agent is at |
| `apps/macos/Fleetify/Composer/PresenceCardView.swift` | The card over the mark: what the agent did in this chat, how often the user was here lately, what to ask next |
| `apps/macos/Fleetify/Composer/ServersButton.swift` | The button for the servers whose tools the agent gets, with its menu |
| `apps/macos/Fleetify/Composer/ComposerMenus.swift`, `PickingPopup.swift` | The buttons after the field with their menus; the lists of commands and files |
| `apps/macos/Fleetify/Composer/Tray.swift`, `RunPanel.swift` | What the next message runs with, and the panel that changes it |
| `apps/macos/Fleetify/Composer/BranchStrip.swift` | The branches the session works on, with their menus, what they change, and "Sync main" |
| `apps/macos/Fleetify/Composer/PullStrip.swift` | The pull requests beside them: the chip with its list, the checks, and merging |
| `apps/macos/Fleetify/Composer/Asks.swift` | What the agent asks: its questions, and whether it may use a tool |
| `apps/macos/Fleetify/Composer/Dictating.swift` | Dictation: the arrow beside the microphone's button with its menu, the wave, and why it didn't work |
| `apps/macos/Fleetify/Model/ComposerModel.swift` | What it shows: a copy of the core's, what is open over it, and its keys |
| `crates/fleetify-ffi/src/composer/` | What Swift sees of it: what it shows now, and all that can be done in it |

The core decides what the composer does: what Enter sends or queues, what is picked
from, which model an agent gets, how questions follow one another. Swift tells it what
was typed and pressed, and draws what comes back. The field's text is written from the
core only when the core changed it, so typing never waits for an answer.

A chat opens with the keyboard in the field. Escape closes the list that is picked
from, then what is open, then stops the agent. The keys for a permission (Escape, ⌘↵,
⌘⇧↵) work wherever the keyboard is, but not in another field or under a dialog.

With nothing to send, the button at the end dictates, as set in Settings → Voice. The
core listens and writes down what was said; Swift asks macOS for the microphone first.
The app has the speech engine for this computer, whisper.cpp, as the other two do.

### What it leaves out

- **What was typed isn't kept** when another chat opens, as today.
- **What [the GPUI app's](#what-it-leaves-out-2) leaves out** of the composer and under
  it.

### What differs on purpose

- **Escape closes the composer's menu** and nothing else, **the send key stays dark
  under the pointer** in the light theme, and **the levels of effort** are the
  session's own agent's, as in the GPUI app.
- **The run panel and the menus** fade and shift as they open, without growing.
- **A file in the list** is picked as the mouse is let go, not as it is pressed.
- **Without macOS's permission** for the microphone, a dictation says at once that it
  can't listen. Today it listens to silence.
- **Dictation ends with its chat,** as in the GPUI app, and when the window closes.
  Why one failed stays in the window, and its menu scrolls when there are many
  microphones.
- **The arrow beside the microphone** also shows when the keyboard is on the button.
- **The branches** differ as in the GPUI app: they wait for the agent's turn, there are none
  for a folder that isn't on this Mac, and a commit without a branch says so. So do the pull
  requests: merging asks first and loses nothing here, and no round starts by itself.

### Checked

The Swift code against stand-ins, and the model over the real core without a window,
with a stand-in for the agent's CLI. There: the lists of commands and files, picking
with the keys, a mentioned file, positions after emoji, the permission mode and the
effort, attached files and images, sending, stopping, queueing, a permission that is
allowed, two questions with an answer of the user's own, and earlier messages. And a
dictation, with silence for a microphone and a stand-in for the service: into an empty
field and into the middle of a text, picking a microphone and one that is gone, and
closing the microphone while it opens, while it listens and with its chat. The branches, in a
sample repository with a remote: switching, also where git refuses, a new one, another
base, syncing, and the changes that the counts open. The pull requests, with a stand-in for
GitHub's CLI: the list, the checks, running one again and merging.

**Not checked:** all that needs a Mac and CI's pictures don't show. What it feels like
to type, an input method for Chinese or Japanese, pasting and dropping, the wheel over
the effort, the keyboard's way through the buttons, and the panels for a permission
and for questions as they are drawn. Of dictation: macOS's question for the
microphone, a real microphone and service, and the engine on a Mac. What to look at
first is in
[the guide](README.md#what-to-look-at-first-on-a-mac).

## A new session

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/draft/` | A session that isn't started yet: where it is going to work, its branches, the conversations it can go on with, and the request that starts it |
| `apps/gpui/src/draft.rs` | The draft in the window's state: it opens, is set up, clones what is to be cloned, and becomes a session with its first message |
| `apps/gpui/src/chat/landing.rs` | The line over a composer in the middle of the page, and how both move when the first message comes |
| `apps/gpui/src/chat/composer/setup/` | The row over the composer: the source, the folder, the branch, the worktree and the history, with their menus |
| `crates/fleetify-host/src/containers.rs`, `crates/fleetify-viewmodel/src/container/` | Docker's containers and images; what one is started from, and how a session's container stands |
| `crates/fleetify-host/src/server_folders.rs`, `crates/fleetify-viewmodel/src/remote/folders.rs`, `run.rs` | The folders of a server to pick one from; which agents run there, and what a server allows them |
| `apps/gpui/src/chat/composer/starting.rs` | The first message, and what is said when a folder is missing |
| `apps/gpui/src/fleet/unavailable.rs` | What stands in Fleet's place in a build without it |

"New session" in the sidebar and in the list's menu, Ctrl+T and `/new` open it.

### What it leaves out

- **The row in an empty session of a terminal.** Today it shows there, but nothing in it can
  be changed.

### What differs on purpose

- **What was typed comes back** when a session can't be started, with its files and
  before what was typed since, and the reason stands over it. A user who went on to
  something else is told in a dialog, which opens the session again. Today the
  message is lost.
- **A container of the user's** shows beside its folder as soon as it is picked, with
  whether it runs, and "Detach container" leaves it. Today both come once the session is
  started. There it gets no worktree: its files are in the container.
- **What was filled in for a container** stays when the menu closes. Today it is gone.
  A copy of an agent's sign-in is for that agent: with another one the user is asked
  anew.
- **"Detach container" and "Run locally"** have a line of their own where the row is full.
- **One message starts one session.** Sending again while it is being started does
  nothing. Today it makes a second one.
- **A user who went on to something else stays there** when the session has
  started. Today its chat opens over what they look at.
- **Picking a folder forgets the repository** that was picked before, also one whose
  address is still being checked. Today the repository is cloned all the same.
- **The menu under the title says "Show in Files"** or "File Explorer", as "Open in"
  does.
- **The line over the composer** has the first of these fonts that is installed:
  Segoe UI, Noto Sans, Ubuntu, DejaVu Sans. Today it has the desktop's own. That one
  is often a variable font by now, which GPUI shows in its default weight only.
- **The head's height** gives way little by little as the composer moves down, not
  at once.

### Checked

As for the chat, with repositories and conversations made for the purpose.

- **Both themes:** the page without a folder, the Git tab.
- **Dark only:** the source's menu, the page with a folder, the branches of a folder,
  the conversations, the run panel.
- **Light only:** the menu under the title, and the note of a build without Fleet.
- **Without today's beside it:** starting a session in a folder with a worktree, from
  a conversation and from a clone, sending without a folder, a repository that isn't
  there, a clone that fails, also after going on to another session, searching a
  repository's branches, and switching a folder's branch, also where git refuses.

**Not checked:** a long list of repositories, and picking a folder in the system's own
dialog.

## A new session on macOS

| Where | What |
|---|---|
| `apps/macos/Fleetify/Chat/LandingPage.swift` | The line over a composer in the middle of the page, and how both move when the first message comes |
| `apps/macos/Fleetify/NewSession/SetupRow.swift`, `SetupParts.swift` | The row over the composer: the source, the folder, the branch, the worktree and the history; and what the row and its menus are made of |
| `apps/macos/Fleetify/NewSession/SourceMenu.swift`, `RemoteTab.swift`, `ContainerTab.swift`, `BranchMenu.swift`, `HistoryMenu.swift` | Its menus: where the session works, here, on a server or in a container, the branch it starts from, the conversation it goes on with |
| `apps/macos/Fleetify/Model/DraftModel.swift` | What they show: a copy of the core's, and what is typed in them |
| `crates/fleetify-ffi/src/draft/` | What Swift sees of a session that isn't started yet, its lists and its start |

"New session" in the sidebar and in the list's menu, ⌘N and `/new` open it. Escape
leads back to Fleet, and ⌘W does nothing there, as today.

The core sets the session up, reads what there is to pick from and starts it. A start
goes on whatever the window shows meanwhile. Its chat and its composer are the ones a
session has, so commands, files, dictation and the run panel work the same.

### What it leaves out

- **The row over the composer** of a session that holds no message, as in
  [the GPUI app](#a-new-session).

### What differs on purpose

What differs in [the GPUI app](#a-new-session) does here too, but for the fonts of the
line over the composer, which has the system's own as today, and for the menu under
the title, which says "Show in Finder".

The menus over the row end below the window's top row, and their lists get shorter for
that. Today a long one reaches above the window while the composer is in the middle.

### Checked

The Swift code against stand-ins, and the model over the real core without a window,
with a stand-in for the agent's CLI and without a network. There: sending without a
folder, renaming, a second new session that takes over what was typed, a folder's
branches, switching to one and to one that git refuses, the worktree, the conversations
and going on with one, an address that can't be reached, starting a session in a
folder, and a clone that fails, also after going on to Fleet, from where it opens
again with its message.

**Not checked:** all that needs a Mac and CI's pictures don't show: how the composer
moves down with the first message, the system's window to pick a folder, repositories
of a connected GitHub, and the keyboard's way through the menus.

## Fleet's map

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/fleet/map.rs`, `layout.rs` | What is on the map and where, and the camera: following, fitting, dragging, zooming |
| `crates/fleetify-viewmodel/src/fleet/face.rs` | What a card says, by how much room it has |
| `crates/fleetify-viewmodel/src/fleet/work.rs`, `opened.rs` | What an open card shows of its session, and which cards are open |
| `crates/fleetify-viewmodel/src/fleet/selection.rs`, `nav.rs` | What is selected, and the ways there by key |
| `crates/fleetify-viewmodel/src/fleet/lines.rs`, `motion.rs`, `edges.rs` | The lines, how everything comes, moves and goes, and what waits out of sight |
| `crates/fleetify-viewmodel/src/fleet/island.rs`, `feed.rs` | What the island says in turn, and what happened across the fleet |
| `crates/fleetify-viewmodel/src/fleet/control/` | What the control centre lists and says, its search and commands, what can be done from it, and how it is gone through |
| `crates/fleetify-viewmodel/src/usage.rs`, `chat/live.rs` | How much of each plan is used, how each agent ran, and what one goes through at the moment |
| `apps/gpui/src/fleet/scene.rs` | The map in the window: it follows the chats and the figures, and takes the pointer and the keys |
| `apps/gpui/src/fleet/open.rs` | Opening and closing cards, and what is done in them: answering, sending, going on to the next |
| `apps/gpui/src/fleet/body.rs`, `questions.rs`, `menu.rs` | What an open card shows, the questions of an agent, and the menu on a card |
| `apps/gpui/src/fleet/island.rs`, `gauge.rs`, `feed.rs`, `help.rs` | The island at the top with its round marks, the activity and the sheet of keys |
| `apps/gpui/src/fleet/dock.rs`, `control/` | The island's frame, which grows into the control centre, and the control centre |
| `apps/gpui/src/fleet/deeds.rs` | What the control centre asks of the map |
| `crates/fleetify-viewmodel/src/fleet/turn.rs`, `ask.rs`, `bar.rs` | Who a message under the map goes to and what goes along with it, what Fleet asks, and the bar on the composer |
| `apps/gpui/src/fleet/talk.rs`, `own.rs` | Who the composer writes to, and the session behind Fleet's own chat |
| `apps/gpui/src/fleet/bar.rs`, `peek.rs`, `mention.rs`, `chat/composer/hub.rs` | The bar on the composer, what Fleet said last in full, the list behind an `@`, and what the composer has more of under the map |
| `apps/gpui/src/fleet/empty.rs`, `notes.rs` | The page before there is an agent, and what it says about early access and other apps' sessions |
| `apps/gpui/src/fleet/wires.rs`, `cards.rs`, `card.rs`, `overlay.rs` | What draws it: the lines and the hub, the cards, a card's face, what lies over the map |

Fleet is not part of this repository's build, which shows the note that stands in
its place. The map is for a build that has it.

A click selects a card and opens it, and a click on its face closes it. One that waits
for the user opens as it is selected. Space opens and closes it too, `C` all of them, a
double click all of a project. Enter and `O` go into its session, and Shift+O opens the
session's own page. `A` and `D` answer a permission, the digits and Enter a question. A right click
opens the card's menu. The map is dragged, scrolled and zoomed. The digits, the arrows,
`J`, `K`, Tab, `N`, `H`, `Z`, Backspace, `+`, `-` and `0` go around on it as they do
today.

The island at the top says how many agents run, wait and failed, and lets only those
stay in sight. Beside it stands what the user should know now, one thing after another:
a plan near its limit, an agent that tries again or whose context is nearly full, the
longest wait, what finished and the longest run. What the map has to say passes through
it. `L` opens the activity and `?` the sheet of keys.

Under the pointer, at a press, with `/` or with Ctrl+K the island opens into the control
centre: what needs the user, the agents, the projects, how the agents perform, the
accounts, Fleet's settings, and the servers and keys. A row is picked with the arrows,
its actions with the right arrow, and Enter does what stands first. What is typed
searches all of it and the map's commands, and the map dims what it doesn't find.

Under the map stands the chat's composer. It writes to the selected agent, to all that
are picked, to every one that works, or, with none of them, to Fleet. The bar on it says
who that is and what can be done with them, and what the keys do while they are used.
`R` goes there from a card. What the user writes to Fleet first starts Fleet's own
session, which is on neither the map nor the list; its last answer stands in the bar, and
in full over it, with what Fleet does and thinks while it still writes. Before there is an agent, the page shows the programs that were found
and four ways to start.

### What it leaves out

- **In the control centre:** the map's look, and the commands for the look, the island and the
  demo.
- **The blur** behind what lies over the map. It is solid instead.

### What differs on purpose

- **A flick** goes as far as the pointer was fast. Today it goes by the pointer's
  last step, however long that took.
- **A double click** is one on what its first click was on. Today the first click can
  move a project's name away, and the second then falls beside it.
- **A long command or output in an open card** scrolls with the wheel. Today the map
  takes the wheel, and its end can't be reached.
- **An answer that is being written** is plain text in an open card, and formatted once
  it is there.
- **An answer picked with a digit** shows as picked in the card if that is open. Today it
  only does in the bar.
- **A key that is held down** answers once. Today `A` and `D` go on with what the agent
  asks for next. The second press of a double click on "Allow" doesn't answer either.
- **"Always allow"** isn't there when it can't be kept, as in the chat.
- **After an answer by key** the map stays on a card that asks for the next thing. Today
  it goes on to another one, or says that nothing waits.
- **A card's menu** fades in without growing, and buttons don't shrink while they are
  pressed: GPUI doesn't scale elements.
- **The sheet of keys and the search button** say Ctrl+K on Windows and Linux. Today they
  say ⌘K everywhere.
- **Showing only the agents in one state** ends when none is in it any more. Today the
  whole map stays dim.
- **"Retry 2/10"** goes from the island once the model answers, and a switch to another
  model isn't called a retry. Today both stand there.
- **The control centre's keys** read Ctrl+ on Windows and Linux. Today they read ⌘
  everywhere.
- **The control centre's sections** scroll to the one that is picked. Today the last one
  is cut off at the edge.
- **Escape in the editor of Fleet's rules** goes back to the search, and what is written
  stays, also when the control centre closes. Today Escape closes it, and the text is
  lost.
- **Enter that is held down in the control centre** does one thing. Today its repeats
  confirm what is asked again. An action that is picked or asked again is let go of when
  its row or itself goes. Today what comes in its place is pressed.
- **Once a field in the control centre has the keyboard,** it stays open when the pointer
  leaves. Today it closes, and a budget that is typed is lost. It is also lost today while
  another change is still on its way.
- **While something is typed among the control centre's details,** the pointer over its
  list picks nothing. Today another row takes the field away, and what is typed next goes
  to the map as its keys.
- **A budget that couldn't be set** goes back to the one that applies. Today it stays in
  its field.
- **Fleet's rules** say when they couldn't be read or saved. Today a failed read looks
  like an empty file, which saving would then put in its place.
- **The providers' keys** stand in the order of their names.
- **The sheet of keys** fades in without growing.
- **The light around the selected hub** follows the letters' line, not each letter.
- **A message to agents** goes at once. Today it waits while Fleet's own turn runs, and
  then goes to whoever is selected by that time.
- **The message to every working agent** is off once Fleet isn't selected any more. Today
  the bar still says that it goes to all of them, while it goes to Fleet alone.
- **"Reply" and "Message all working"** let go of the cards that are picked. Today the
  message goes to those.
- **A double click on "Stop all"** only asks whether to stop them. Today its second press
  confirms.
- **Fleet's last answer** leaves out what Fleet writes for the app to carry out. Today that
  shows on the bar's line.
- **How the agents run** is what was picked last, also after two quick changes, and what
  Fleet has after one that failed. A dictation goes on while Fleet's session starts.
- **`/status`, `/stop` and `/restart`** answer before Fleet has a session of its own too.
  Today they say nothing then.
- **The question about other apps' sessions** stands over the composer. Today it lies
  across the bar on it.
- **The programs on the empty map** stand in the settings' order. Today their order
  changes from one look to the next.
- **The bar and the empty map's buttons** don't shrink while they are pressed, and the
  dashes around the buttons are as long as GPUI draws them.
- **Texts of several lines** stand up to a pixel off, as GPUI places each line on a
  whole pixel.

### Checked

Side by side with today's app, on a copy of made-up sessions, in a build with
Fleet's features on.

- **Both themes:** the whole map, cards from near and far, a card that waits, the
  selection, the numbers, a chip for what is out of sight, and an open card.
- **One theme only:** in the light one, open cards that want a permission, ask questions
  or failed; in the dark one, an open card with a plan and with a change that is shown.
- **Dark only:** how the map comes in, agents at work, a project's finished sessions
  folded and unfolded.
- **Light only:** a card and a station under the pointer.
- **The island** in both themes, at rest, under the pointer and while an agent runs, the
  activity and the sheet of keys.
- **The island without today's beside it:** the three ways to show only some agents, the
  notes, "Re-center", stopping every agent, the count of what is new, and going to an agent
  from the activity.
- **The control centre** in both themes: the overview, the agents, the performance and the
  effort for new sessions; in the dark one alone, the projects, the accounts, the other
  settings and what a search finds; in the light one alone, the servers and keys, and the
  actions with the keyboard on them, one asked again.
- **The control centre without today's beside it:** opening it with the pointer, with a
  press and with keys, and each way to close it, going through sections, rows and actions
  by key, allowing, going to an agent on the map and in its chat, a new session in a
  project, an agent's permissions, effort and budget, the effort for new sessions, saving
  the rules, and a narrow window.
- **Without today's beside it:** dragging, the wheel, a double click, a click on the
  hub, Escape, opening a session and coming back; in open cards allowing and answering by
  key, picking and typing an answer, "Skip", an answer as it is written, "Continue", a held
  key and a double click on "Allow" with more to answer, a long changed line, opening a
  card that is out of sight, and from the menu "Pin" and copying the path.
- **The composer under the map** in both themes: the bar for Fleet, for one agent and for
  several, Fleet's last answer, the modes, the models, the list behind an `@`, and the
  empty map with the note on early access; in the dark one alone, a question of Fleet's.
- **The composer without today's beside it:** the first message to Fleet, also one that
  failed while another page was open, one to a selected agent and to all that work, "Reply"
  with other cards picked, answering Fleet, allowing and answering on the bar for a closed
  card, `/status`, choosing a mode, how the agents run, also several times in a row, a model
  and an effort, also with the wheel, "Stop all" with a double click, dictating without
  sound to a stand-in for the service while Fleet's session starts, the four ways to start,
  the question about other apps' sessions, and a narrow window.
- **At rest** the map draws nothing. While an agent works, the window's thread takes
  about a third more than it does for a chat whose agent works (43 % and 32 % of a
  core, in a debug build that draws without a graphics card).

**Not checked:** a trackpad, what is said after a while out of sight, more than two
columns of projects, a session that Fleet started for another one, an open card with
sub-agents, and one on a remote server; in the island, a plan near its limit, an agent
that tries again; in the control centre, a plan's limits, a project's pull request, the
servers of an agent, a failed save, and reduced motion; under the map, adding files,
dictating with a real microphone, "Refine only" with a build that can do it, and a
permission that Fleet asks for.

## Fleet's map on macOS

| Where | What |
|---|---|
| `apps/macos/Fleetify/Fleet/FleetMapView.swift` | The page: the header, the map or what is there before it, the composer's place, the map's layers, the projects' names, the rows of finished sessions and the ring around what is selected |
| `apps/macos/Fleetify/Fleet/FleetSurface.swift` | The view over the cards: the pointer, the wheel, a pinch, hints, and the display's frames |
| `apps/macos/Fleetify/Fleet/FleetCardView.swift`, `FaceRows.swift` | A card and what it says |
| `apps/macos/Fleetify/Fleet/FleetCardBody.swift`, `FleetCardQuestions.swift`, `FleetCardTimeline.swift` | What an open card shows: what its agent asks, what it is about, its steps and answers, and the files it changed |
| `apps/macos/Fleetify/Fleet/FleetCardParts.swift` | What those are drawn with, as large as the map is near |
| `apps/macos/Fleetify/Fleet/FleetCardMenu.swift` | The menu on a card |
| `apps/macos/Fleetify/Fleet/FleetWires.swift` | The lines, the stations and the hub |
| `apps/macos/Fleetify/Fleet/FleetIsland.swift` | The island at the top, with its rings and what it says in turn |
| `apps/macos/Fleetify/Fleet/FleetDockView.swift`, `Model/FleetDock.swift` | The island's frame, which grows into the control centre, and when it opens and closes |
| `apps/macos/Fleetify/Fleet/FleetControlView.swift`, `FleetControlBlocks.swift`, `FleetControlParts.swift` | The control centre: its sections, its list, the details of a row with what can be done there, and its foot |
| `apps/macos/Fleetify/Model/FleetControlModel.swift` | What it shows, taken from the core, its fields and its keys |
| `apps/macos/Fleetify/Fleet/FleetPanels.swift` | The activity and the sheet of keys |
| `apps/macos/Fleetify/Fleet/FleetBarView.swift`, `FleetLineView.swift` | The bar on the composer: whom a message goes to, what is known of them and what can be done, and what Fleet said last |
| `apps/macos/Fleetify/Composer/FleetHubRow.swift` | The row under the composer's field: Fleet's mode, what it runs with, and their menus |
| `apps/macos/Fleetify/Fleet/FleetEmptyMap.swift`, `FleetGreetings.swift` | The page before there is an agent, and what it says about early access and other apps' sessions |
| `apps/macos/Fleetify/Model/FleetTalk.swift` | Fleet's own chat with its composer, the bar on that and the last exchange, for as long as the page shows |
| `apps/macos/Fleetify/Fleet/FleetOverlay.swift` | What lies over the map, and the note of a build without Fleet |
| `apps/macos/Fleetify/Model/FleetMapModel.swift`, `FleetCards.swift` | What they show, taken from the core frame by frame, and what is done in the cards |
| `crates/fleetify-viewmodel/src/fleet/talk.rs`, `access.rs`, `bar.rs` | Whom the composer writes to, how the agents run that Fleet starts, and what the bar says, for both apps |
| `crates/fleetify-viewmodel/src/fleet/passing.rs`, `keys.rs` | What the island shows from moment to moment, and the rows of the sheet of keys, for both apps |
| `crates/fleetify-viewmodel/src/fleet/stage.rs`, `wires.rs`, `unfold.rs`, `answer.rs` | What the map does with the pointer, the keys and time, how its lines look from moment to moment, and how an agent is answered on it, for both apps |
| `crates/fleetify-ffi/src/fleet/`, `composer/hub.rs` | What Swift sees of it |

The core moves the map: Swift tells it what the pointer and the keys do, gives it the
display's frames while something moves, and draws what it answers. While an agent works,
its lines breathe at up to 30 frames a second. At rest no frame is asked for.

This repository's build shows the note that stands in Fleet's place.
`FLEETIFY_FLEET_PREVIEW=1` shows the map in a
[development build](README.md#running-the-macos-app).

A click selects a card and opens it, and a click on its face closes it. With Shift or ⌘ it
picks several. One that waits for the user opens as it is selected. Space opens and closes
it too, and `C` all of them. In a card that is selected, open or not, `A` and `D` answer a
permission, the digits and Enter a question. A right click opens its menu. The core says
what a card shows and how far it is open; Swift tells it how high that is. The map is
dragged, with the middle button too, scrolled, pinched, and zoomed with ⌘ or Control and
the wheel, but a long command in a card takes the wheel first. Enter and `O` go into the
selected session. The digits, the arrows, `J`, `K`, Tab, `N`, `H`, `Z`,
Backspace, `+`, `-`, `0` and Escape do what they do today.

The island says the same as [the GPUI app's](#fleets-map), and its words let only some
sessions stay in sight. Under the pointer its end shows what can be done at once: a new
agent, stopping every agent, the activity and the search. `L` opens the activity and `?`
the sheet of keys.

Under the pointer, at a press, with `/`, ⌘F or ⌘K the island opens into
[the control centre](#fleets-map), which the core goes through for both apps: Swift
tells it which row, action or key was meant, and draws what it answers.

Under the map stands [the chat's composer](#the-composer-on-macos), which writes to the
same agents as [the GPUI app's](#fleets-map), with the same bar on it: the core decides who
that is, and what a message to Fleet means. Enter leads into an agent or into Fleet, which
[a section of its own](#fleets-chat-and-going-into-an-agent-on-macos) tells of. The page before there is an agent, the note on
early access and the question about other apps' sessions are the same too. While the user
writes in the composer, the map doesn't hear the keys; Escape leads back to it.

### What it leaves out

- **In the control centre:** what the GPUI app leaves out there.
- **On the composer:** what the GPUI app leaves out on its bar, and selecting text in Fleet's
  last answer. It is drawn smaller there, and a press wouldn't find the letters under it.
- **The blur** behind what lies over the map. It is solid instead.

### What differs on purpose

A flick, a double click, what is done in open cards, what the island says of an
agent that tries again, and the control centre's keys, fields and rules, as in
[the GPUI app](#fleets-map); a card's menu grows as today's does. The hints are macOS's
own. With Keyboard navigation on in the system's settings, Tab goes from button to button
as in every window, and `N` alone steps through what waits.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, in a
build with Fleet's surfaces on, with made-up sessions, a stand-in for the agent's CLI and
without a network. There: how the map comes in, the pointer over a card, a station and the
empty map, a click, picking, a drag, the wheel, a zoom, every key, a held Enter, going into
a session and coming back, an agent that waits and one that works, the chip for what is out
of sight, the note on what happened meanwhile, reduced motion, a smaller window, and the
build without Fleet. In open cards: opening and closing with a click, a double click and
Space, how they make room, allowing with `A`, two questions with an answer picked and one
typed, what came of a step, "Continue", and from the menu "Pin" and "Fork". In the island: a
plan near its limit, the longest wait, what finished, the notes, showing only what waits,
"Re-center", stopping every agent, what is new, going to an agent from the activity, and the
keys of the activity and of the sheet. In the control centre: opening it with the
pointer, a press and keys, and each way to close it, every section with its details,
going through rows and actions by key, the search and what the map dims for it, allowing,
an agent's permissions, effort and budget, one that couldn't be set, a budget that is
typed when the settings open, saving the rules many times in a row, a new session in a
project, going to the accounts and to an agent's page. Of the composer: writing to a selected
agent, to every one that works and to Fleet, Fleet's first message in a home without a
session, its answer as it is written and once it is there, opening and closing the last
exchange, allowing from the bar with the card closed, `/status` and `/new`, whom `@` lists,
the modes, how Fleet's agents start, a new session from a repository, the menu over the
bar's `…`, Escape, and the programs that were found.

**Not checked:** all that needs a Mac and CI's pictures don't show: how it moves, a trackpad,
the pointer's shapes and the hints, how much of a core the breathing lines take, a card that
says much, with servers, a plan or changed lines, and VoiceOver. In open cards also an
answer as it is written, sub-agents, a changed file, the wheel over a long command, typing
an answer, "Stop", and copying from the menu. In the island how its rings, digits and facts
move, and an agent that tries again or whose context is nearly full. In the control centre
how it grows out of the island, the pointer over its rows and actions, typing in its
fields, the wheel, and rules that couldn't be saved. Of the composer how the last exchange
opens under the pointer, the wheel over the model, dictation, files that are dropped, a
second permission right after the first, the question about other apps' sessions, and the
note on early access, which only a build that has it shows.

## Fleet's chat, and going into an agent

| Where | What |
|---|---|
| `apps/gpui/src/fleet/page.rs` | Fleet's page: the map, the page before there is an agent, or Fleet's chat, and what the user is inside of |
| `apps/gpui/src/fleet/dive.rs` | Going into an agent or into Fleet and out again, as the shared `crates/fleetify-viewmodel/src/fleet/dive.rs` says it looks |
| `apps/gpui/src/fleet/cockpit.rs` | An agent's page: its name, what can be done with it, what it is doing, and its chat |
| `apps/gpui/src/fleet/facts.rs` | What is known of a session: its branch, changes, model and context. The bar on the composer shows it too |
| `apps/gpui/src/fleet/welcome.rs` | What Fleet's chat shows before anything is said: the greeting, four ways to start and the programs that were found |
| `apps/gpui/src/chat/landing.rs` | Where a composer stands: in the middle, at the end, or over the map, and the way between |

Going into an agent moves the map's camera onto its card while its page fades in. The
page has the agent's chat with its own composer, what it is doing at the moment, and at
the top its name with Stop, Restart, Fork, Pin, Rename, Reset and Archive. Reset and
Archive ask once more. Going into the hub shows what was said with Fleet, over the
composer that is under the map. Escape, or "Fleet" or "Map" at the top, goes back out to
where the map was.

Inside, Tab and `N` go on to the next agent that waits, `A` and `D` answer a permission,
`R` or Enter goes to the composer, `H` goes back to the hub, and `/` or Ctrl+K to the
search.

The switch in the sidebar shows Fleet's chat as a page of its own. It also stands in
place of the empty map once something was said to Fleet.

### What it leaves out

- **The page's growing** from 94 % as it comes. GPUI can't scale an element. The map
  behind it does come closer.
- **The blur** behind the header of Fleet's chat, which covers what is under it instead.

### What differs on purpose

- **The menu behind `…` and the field for a new name** show whole. Today the header cuts
  them off.
- **When something at the top fails,** a dialog says so. Today the header hides that.
- **`/` and Ctrl+K go back out** before the search opens. Today it opens unseen under the
  page and pushes that aside. `L` and `?` do nothing inside; today they open unseen too.
- **`R` and Enter inside an agent** go to its composer. Today they go to Fleet's, which
  can't be seen.
- **A digit goes to the composer** inside an agent that asks something, where the question
  is answered. Today it picks an answer unseen, which Enter then sends.
- **After an answer the page stays** while the user writes to the agent. Today it goes on to
  the next one that waits, and the text is lost.
- **The programs that were found** stand in the settings' order, as on the empty map.

### Checked

As for the map.

- **Side by side in both themes:** an agent that is done, Fleet's chat as a page, and the
  greeting with a way to start under the pointer. In the dark one alone, being inside
  Fleet.
- **Without today's beside it:** how a page comes and goes, an agent that waits, works or
  was never asked anything, going on to the next with Tab, allowing with `A`, a new name,
  Pin, Fork, Archive, Reset as far as it asks again, writing to an agent and to Fleet from
  inside, Escape while they work, `I`, `H`, `/`, Ctrl+K, a digit while an agent asks, a double click
  on Fork, writing right after an answer, a narrower window meanwhile, the first message to Fleet
  with the composer's way down, and being inside Fleet in a narrow window. Going in and out with
  reduced motion was tried with that switched on in the code, not in the system's settings.

**Not checked:** Stop, Restart and Reset carried out from an agent's page, one that
fails, denying with `D`, adding files and dictating inside an agent, and a trackpad.

## Fleet's chat, and going into an agent on macOS

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/fleet/dive.rs` | Going in and out again: the camera, what fades when, and what the keys do inside, for both apps |
| `crates/fleetify-viewmodel/src/fleet/cockpit.rs` | What an agent's run amounts to, in one line, for both apps |
| `crates/fleetify-ffi/src/fleet/dive.rs` | What Swift sees of both |
| `apps/macos/Fleetify/Fleet/FleetMapView.swift` | Fleet's page with what it has under its header, and the map as it comes closer |
| `apps/macos/Fleetify/Fleet/FleetTalkPage.swift` | Where the composer stands: under the map, in the middle, or under Fleet's chat, and what is over and under it before anything is said |
| `apps/macos/Fleetify/Fleet/FleetCockpitView.swift` | What is in front of the map: an agent's page or what was said with Fleet, their header and the menu there |
| `apps/macos/Fleetify/Model/FleetCockpit.swift` | An agent's page while the user is inside, and which composer and chat show |

It is as in [the GPUI app](#fleets-chat-and-going-into-an-agent), with the same keys. The
core says how far the user is in or out, and Swift draws that for each frame of the way.
Behind a page the map asks for no frames unless something on it moves, and it isn't drawn.

The map and the chat are one page with one composer, which goes along when the switch in
the sidebar turns: one leaves a little smaller and softer, the other comes from a touch
larger. The page of an agent grows from 94 % as it comes, as today.

### What it leaves out

- **The blur** behind the header of Fleet's chat, as behind [a chat's](#chat-on-macos).

### What differs on purpose

What differs in [the GPUI app](#fleets-chat-and-going-into-an-agent) differs here too. With
Keyboard navigation on in the system's settings, `N` goes on to the next agent that waits,
and Tab goes from button to button.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos). There: the way in and out frame by frame, also with reduced
motion, an agent's page with its chat, what its line says while it works, waits and is done,
going on to the next with `N`, allowing with `A` and denying with `D`, staying while
something is written, a digit while an agent asks, Escape while one works, `I`, `R`, `H`,
`/` and ⌘K, a new name, Pin, Reset, Archive, the menu, Fleet's chat as a page, a message
there and its answer, going into Fleet and from there into an agent, and turning the switch
while the user is inside.

**Not checked:** all that needs a Mac and CI's pictures don't show: how it moves, the
greeting with its ways to start, the keyboard as it goes from the page to a field and back,
selecting text on a page in front of the map, Stop, Restart and Fork from the header, one
that fails, and VoiceOver.

## Fleet's panel

| Where | What |
|---|---|
| `crates/fleetify-client/src/protocol/ledger.rs` | What a session did and used, what the routers picked, and what Fleet is asked and keeps about the user |
| `crates/fleetify-viewmodel/src/fleet/panel/mod.rs` | What the panel shows of it: the figures, the remarks, the sessions, the news and a session's page, for both apps |
| `crates/fleetify-viewmodel/src/fleet/panel/read.rs`, `ask.rs`, `memory.rs` | Reading what the sessions did, questions to Fleet, and what it knows about the user with the changes under way, for both apps |
| `apps/gpui/src/fleet/panel/mod.rs` | The panel in the window: what it reads and when, and what can be done from it |
| `apps/gpui/src/fleet/panel/strip.rs`, `rows.rs` | The figures, the remarks and the router; the sessions and the news |
| `apps/gpui/src/fleet/panel/ask.rs`, `memory.rs` | Asking Fleet, and what it knows about the user |
| `apps/gpui/src/fleet/panel/detail.rs` | A session's page: its cost, tasks, tool calls, files, memory and activity |

The button at the top right of Fleet's page opens it beside the map or the chat, and its
left edge makes it wider or narrower. It has how many agents there are and what they
used, what Fleet noticed, a question to Fleet, what Fleet knows about the user, the
sessions and what they did last. A session opens its page, and a right click its menu. A
running one can be stopped where it stands.

### What it leaves out

- **Decisions, reports and what Fleet itself spent:** they come from Fleet's own analysis,
  which isn't here yet.
- **The panel's growing** from 98.5 % as it comes. GPUI can't scale an element.

### What differs on purpose

- **A session's menu** opens at the pointer. Today it opens outside the window.
- **"Delete"** deletes, and asks as the sidebar does. Today it says that it can't be undone,
  and only archives.
- **"Review"** beside the sessions that nobody touched asks whether to archive them, as
  "Archive idle" does. Today it does nothing.
- **"Archive idle"** leaves out Fleet's own session and those that work, wait or failed.
  Today it takes everything that nobody touched for a day.
- **Fleet's own session** can't be renamed: the backend knows it by its name. Today's app
  puts the name back.
- **What Fleet knows about the user:** when it can't be read or changed, the panel says so.
- **The panel's width** leaves the page beside it 360 px where the window allows it, not only
  while its edge is dragged.
- **It reads its figures** only while it is open and the window can be seen. Today it does
  all the time.
- **A session's page** starts at its top, and the list is where it was afterwards.
- **The model's name** in the composer gives way when the panel leaves little room, as it
  does today.

### Checked

As for the map.

- **Side by side in both themes:** the whole list, with sessions that wait, failed or were
  left alone, the router, asking Fleet, the form for what it knows, and a session's page
  with its tasks and memory. In the light one alone: an answer of Fleet's, changing and
  forgetting what it knows, a session that works, an output opened on a page, and the
  panel without a session.
- **Without today's beside it:** a session's menu, "Stop" on a running session, the
  questions before stopping all, archiving the idle ones and deleting, "Open chat", the
  widest and the narrowest panel, going into an agent and out again, and leaving Fleet's
  page and coming back. Fleet's answer came from a stand-in.

**Not checked:** stopping all, archiving and deleting carried out from the panel, a
question that fails, a session in a terminal or in the background, reduced motion, and a
trackpad.

## Fleet's panel on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/fleet/panel/` | What Swift sees of the panel, and the reads that go on while it can be seen |
| `apps/macos/Fleetify/Model/FleetPanelModel.swift` | What it shows, what is typed in it and what of it is open, for as long as Fleet's page shows |
| `apps/macos/Fleetify/Fleet/FleetPanelView.swift` | Its place beside the page with the edge that is dragged, its title and its list |
| `apps/macos/Fleetify/Fleet/FleetPanelRows.swift` | The figures, the remarks and the router; the sessions and the news |
| `apps/macos/Fleetify/Fleet/FleetPanelAsk.swift` | Asking Fleet, and what it knows about the user |
| `apps/macos/Fleetify/Fleet/FleetPanelPage.swift` | A session's page: its cost, tasks, tool calls, files, memory and activity |
| `apps/macos/Fleetify/Fleet/FleetPanelParts.swift` | What those are drawn with, and the mark for how a session stands |

It is [the GPUI app's panel](#fleets-panel), with the same button, sizes and words. What it
says and how wide it may be comes from the core that both share. Closed, it reads nothing,
and keeps what is typed in it and where it was scrolled to. The page beside it ends at its
own edges while the panel is open, so that the island is cut off where it is wider.

It comes in from the right when Fleet's page is opened with it, and grows from 98.5 % as
today. Core Animation turns the ring of a session that works and has the two bars of one
that waits breathe.

### What it leaves out

- **Decisions, reports and what Fleet itself spent,** as in the GPUI app.

### What differs on purpose

What differs in [the GPUI app](#fleets-panel) differs here too. While a menu is open over
Fleet's page, the map doesn't hear the letters that the menu has no row for.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos). There: how wide it is in three windows, at its widest and
at its narrowest, the list before and after the first read, a session's page and back, a
session that works and "Stop", its menu with the letters that it has and those that it
hasn't, the questions before stopping all, archiving the idle ones and deleting, "Catch me
up" with an answer from a stand-in and without one, adding, correcting and forgetting what
Fleet knows, a change that fails, going into an agent and out again, and leaving Fleet's
page and coming back.

The GPUI app was tried again, as its panel uses what was moved to the core: the list, a
question and its answer, adding, correcting and forgetting, a session's page, and the
widest and the narrowest panel.

**Not checked:** all that needs a Mac and CI's pictures don't show: how the panel and the
page beside it move, dragging its edge, the ring and the bars, the caret in a field that is
corrected, the hints, a session in a terminal or in the background, one with a budget,
tasks or a branch of its own, reduced motion, and VoiceOver.

## Fleet's planner

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/fleet/plan/mod.rs` | Which message is a goal, the plan the user agrees to, and what is said about it, for both apps |
| `crates/fleetify-viewmodel/src/fleet/plan/planner.rs` | What follows from what: planning, agreeing, giving out, a new agent, and a newer goal, for both apps |
| `apps/gpui/src/fleet/planner.rs` | Carrying that out, and the box over the composer |
| `apps/gpui/src/chat/composer/hub.rs` | The note that the next message is a goal |

In the modes "Co-pilot" and "Auto" a message to Fleet is a goal: Fleet plans which
agent does what for it. With "Co-pilot" the user reads the plan first, may leave out
tasks, and gives out the rest; with "Auto" they go out at once. The box then follows how
far each agent is. When no agent fits, the user picks a folder, and a new agent works on
the goal there. Messages to an agent and the app's own commands go where they always do.

### What it leaves out

- **Fleet's mode in the control centre,** as [on the map](#fleets-map).

### What differs on purpose

- **When the tasks can't be given out,** a notice says why, and the tasks that were left
  out stay out. Today nothing is said, and they are back.
- **While the tasks are given out,** the box says that Fleet plans. Today it is empty.
- **When a new agent was started but didn't get the goal,** the goal is offered for that
  agent. Today the next try starts another one.
- **A newer goal** has the box, also when the plan of the one before comes later. Today
  the older plan then shows. With "Auto" the older one's tasks still go out, and a notice
  says when they can't.
- **When the system's window to pick a folder can't open,** a notice says why.
- **What was attached to a goal** stays in the composer, as a plan is made of words alone.
  Today it is lost.
- **The note about the next message** goes while an agent is selected, as the message is
  for that agent. Today it stays.
- **A long plan** scrolls. Today it grows out of the window.
- **The box** comes in without growing.

### Checked

Side by side with today's app, with a stand-in for the planner.

- **Dark:** the note, planning, a plan, and the agents waiting, at work, done and failed.
- **Both themes:** the note, and a goal that no agent fits.
- **Without today's beside it:** leaving out a task, a planner that can't be reached,
  tasks that are refused, "Auto", a second goal while the first is planned, a new agent,
  also one that didn't get the goal, a selected agent, the composer's lists over the box,
  another page and back, a long plan while the window's height changes, and a second goal
  with "Auto".

**Not checked:** a real planner, the system's window to pick a folder (a stand-in answered
for it, also with an error), a goal with something attached, the box on the empty map and in
Fleet's chat once something was said there, reduced motion, and a trackpad.

## Fleet's planner on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/fleet/planner.rs` | Carrying out what the shared planner says, for as long as the app runs, and what Swift sees of it |
| `crates/fleetify-ffi/src/composer/hub.rs` | Handing a goal from the composer to it, and the note that the next message is one |
| `apps/macos/Fleetify/Model/FleetPlannerModel.swift` | What the box shows and what can be done in it, on whichever page the user is |
| `apps/macos/Fleetify/Fleet/FleetPlanBox.swift` | The note and the box over the composer |

It is as in [the GPUI app](#fleets-planner), with the same steps from the shared core. The
two modes that plan can be chosen under the composer's field. A goal goes on while another
page shows, or while the window is closed; what goes wrong meanwhile is told wherever the
user is. How far the agents are is asked only while the box can be seen.

### What it leaves out

- **Fleet's mode in the control centre,** as [on the map](#fleets-map-on-macos).

### What differs on purpose

What differs in [the GPUI app](#fleets-planner) differs here too, but for the box: it grows
from 98.5 % as it comes in, as today.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos), with a stand-in for the planner. There: the note, also with
an agent selected, a plan, leaving out a task, agreeing, the agents waiting, at work, done and
failed, tasks that are refused, a planner that can't be reached, a goal that no agent fits, no
folder and a folder for a new agent, a second goal while the first is planned, dropping one,
"Auto", also with a goal that nobody fits while a newer one shows, a refusal while a chat is
open, `/help`, and the window closed and opened again.

The GPUI app was tried again, as its planner uses what was moved to the core: a plan, leaving
out a task, giving out the rest and following it, a long plan that is refused, one in Fleet's
chat before anything is said there, and a goal that no agent fits.

**Not checked:** all that needs a Mac and CI's pictures don't show: how the box comes in and
scrolls, the map making room for it, the system's window to pick a folder, a goal with
something attached, the box in Fleet's chat and on the empty map, a real planner, reduced
motion, and VoiceOver.

## Library

| Where | What |
|---|---|
| `apps/gpui/src/library/mod.rs`, `row.rs` | The page with its own sidebar, its lists, and a row with its menu |
| `crates/fleetify-host/src/library.rs`, `apps/gpui/src/library/store.rs` | The items and the plugins as the whole app knows them, and reading a file that the user picked |
| `apps/gpui/src/library/item_dialog.rs`, `rule_dialog.rs`, `hook_dialog.rs` | The forms: for a prompt, skill, subagent or template, for a rule, and for a hook |
| `apps/gpui/src/library/agents.rs`, `names.rs`, `scope.rs`, `body.rs`, `kit.rs`, `files.rs` | What the forms are made of: the agents to write for, the name with its slug, everywhere or one folder, the text with its corner, and picking a file or folder |
| `crates/fleetify-viewmodel/src/library/` | What each list holds, what the forms make of what was typed, and the triggers of each agent's hooks |
| `crates/fleetify-client/src/protocol/library.rs` | The library's part of the protocol |

The library opens from the sidebar and takes the whole window, like the settings. The back
button and Escape leave it. It holds what the user wrote for the agents and what the
installed plugins bring; what a plugin brings can only be read. "Manage in Settings" opens
Tools & MCPs over it.

### What it leaves out

Nothing that today's page has.

### What differs on purpose

- **Escape** closes the topmost thing alone: a list, a menu, a form, then the library.
  Today it closes the whole library with whatever is open in it.
- **Deleting** asks first, and says when it fails. Today it does neither.
- **When the list can't be read,** the page says why. Today it looks empty.
- **The numbers** beside Prompts and Hooks count what is listed. Today they also count
  what plugins bring, which these two lists don't show.
- **Changing a prompt, skill, subagent or template** ends with "Save". Today with "Create".
- **A press beside a form** closes it only while nothing was changed. Today what was typed
  is lost.
- **A hook with a file** asks for that file again when it is changed, and says so. The
  backend drops the file otherwise, which today happens unseen.
- **A hook that runs `${file}`** needs a file, and one with a file but no command runs it as
  its kind usually is. Today the first is saved with a command that can't work, and the
  second never runs.
- **A slug that doesn't do** is explained in the form of a hook too.
- **When a file can't be opened, shown or read,** a dialog says why. A picked file can have
  1 MB, as the backend takes little more.
- **The list of agents** lies over the form, and opens upwards when there is no room below.
  Today the form cuts it off. It has the keyboard's ring.
- **The triggers of a hook** are in a list of the app's own, not in the system's.
- **A press on the name of a field** that has no text to type in does nothing. Today
  "Body" opens the window that picks a file, and "Providers" the list.
- **The icon of a plugin** that only names a file is the package mark, as in the settings.

### Checked

Side by side with today's app, at 1500 by 960.

- **Dark:** every list, with rows of plugins, the menu of a row, the forms for a prompt,
  a skill, a rule and a hook, a form filled in, and the list of agents.
- **Light:** the skills with a menu, workflows, a search that finds something and one that
  doesn't, the forms for a skill, a template, a rule (everywhere and in a folder, also for
  Copilot), a hook for OpenCode and one for Hermes, a name that is taken, and the
  keyboard's ring.
- **Without today's beside it:** making, changing and deleting an item of each form, with
  its files looked at, deleting that fails, also after the library is closed, a list that
  is slow or can't be read, a text and a hook's file from a file (a stand-in answered for
  the system's window), a file that is too large, a folder, the text made higher by its
  corner, choosing agents and triggers by keyboard, opening and showing a file (a stand-in
  took the command), Escape, a press beside a form, and a window of 1000 by 560, where a
  form follows the keyboard.

**Not checked:** the system's window to pick a file or folder, a real editor or file
manager, a trackpad, Windows, Wayland, and a real GPU.

## Library on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/library.rs` | What Swift sees of the lists, of a form as it is filled in, and of a picked file |
| `apps/macos/Fleetify/Model/LibraryModel.swift` | The section that shows, the search, what is done with an item, and a form with what is typed in it |
| `apps/macos/Fleetify/Library/LibraryPage.swift`, `LibraryRowView.swift` | The page, its lists, a row with its menu, and a plugin's |
| `apps/macos/Fleetify/Library/ItemFormView.swift`, `ItemParts.swift` | The forms, and what they are made of |
| `apps/macos/Fleetify/Sidebar/WindowSidebar.swift` | The sidebar that the library and the settings have |

It is as in [the GPUI app](#library): the lists, what a form makes of what is typed, what it
lacks and what is saved come from the shared core. The page of what is under it stays as it
is until the library is closed. The settings open over the library, also from "Manage in
Settings", and lead back to it.

### What differs on purpose

What differs in [the GPUI app](#library) differs here too.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos). There: every list, a search that finds something and one
that doesn't, making an item of each form with its files looked at, a hook for Claude Code,
one for OpenCode and one for Hermes, changing a prompt, a slug that is wrong and one that is
taken, a text from a file, a file that is too large, a folder, agents and the rows of a menu
by keyboard, a press beside a form, deleting, also what is gone already, a file that can't be
opened or shown, and Escape and ⌘, with a menu, a form and the settings over the library.

The GPUI app was tried again, as its lists use what was moved to the core: a prompt that is
made, one whose slug is taken, deleting, a row's menu, and a hook for Claude Code that is
filled in, saved and opened again.

**Not checked:** all that needs a Mac and CI's pictures don't show: the system's window to
pick a file or folder, Finder and a real editor, the corner that makes a text higher, a form
in a low window, typing in the fields, the keyboard's ring, and VoiceOver.

## Plugins

| Where | What |
|---|---|
| `crates/fleetify-host/src/plugins.rs`, `apps/gpui/src/plugins/store.rs` | The plugins as the whole app knows them: at launch it reads what the sources have, and puts in the updates that need no asking |
| `apps/gpui/src/plugins/mod.rs` | The page |
| `apps/gpui/src/plugins/browse.rs`, `card.rs` | Discover: the search, the kinds, the sections and their cards |
| `apps/gpui/src/plugins/installed.rs`, `sources.rs` | What is installed, and where plugins come from |
| `crates/fleetify-host/src/plugin_sign_ins.rs` | How the servers of the plugins stand, and waiting for the user while they sign in to one |
| `apps/gpui/src/plugins/detail.rs`, `info.rs`, `connections.rs`, `secrets.rs` | The page of one plugin with its tabs, the card beside them, the sign-ins of its servers, and its secrets |
| `apps/gpui/src/plugins/prose.rs`, `changelog.rs` | A README and a changelog, which whoever makes the plugin writes |
| `apps/gpui/src/plugins/install_dialog.rs`, `review.rs`, `uninstall_dialog.rs`, `source_dialog.rs`, `kit.rs` | The dialogs: installing, what a plugin brings beyond its listing, uninstalling, and adding a source |
| `crates/fleetify-viewmodel/src/plugins/` | What is found and in which section, which updates there are and which need asking, a changelog's versions, how a server's sign-in stands, and what a plugin has in it |
| `crates/fleetify-desktop/src/pictures.rs` | Fetches a picture of a README: over https only, without saying where from, and never from the user's own network |
| `crates/fleetify-client/src/protocol/plugins.rs` | The plugins' part of the protocol |

A dialog of this page lies over the page alone, as today: the sidebar stays in use beside
it. What is typed as a secret is in its field until it is sent, and nowhere else. A
picture of a README loads by itself only from the hosts that today's app trusts; any other
waits for a press.

### What it leaves out

Nothing that today's page has.

### What differs on purpose

- **Switching a source on or off** works. Today's request has no body, which the backend
  refuses, and nothing is said.
- **A source without a display name** is called after its repository, and its field says so.
  Today the field promises the catalog's own name, and the backend refuses the source.
- **When something fails,** the app says why: switching a plugin or a source, reading a
  source again, removing one, and changing how a plugin updates. Today it says nothing. It
  also says so when the dialog or the page that began it is gone by then.
- **Why an install or an update failed** is what the backend says. Today it is often only
  "Internal Server Error".
- **When the sources can't be read,** the page says why. Today it says that there are none.
- **The page of a plugin** isn't read anew when what is installed changes, so secrets that
  are typed stay. Today they are gone.
- **A press beside a dialog** closes it only while nothing is typed and nothing is under
  way. The keyboard stays in the dialog. Today Tab goes on behind it.
- **Removing a source** is asked in the app's own dialog, not in the system's.
- **"Save" under the secrets** can be read in the light theme. Today it is black on black.
- **With nothing installed,** the hint names Discover. Today it names a "Browse tab", which
  isn't there.
- **Back and forward** lead to Discover, not to the tab or the plugin that was open.
- **In a README,** a long line of code scrolls inside the card, while today it runs out
  under the card beside it. A button that loads a picture has a line of its own, a picture
  in a table shows its description, math shows as it is written, and a link leads only to
  the web. *Emphasis* is upright, as the app's font has no slanted face.
- **A GIF or a WebP** that would take more than 128 MB of memory stands still, or isn't
  shown if its first frame alone would. So it is in the chat too.
- **An update, a switch and an uninstall** of the same plugin wait for each other. Today an
  update that is under way puts back a plugin that was uninstalled meanwhile.
- **"Repository"** is left out for a plugin that no source tells of. Today the word stands
  there alone.
- **The mark after a long homepage** keeps its size, so the address breaks a letter earlier.
- **The texts of the editor's picks** end after two lines. Today the top of a third shows.
- **The arrow in "View details →"** is Geist's own.

A README and a changelog look as today: all of one size, without marks before the items
of a list, and with no space between the parts. That is a slip of today's page, which
has no styles for them. It is to be settled in both apps at once.

### Checked

Side by side with today's app, at 1500 by 960, with the real catalog and with plugins made
for this.

- **Dark:** Discover from top to end, a search that finds something and one that doesn't, a
  kind that is picked, no catalog at all, what is installed, with updates and without, the
  sources, also one that was added, the page of a plugin with each tab, a README with every
  kind of markdown, a changelog, the secrets before and after saving, the four dialogs, an
  install that fails, and the keyboard's ring.
- **Light:** the top and the end of Discover, what is installed, the sources, the page of a
  plugin with its overview, secrets and changelog, the four dialogs, an update that fails, a
  sign-in that is refused, and a window of 900 by 640.
- **Without today's beside it:** installing, updating, updating all, switching and
  uninstalling plugins from a repository on this computer, also with more in them than their
  listing says; adding, switching, reading again and removing a source; adding one twice; a
  dialog with the sidebar, the library and Escape; a link and a picture that doesn't load;
  uninstalling a plugin, and turning automatic updates off, while an update is under way;
  leaving the page before its secrets turn out not to be saved.

**Not checked:** a sign-in at a plugin's server that goes through (the backend takes only
https, so nothing on this computer could stand in for one), a picture that loads from
another host, a trackpad, Windows, Wayland, and a real GPU.

## Plugins on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/plugins/mod.rs`, `page.rs` | What Swift sees of the plugins, the sources, an install as it goes on, and a plugin's page |
| `apps/macos/Fleetify/Model/PluginsModel.swift` | The view that shows, the search, what is done with a plugin or a source, and the dialogs |
| `apps/macos/Fleetify/Plugins/PluginsPage.swift`, `PluginDiscover.swift` | The page: what is installed, the sources, and what there is to discover |
| `apps/macos/Fleetify/Plugins/PluginDialogs.swift`, `PluginParts.swift` | Installing, uninstalling, adding a source, an update with more in it than it says, and what all of it is made of |
| `apps/macos/Fleetify/Model/PluginPageModel.swift` | A plugin's page: its tab, its secrets, and the pictures of its texts |
| `apps/macos/Fleetify/Plugins/PluginPageView.swift`, `PluginPageParts.swift` | Its head with the sign-ins of its servers, the card beside it, and its tabs |
| `apps/macos/Fleetify/Plugins/PluginProse.swift` | A README and a changelog, which whoever makes the plugin writes |

It is as in [the GPUI app](#plugins), whose store both share. As the app starts it looks what
the sources have, puts in the updates that need no asking, and installs the plugin for GitHub
if it is missing. ⌘K leads to the search while there is one, and Escape closes a dialog.
The page of a plugin, and what is typed for its secrets, stay while the window is closed.

### What it leaves out

Nothing that today's page has.

### What differs on purpose

What differs in [the GPUI app](#plugins) differs here too, but for *emphasis*, which is
slanted. Also:

- **A GIF or a WebP** in a README stands still, as in the chat.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos), with the real catalog as it was last read and plugins from a
repository on this computer. There: what there is to discover, looking for a word and by kind,
installing a plugin, also one that brings more than it says and one that wants a secret,
turning one off and on, an update that the user has to agree to, uninstalling, adding, turning
off, reading again and removing a source, a dialog that is busy or filled in, a press beside it,
going elsewhere while an install goes on, a chat and the Library over the page, and the window
closed and opened again.

Of a plugin's page: one that isn't installed and one that is, one that no source tells of, a
server that wants a sign-in and one that refuses it, updates that need no asking, secrets that
are typed, saved, saved with nothing changed and cleared, also with the window closed
meanwhile, uninstalling from the page, how a README is read, and a picture on this computer,
which isn't fetched. Waiting for a sign-in, giving it up, and leaving the page meanwhile were
tried in the shared core with a stand-in for the backend.

The GPUI app was tried again, as its store and the sign-ins moved to the host: what is
installed, the sources, turning a plugin off, an update that the user has to agree to,
uninstalling, a search, a plugin's page, and a sign-in that is refused, there and in its row.

**Not checked:** all that needs a Mac and CI's pictures don't show: the pointer over the cards
and their buttons, the row of picks as it scrolls, the dialogs, a notice of changes that were
moved, a sign-in that goes through, a README with a table, code or pictures, typing in the
fields, the keyboard's ring, and VoiceOver.

## Connecting GitHub

| Where | What |
|---|---|
| `apps/gpui/src/github/` | The dialog, with who is signed in, the two ways to sign in and the organizations |
| `crates/fleetify-host/src/github.rs` | The sign-in as the whole app knows it: it goes on when the dialog closes, and the backend hears of every change |
| `crates/fleetify-viewmodel/src/github.rs` | What the user chose, who that is, and how a sign-in stands |
| `crates/fleetify-desktop/src/gh_login.rs`, `github_link.rs` | Signing in to GitHub's CLI, and Fleetify's own link. Its tokens stay there |
| `apps/gpui/src/plugins/store.rs` | Installs the plugin for GitHub, at launch and after each change |

"Connect" and "Manage" at GitHub's plugin open it, and so does "Connect GitHub" in the
source's menu of a new session. Fleetify brings the plugin for GitHub itself: its page says
"Setting up…" meanwhile, and why it didn't work.

### What differs on purpose

- **A sign-in that waits goes on** when the dialog closes, and shows again when it opens.
  Today it goes on unseen, and the dialog offers to begin another.
- **When no browser can be opened,** the dialog says so and has the link to copy. Today it
  is put on the clipboard and nothing is said.
- **GitHub's CLI** is looked at each time the dialog opens, so a sign-in in a terminal is
  noticed. Today it shows what was found at first.
- **The keyboard** goes to what is out of sight, and stays in the dialog.

The CLI's sign-in used to hang with a current `gh`, which asks out of sight how git should
sign in before it shows a code. The shared core now tells it to ask nothing, in both apps.
It also reads the code where `gh` could copy it to the clipboard and words the line
differently.

### Checked

Side by side with today's app, at 1500 by 960, with stand-ins for GitHub's CLI and for
Fleetify's server.

- **Dark:** nobody signed in, with the keyboard's ring, an account with three
  organizations, GitHub's plugin once connected, and a set-up that fails.
- **Light:** nobody signed in, a CLI that is signed in already, one that is missing, both
  sign-ins while they wait, the one-time code, an account of the CLI, one with three
  organizations and one with none, one more organization being added, and an error.
- **Without today's beside it:** signing in both ways from start to end, stopping, one that
  is refused, one that goes through after the dialog was closed, cancelling before the CLI
  was looked at, disconnecting, pausing, no browser, the link after a new start, a launch
  without GitHub's plugin, trying its set-up again, the repositories of a new session once
  connected, and a window of 1000 by 480.
- **`gh` 2.108.0 itself,** cut off from the network, with a stand-in for GitHub.

**Not checked:** a sign-in at the real GitHub, GitHub's server answering the plugin,
Windows, macOS, Wayland, and a real GPU.

## Connecting GitHub on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/github.rs` | What Swift sees of the sign-in |
| `apps/macos/Fleetify/Model/GitHubModel.swift` | The dialog while it is open, with the pictures of the accounts |
| `apps/macos/Fleetify/GitHub/GitHubDialog.swift` | The dialog, with who is signed in, the two ways to sign in and the organizations |

It is as in [the GPUI app](#connecting-github), with the same sign-in from the shared core: it
goes on when the dialog or the window closes. "Connect" and "Manage" at GitHub's plugin open
it, and so does "Connect GitHub" in the source's menu of a new session, whose repositories are
listed as soon as the user is signed in.

### What it leaves out

- **What was chosen in today's app,** as in [the GPUI app](#connecting-github).

### What differs on purpose

What differs in [the GPUI app](#connecting-github) differs here too.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos), with stand-ins for GitHub's CLI and for Fleetify's server.
There: nobody signed in, no browser, a sign-in that waits, one that is cancelled, one while
another waits, one that Fleetify's server refuses, the CLI's from start to end with the dialog
closed meanwhile, the repositories of a new session then, disconnecting, Escape, and the window
closed and opened again. The sign-in in the browser went as far as the computer's keyring,
which there is none of there.

The GPUI app was tried again, as what follows a sign-in moved to the host: a sign-in in the
browser from the plugin's row to the account with its organizations, and the row after it.

**Not checked:** all that needs a Mac and CI's pictures don't show: a sign-in at the real
GitHub, the Keychain, an account with organizations and their pictures, the one-time code,
typing under the dialog, the keyboard's ring, and VoiceOver.

## Routines

| Where | What |
|---|---|
| `apps/gpui/src/routines/mod.rs`, `list.rs`, `card.rs`, `menus.rs` | The page: what it shows, its lists, and a routine's card with its menu |
| `apps/gpui/src/routines/templates.rs` | What a routine can start from |
| `apps/gpui/src/routines/detail.rs`, `runs.rs`, `run.rs` | The page of a routine, the rows of runs, and the page of one run, which follows its agent |
| `apps/gpui/src/routines/form/` | The form: what to do (`instructions.rs`), where (`place.rs`), and when (`time.rs`) |
| `crates/fleetify-host/src/routines.rs` | Runs the routines: it looks every 30 seconds which are due, makes the session, sends the instructions and notes what came of it |
| `crates/fleetify-viewmodel/src/routines/` | What is kept of the routines and their runs, when each runs next, what is said of it, the templates, and what the form makes of what was typed |

Routines run in the app itself, as today, and only while it is open. The page may be closed
meanwhile. They are kept in `ui-state.json`, 200 runs at the most. The question before one
is deleted lies over the page alone, as today: the sidebar stays in use beside it.

### What it leaves out

- **"Filter"** says that it isn't there yet. Today nothing happens.

### What differs on purpose

- **Pausing a routine** lasts. Today the page writes its own copy of the list back over
  what the scheduler saved, so a pause, a new time or the session that a routine goes on in
  can be lost. Changing a paused routine also starts it again.
- **A run ends when its agent is done,** however long that takes. Today it counts as
  completed after ten minutes, while the agent goes on.
- **A run whose agent asks for something** says "Needs you", on the card, in the log and on
  its page, and its session is in the sidebar and on Fleet's map until the user has
  answered. Today nothing shows it, and the run counts as completed after ten minutes.
- **Changing a routine** changes its next run. A new model, effort or permission mode is set
  in the session it goes on in; a new agent, folder, worktree or ready-made agent gets a new
  session. Today the old session goes on as it was.
- **When a routine runs next** follows from when it ran last, also if that run was taken out
  of the log. Today it then runs again at once.
- **A run in a session that is busy** waits for that turn to end before it says anything, and
  stopping such a run leaves the turn alone. Today the stop ends it.
- **A run that loses its session's connection** goes on once it is back, and fails after two
  minutes without it.
- **A turn that fails,** or an agent that has to be signed in to, makes a failed run that
  says why. Today it reads "Completed".
- **A run that was under way when the app closed** is "Interrupted" at the next start.
  Today it runs for good.
- **Stopping a run** while its session is still being made keeps the instructions from
  being sent. Today they are sent all the same.
- **The page of a run** shows that run's messages, and each run keeps the last thing its
  agent said. Today both show the whole session's.
- **Deleting a routine** deletes its runs, as its question says, and shows the sessions it
  made in the sidebar. Today the runs stay in the log as "(deleted routine)".
- **What is typed while the instructions are improved** stays: "Text changed, try again".
  Today the improved text replaces it.
- **A routine that goes on in a session** shows that session's model, mode and agent. Today
  it shows those of the form, which it doesn't use.
- **A template that runs weekly** says "every week", as it runs on the weekday it is made
  on. Today it says "every Monday". Its time has no "GMT+3" after it: it is the time here.
- **"tomorrow 9:00"** stands only for tomorrow. Today it can be the day after.
- **The empty list** says "Routines run on a schedule, or when you start them." Today it
  says "on a schedule, by API, or webhook", which there isn't. The form leaves out that
  "Scheduled tasks use a randomized delay of several minutes", as they don't.
- **The menus** open at their buttons. Today a card's is about 32 px lower, and the one of
  the permission modes ends outside the window.
- **In the menu of permission modes,** Bypass permissions is locked until the settings allow
  it, as in the chat. The numbers beside the modes pick them. Another agent gets a mode that
  it has.
- **The time** has a field of the app's own: digits, the arrow keys, and "a" or "p". It
  has no menu of times, and can't be left empty.
- **The model's button** shows an effort only for a model that has one.
- **The folders suggested under the field** also close with Escape, and when the keyboard
  leaves the field.
- **A long reason** in the mark of a run is cut at the edge. Today it breaks into lines.
- **Cards, runs and templates** can be reached with the keyboard.
- **Some emoji** are black and white on Linux, in a chat too: ☀️, 🩺 and 📦 of the templates.
  GPUI takes them from a font of symbols where the system has one, and there is no way to
  name another font for them.

### Checked

Side by side with today's app, at 1500 by 960, with the same routines and runs in both, and
a stand-in for the agent.

- **Dark:** the list, the log, all runs, the templates, a routine's page, a run with its
  tools folded and open, the form, its choice of a model and of a session, a card's menu,
  and the search.
- **Light:** the same but for the choice of a model, and a routine and a run that are under
  way, one that goes on in a session, the ready-made agents, the suggested folders, the menu
  of permission modes, the question before one is deleted, a search that finds nothing, the
  page without routines, without runs and without a log, and a window of 1000 by 700.
- **Without today's beside it:** making a routine, which runs at once; one that comes due;
  running one by hand, twice in the same session; a run that fails; stopping one; closing the
  app during one; following one from before it has a session; going on in a session that was
  there; changing a routine, its permission mode and effort; an agent that asks for a permission,
  answered from the sidebar; a run that waits for the user's own turn, stopped and carried
  out; a daily routine without a run in the log; a routine whose session is gone; deleting a
  routine and a run; a run in the chat; improving the instructions, also while typing; the
  keyboard.
- **When routines run next** was compared with today's code for three time zones.

What is left is at most a pixel.

**Not checked:** "Browse", which opens the system's window for a folder; a real agent; a lost
connection during a run; older messages that can't be read; a computer that sleeps past a
routine's time; a trackpad; Windows, Wayland, and a real GPU.

## Routines on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/routines/` | What Swift sees of the routines, and of one run (`run.rs`), which follows its agent |
| `crates/fleetify-viewmodel/src/routines/facts.rs` | What the pages of both apps say of a routine and its runs |
| `apps/macos/Fleetify/Model/RoutinesModel.swift` | The page while it is open, and the page of a run |
| `apps/macos/Fleetify/Routines/RoutinesPage.swift`, `RoutineCardView.swift` | The page, its search and tabs, and a routine's card with its menu |
| `apps/macos/Fleetify/Routines/RoutineTemplates.swift` | What a routine can start from |
| `apps/macos/Fleetify/Routines/RoutinePageView.swift`, `RoutineRuns.swift`, `RoutineRunView.swift` | The page of a routine, the rows of runs, and the page of one run |
| `apps/macos/Fleetify/Model/RoutineFormModel.swift`, `Routines/RoutineFormView.swift`, `RoutineFormPlace.swift` | The form: what to do, when, and where |
| `crates/fleetify-viewmodel/src/routines/time_field.rs` | What the field for the time makes of the keys, in both apps |

It is as in [the GPUI app](#routines), with the same routines from the shared core. The core
runs them from its start until the app quits, also while no window is open.

### What it leaves out

- **The routines of today's app** and **"Filter",** as in [the GPUI app](#routines).

### What differs on purpose

What differs in [the GPUI app](#routines) differs here too, but the emoji have their colours.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos), with a stand-in for Claude Code: a routine that was due and
ran by itself, one that was run and stopped, one whose agent asks for something and whose
session shows in the sidebar until then, an older run whose messages were read, a session
that is gone, looking for routines, pausing, the menu and the question with the keyboard,
deleting a routine and a run, and the window closed and opened again. In the form: a new
routine, a template, one that is changed and one that is gone, the folders that fit, the keys
in the time, the modes with one that the settings lock, another model and effort, a session to
go on in, and saving. At rest nothing is drawn again. The GPUI app was tried again, as what it says of a routine moved to the shared
core: the list, the page of a routine, that of a run, and the form with instructions that an
agent wrote better.

**Not checked:** all that needs a Mac and CI's pictures don't show: the ready-made agents
among the templates and in the form, an answer that comes in on the page of a run, typing in
the fields and in the time, having instructions written better, the system's window for a
folder, the keyboard's ring, and VoiceOver.

## Command palette and feedback

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/palette.rs` | What the palette lists, and what is found in it |
| `apps/gpui/src/command_palette.rs` | The palette, with the field for a task |
| `crates/fleetify-viewmodel/src/feedback.rs` | What feedback can be about, and what is said when it doesn't go |
| `apps/gpui/src/feedback.rs` | The feedback dialog. `fleetify-desktop` sends it |

Ctrl+K and "Search" in the sidebar open the palette. On Fleet's map, Ctrl+K goes to
the search of Fleet's own panel, as today. "Send feedback" is in the account's menu
and in a session's.

### What it leaves out

- **"Clear chat"** in the palette. Today it is listed and does nothing: nobody listens
  to what it says.
- **The blur** behind the palette and the dialog. GPUI can't blur what is behind an
  element. The palette, which is see-through today, is solid instead: what is behind it
  can't be read there either.

### What differs on purpose

- **The palette's keys** are those that work: none for Fleet and Routines, and
  Ctrl+Shift+S for the sidebar. Today it shows Ctrl+1, Ctrl+2 and Ctrl+B, which open
  sessions or do nothing of the kind.
- **Over the settings or the Library** a command that leads somewhere leaves them
  first. Today the page changes unseen underneath.
- **"Turn on Auto mode"** sets the mode that Fleet's composer shows, and turning it off
  goes back to Manual. Today it changes a setting that the composer doesn't follow.
- **The picked row** stays on its command while the agents go on and the list changes.
  Once its command is gone, none is picked until the user picks again. Today the place
  stays, and with it another command can come under Enter.
- **The feedback dialog** is in the middle of the window. Today it is squeezed into the
  sidebar, whose blur holds what is fixed inside it.
- **A press beside it** closes it only while nothing is written or attached. Today what
  was written is lost.
- **A file that can't go with it** (not a picture, or over 5 MB) is said. Today it is
  left out without a word.
- **Closed while it is sent**, a failure is told over the window, and so is a file
  window that the system can't open. Today nothing is said.

### Checked

Side by side with today's app, light and dark: the palette at first, with something
typed, without a match, and with the field for a task; the dialog at first, written in,
with two pictures, while it is sent, refused, and with its thanks. Today's dialog was
taken out of the sidebar's hold for this.

Tried with stand-ins for the agents: going to a page from the settings, the Library, a
session, the theme, the sidebar, Fleet's chat, Auto mode on and off, a task for an agent,
stopping one, the arrows to the end of the list, the mouse, Ctrl+K and a press beside it
to close; an agent that ends while its "Stop" is picked; a dialog that comes up over the
palette. Refused feedback, also after the dialog was closed, came from the app itself,
which was signed out; the thanks came from a stand-in for the answer.

**Not checked:** feedback that reaches the server; the system's window to pick a picture;
"Stop all agents"; reduced motion; Windows, Wayland, a real GPU.

## Command palette and feedback on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/palette.rs`, `feedback.rs` | What Swift sees of the palette, and sending feedback |
| `crates/fleetify-host/src/feedback.rs` | Reads the pictures and sends all of it, for both apps |
| `apps/macos/Fleetify/Model/PaletteModel.swift`, `FeedbackModel.swift` | Each of them while it is open |
| `apps/macos/Fleetify/Palette/PaletteView.swift`, `FeedbackDialog.swift` | The palette with the field for a task, and the dialog |

They are as in [the GPUI app](#command-palette-and-feedback): ⌘K and "Search" in the sidebar
open the palette, also over the settings and the Library, and ⌘K on Fleet's map goes to the
search of Fleet's own panel. On the page of the plugins ⌘K goes to their search, as today.

### What it leaves out

- **"Clear chat"** and **the blur,** as in [the GPUI app](#command-palette-and-feedback): the
  palette is solid here too.

### What differs on purpose

What differs in [the GPUI app](#command-palette-and-feedback) differs here too. The keys that
the palette shows are ⌘, for the settings, ⌘N for a new session and ⇧⌘S for the sidebar.

### Checked

The Swift code against stand-ins, and the models over the real core without a window, as for
[the map](#fleets-map-on-macos): the list at first, with something typed and without a match,
the arrows, going to each page and session, also from the settings and the Library, the
theme, the sidebar, Fleet's chat, Auto mode on and off, a task for an agent, and stopping it;
feedback that is refused, also after the dialog was closed, a picture, and a file that is
none. At rest nothing is drawn again. The GPUI app was tried again, as the picked row and
sending feedback moved to the shared core: the arrows in the list, the field for a task, and
feedback that is refused.

**Not checked:** all that needs a Mac and CI's pictures don't show: feedback that reaches the
server, the thanks, the system's window to pick a picture, the pointer over the rows, a
dialog that comes up over the palette, and VoiceOver.

## Splash and signing in

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/account.rs` | Who is signed in, and what the sign-in screen says |
| `crates/fleetify-host/src/account.rs` | Finds out who is signed in, signs in and out, and reads the sign-in's events |
| `crates/fleetify-host/src/host.rs` | `Link`: what the screens reach the core by |
| `apps/gpui/src/launch/mod.rs` | Which screen the app is at, and the window for it |
| `apps/gpui/src/launch/stage.rs`, `backdrop.rs` | What a window holds, and the drifting light behind the screens before the app |
| `apps/gpui/src/launch/welcome.rs`, `spring.rs` | The sign-in screen with the launch's motion |
| `apps/gpui/src/launch/banners.rs` | The bars that say that the keychain didn't take the sign-in and that an update is ready |

The splash is the light alone. It stays until it is known who is signed in, for ten
seconds at most, and on the way into the app also until the agents' models are here,
for eight at most. When the sign-in server can't be reached, the app opens for whoever
was signed in last; their name is kept in `ui-state.json`, and is gone after a
sign-out.

What the app shows is one user's: the view models, the routines' schedule and the
window's state are made at the sign-in and dropped at the sign-out.

### What it leaves out

- **Growing and blurring:** GPUI can do neither to an element. The mark of the launch's
  motion does both, since it is a picture; the parts of the page after it only fade in,
  each in its turn. The pressed button gets smaller, but not its words.

### What differs on purpose

- **Another size takes another window.** GPUI can't put an open one in the middle, so
  the app opens the new one there and closes the old one behind it.

### Checked

With a stand-in for the sign-in server. Side by side with today's app, light and dark:
the sign-in screen as it is, hovered, waiting for the browser and with an error; the
bar about the keychain; the moments of the launch's motion, in the dark theme. Without
today's beside it: the button pressed and reached by the keyboard; the way into the app
after a sign-in, on a later launch and without a sign-in at all; signing out and in
again; a sign-in that the server no longer takes, at the start and while the app is open;
a server that is down or takes 12 seconds to answer, also with a sign-in begun meanwhile;
a keychain that refuses; reduced motion.

**Not checked:** a sign-in at the real server; a sign-out from another device; Windows,
Wayland, a real GPU, two displays.

## Splash and signing in on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/launch.rs` | The booted core: finding out who is signed in, signing in and out, and what the user's part is made from |
| `crates/fleetify-ffi/src/core.rs` | What the app shows of one user. It is made at the sign-in and ends at the sign-out |
| `apps/macos/Fleetify/Model/LaunchModel.swift` | Which screen the app is at |
| `apps/macos/Fleetify/Launching/LaunchView.swift`, `WelcomeView.swift` | The window's content with the drifting light and the bar about the keychain, and the sign-in screen with the launch's motion |
| `apps/macos/Fleetify/Window/MainWindow.swift` | The one window, which is small before the app |

It is as in [the GPUI app](#splash-and-signing-in), with the same sign-in and the same waits.
"Log out" in the account's menu and "Sign out" in the settings lead back to the sign-in
screen, and "Sign out of all" asks first.

### What it leaves out

Nothing that today's page has.

### What differs on purpose

- **The window stays the same one** and only takes another size in the middle of its display, as
  today. In the GPUI app a new one opens.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos), with a stand-in for the sign-in server and for the browser: a
start with nobody signed in, a sign-in that the user breaks off, one that the server refuses,
one that goes through, a keychain that refuses, signing out, after which nothing of the user is
left in memory, and signing in again.

**Not checked:** all that needs a Mac and CI's pictures don't show: the launch's motion, the
light as it goes, the window's change of size, the Keychain, a sign-in at the real server, a
sign-out from another device, and VoiceOver.

## The first set-up

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/first_setup/` | What is said and asked (`words.rs`), what can be picked (`providers.rs`), and how each row stands (`mod.rs`) |
| `crates/fleetify-host/src/first_setup.rs` | Runs it: writes, waits for the answers and does what they ask for |
| `apps/gpui/src/launch/setup/` | The chat: the frame (`mod.rs`), the texts (`said.rs`), what to work with (`picker.rs`), how that stands (`check.rs`), what Fleet drives first (`first.rs`), GitHub (`github.rs`), the look and the two questions about data (`consent.rs`) |
| `apps/gpui/src/launch/way_in.rs` | The way from there into the app |
| `apps/gpui/src/launch/sync_notice.rs` | The question about dashboard sync for those who were never asked |

It comes once on a computer, after the first sign-in. That it was finished is kept in
`fleet.config.json::onboardingComplete`, as today. A right click has the message that is
being written there at once. Keys, account IDs and codes are only in their fields until
they are sent, and are never logged.

At the end the lockup goes to the middle, the window of the app opens, and the empty map
builds itself up around it: the lines, the agents and the ways to start, the words, the
composer, the sidebar. Over any other page the lockup fades where it is.

Whoever finished the set-up without ever being asked about dashboard sync is asked over
the app. That question can only be answered, not closed.

### What it leaves out

- **Growing and blurring,** as on the sign-in screen: a card comes in without growing,
  and the words of the empty map without a blur.

### What differs on purpose

- **The way into the app** goes through two windows, as after a sign-in. The lockup
  stands in the middle of both.
- **On a map with agents** the lockup settles at the size that the map's own has. Today
  it grows larger and then jumps.
- **Fleet's chat and other pages** have the lockup fade. Today its mark moves to the
  page's own.
- **The tour** waits until the page has built itself up.
- **The question about GitHub,** when an account is there already, offers "or connect
  another one". Today it offers to paste a different token, which nothing takes.
- **Ollama's download** shows how far it is, and what came of it.

### Checked

With stand-ins for the sign-in server, GitHub, its CLI and the agents. Side by side with
today's app, in both themes: what to work with, the rows once they were checked, what
Fleet drives first, GitHub's question with the CLI's code, the look, and the way onto the
empty map. In the dark theme only: a sign-in to an agent that works, the fields for keys,
waiting for GitHub in the browser, the questions about data, the notice about dashboard
sync. In the light theme only: Ollama's address with one that doesn't answer, a sign-in
that fails, stopping to wait for the CLI, and going on without GitHub. Without today's
beside it: a later launch, which goes straight to the app; the way onto a map with agents
and into Fleet's chat; reduced motion, which leaves the way in out.

**Not checked:** installing an agent or Ollama; a key that is saved, since that asks its
provider; an agent that signs in by a command or with another provider's key; signing out
meanwhile; Windows, Wayland, a real GPU.

## The first set-up on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/first_setup.rs` | The set-up as Swift sees it, and the question about the dashboard sync |
| `apps/macos/Fleetify/Model/SetUpModel.swift` | A copy of it, with what is ticked and written |
| `apps/macos/Fleetify/SettingUp/` | The chat (`SetUpView.swift`), what to work with (`SetUpPicker.swift`), how that stands (`SetUpCheck.swift`), what Fleet drives first (`SetUpFirst.swift`), GitHub (`SetUpGitHubPanel.swift`), the shared look (`SetUpParts.swift`), and the notice about the dashboard sync (`SyncNotice.swift`) |
| `apps/macos/Fleetify/Model/WayIn.swift` | The way from there into the app |

It is as in [the GPUI app](#the-first-set-up), over the same core. The signing in to an agent,
its keys and the themes to pick from are the settings' own views.

### What it leaves out

- **Growing and blurring,** as in the GPUI app.

### What differs on purpose

- **The way into the app** stays in one window, which takes the app's size while the lockup
  rests in its middle, as today. In the GPUI app it goes through two.
- **The rest** is as [the GPUI app's](#the-first-set-up) list says.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos), without a sign-in and without a network: every question up to
the end, keys and an address that can't be used, a sign-in to an agent that is stopped, GitHub's
CLI with its code and stopping to wait for it, the way into the app, that the set-up doesn't come
again, and the question about the dashboard sync. CI's pictures go through the set-up and onto
the empty map.

**Not checked:** what a Mac shows and CI's pictures don't, so the motion, the way onto a map with
agents, and VoiceOver; installing an agent, Ollama or Python's package; a key that is saved; an
agent that signs in by a command or with another provider's key; signing out meanwhile.

## The first launch's tour

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/tour.rs` | Its steps: which part of the window each shows, and what it says |
| `apps/gpui/src/tour.rs` | The tour: the dimmed window, the ring around the part, and the card. The parts say where they are (`Spots::mark`) |
| `apps/gpui/src/shell.rs` | Opens it once the sessions show |

It comes once on a computer. That it was seen or skipped is kept in
`fleet.config.json::tourComplete`, as today, so who saw it in the Tauri app doesn't see
it again.

### What differs on purpose

- **The step on the settings** points at the account's row, whose menu leads there.
  Today it looks for a button that no longer shows anywhere, so the tour ends after three
  of its four steps.
- **The card on the composer** is above it. Today it lies over it, since its place is
  reckoned for a card of three lines.
- **A part that isn't there** has no step, and the others are counted without it. One
  that goes away meanwhile takes its step along. Today the step before stays for a
  moment, and then the tour goes on by itself.
- **While the settings, a menu or a dialog are open** the tour waits.

The words are today's, also where they are off: the model and its effort are picked at
the composer's bottom left, not at its right.

### Checked

Side by side with today's app, light and dark: the first three steps. Without today's
beside it: the fourth, Enter, the arrows, Tab to the buttons, the mouse, Escape, another
size of the window meanwhile, the next launch; the settings, a menu of the composer or
nothing of the window showing as it is due; the sidebar closed before and meanwhile.

**Not checked:** a build without Fleet, whose page has no composer; reduced motion;
Windows, Wayland, a real GPU.

## The first launch's tour on macOS

| Where | What |
|---|---|
| `crates/fleetify-ffi/src/tour.rs` | Hands its steps to Swift, and keeps that it was seen |
| `apps/macos/Fleetify/Model/TourModel.swift` | The tour while it is open, and where its parts are (`View.tourSpot`) |
| `apps/macos/Fleetify/Window/TourView.swift` | The dimmed window, the ring around the part, and the card |

It is as in [the GPUI app](#the-first-launchs-tour), with ⌘N and ⌘I for the shortcuts, and
comes once on a computer.

### What differs on purpose

What differs in [the GPUI app](#the-first-launchs-tour) differs here too.

### Checked

The Swift code against stand-ins, and the model over the real core without a window, as for
[the map](#fleets-map-on-macos): waiting for the sessions, for something to show, and until the
settings are closed; Return, the arrows and Escape; a part that comes, goes, or is another one
meanwhile; a dialog over it; and that it doesn't come again.

**Not checked:** all that needs a Mac and CI's pictures don't show: the card's way from one part
to the next, the step on the composer, another size of the window meanwhile, Tab to the
buttons, and VoiceOver.

## Settings

| Where | What |
|---|---|
| `apps/gpui/src/settings/mod.rs`, `parts.rs` | The page with its own sidebar, and the cards, rows, switches and buttons that the pages are made of |
| `apps/gpui/src/settings/general.rs`, `bypass.rs` | General, and the warning before Bypass permissions is allowed |
| `apps/gpui/src/settings/account.rs`, `devices.rs` | Account, with the computers and phones that are signed in |
| `apps/gpui/src/settings/appearance.rs`, `rules.rs`, `plugins.rs`, `diagnostics.rs` | Theme, Rules, Plugins, Diagnostics |
| `apps/gpui/src/settings/providers/` | Providers: what new sessions start with and its picker (`default_model.rs`, `picker.rs`), the agents (`agents.rs`, `agent_card.rs`, `sign_in.rs`), the providers with a key (`models.rs`, `provider_card.rs`, `cloudflare.rs`, `checklist.rs`), Ollama (`ollama.rs`, `ollama_models.rs`), and the accounts of both (`accounts.rs`) |
| `apps/gpui/src/settings/routers/` | Routers: smart routing (`mod.rs`), what routes and what carries the calls (`role.rs`), and the services with their forms (`service.rs`) |
| `apps/gpui/src/settings/voice/` | Voice: what writes down speech (`mod.rs`), the keys for it (`key.rs`), and the models of Whisper and TinyASR (`models.rs`), whose downloads go on while the page is closed |
| `apps/gpui/src/settings/remote/` | Remote: the list of servers (`mod.rs`), a server with its menu (`card.rs`, `details.rs`, `menu.rs`), and the form that adds or changes one (`dialog.rs`) |
| `apps/gpui/src/remote/` | The servers as the whole app knows them (`mod.rs`), and ssh's questions, which come over any screen (`prompt.rs`) |
| `apps/gpui/src/settings/tools/` | Tools & MCPs: the list of servers and the buttons over it (`mod.rs`), a server with its menu (`card.rs`), the form that adds or changes one (`dialog.rs`), and what a bundle asks for before it is installed (`bundle.rs`) |
| `apps/gpui/src/mcp.rs` | The MCP servers as the whole app knows them |
| `crates/fleetify-viewmodel/src/mcp/` | How each MCP server stands, what the form makes of what was typed, and the settings of a bundle |
| `crates/fleetify-client/src/servers.rs` | The socket that says how each server stands and carries the answers to ssh |
| `crates/fleetify-viewmodel/src/remote/` | What is known of each server, what is said of it, and what the form makes of what was typed |
| `crates/fleetify-desktop/src/config/switches.rs`, `sound.rs` | The switches in `fleet.config.json`, and the completion sound |
| `crates/fleetify-host/src/agent_setup.rs`, `provider_health.rs` | The scan of the agents and their sign-ins, which go on while the page is closed, and whether each key and Ollama answer |
| `crates/fleetify-viewmodel/src/settings/providers.rs`, `sign_in.rs`, `ollama.rs` | What a card says of its agent or provider, how a sign-in goes on, and the models that can be pulled |
| `crates/fleetify-viewmodel/src/settings/routers.rs` | What is said of each service, which can be picked, and what saving its form comes to |
| `crates/fleetify-host/src/router_services.rs` | The services as the whole app knows them: connecting one with the test of its key, and what is put to use |
| `crates/fleetify-viewmodel/src/settings/voice.rs` | The engines, the languages and the models, and what picking another engine does |
| `crates/fleetify-host/src/voice.rs` | The models for this computer as the whole app knows them, their downloads, and the keys |
| `crates/fleetify-host/src/telemetry.rs` | Turning dashboard sync and product analytics on and off |
| `crates/fleetify-viewmodel/src/settings/devices.rs` | The devices, and what can be done with each |

The settings open from the account menu, with Ctrl+, and from a locked permission
mode in the run panel, which points at the switch that unlocks it. The back button
and Escape leave them.

### What they leave out

- **General:** the Window section. What it sets needs an icon in the notification
  area, which the app doesn't have yet. On Linux today's app hides the section too.
- **Updates** work in an app that came from a package of a build with a channel of
  releases ([ADR-0010](adr/0010-packaging-signing-updates.md#the-updater-for-windows-and-linux)).
  Elsewhere "Check now" is disabled and says so.

### What differs on purpose

- **The keyboard's ring** shows on every button and switch. Today some have
  `outline: none` and show nothing.
- **The scroll bar** lies over the page. It takes no room from it.
- **"Copy diagnostic info"** has the system, its architecture and the language.
  Today it has the web view's user agent and platform.
- **The dots of "Online" and "Offline"** are drawn. Today they are characters, and
  their size depends on which font has them. Arrows and "⋯" come from Geist
  itself, so they look a little different.
- **A `FLEET.md` that can't be read** is said to be so, with a Retry. Today it
  counts as empty, and saving replaces it.
- **What is typed while `FLEET.md` is being saved** stays in its field. Today it is lost.
- **Providers: a key saved since the app started** is tried, and its card says how
  it stands. Today the card says "Not connected" until the next start, because the
  backend tries the keys only as it starts.
- **Providers: "✕ Disconnect"** is on one line. Today the cross is above the word.
- **Providers: an Ollama that wants a key** is asked again as soon as one is saved.
  Today the hint sends you to a "Detect again" that isn't there.
- **Providers: a key that can't be saved,** or an account that can't be added, stays
  in its field, and the app says why. Today both are gone without a word.
- **Providers: a download of a model that was cancelled** is gone at once. Today its
  bar can come back and stay.
- **Providers: the check boxes, the menus of sizes and the questions** are drawn by
  the app instead of the browser or the system, and a pull's percentage is rounded.
- **Routers: a key left blank** while it is being replaced keeps the saved one, as the
  field says. Today the app then answers that a key is required.
- **Routers: a new model saved together with a new mode or address** asks for the key.
  Today only the model is saved, and the rest is gone without a word.
- **Routers: a service whose first key is refused** is put to use once it accepts
  another one, as it is when the first one works. Today it isn't.
- **Routers: a service that is still being tested** doesn't take the place of one that
  was picked meanwhile, and isn't put to use if it was left. Today it is.
- **Routers: a row that is connecting** stays open until it is done.
- **Voice: a model on its way** still shows how far it is, and can be cancelled, after
  the settings were closed and opened again. Today it turns red and can't. Several can
  come at once.
- **Voice: a key that can't be saved** stays in its field, and the page says why. Today
  nothing happens.
- **Voice: "Save" can be read** in the light theme. Today it is black on black.
- **Voice: the engine or the provider that is already picked** can be pressed without
  losing the picked model, and Auto doesn't keep the name of a model for this computer,
  which no provider knows.
- **Voice: the menu of languages** is drawn by the app instead of the browser.
- **Voice: TinyASR** is one more model for this computer, which today's app doesn't have. It
  knows one language at a time, so the list has the one for the picked language, and says so
  under it. With Auto-detect the list has Whisper only, and says that TinyASR needs a language.
  A dictation in which it hears no words says that.
- **Remote: the menu of hosts** is drawn by the app instead of the browser. It opens
  over the dialog, and Escape closes the one on top.
- **Tools & MCPs: the questions and what went wrong** are drawn by the app instead of
  the browser. It also says why the raw JSON doesn't open. Today nothing happens.
- **Tools & MCPs: "Refresh"** also reads the list again. Today a server that was written
  into the raw JSON doesn't show until the page is opened again.
- **Tools & MCPs: a bundle's settings** are looked at before it is installed: one that is
  required and missing, or a number that is none. Today the backend refuses them, and the
  bundle has to be picked again.
- **Tools & MCPs: a server whose name doesn't fit** can still be changed. Today its form
  refuses to save it.
- **Tools & MCPs: the form** starts anew each time, and stays open while it saves. Today
  what was typed into one that was left can still be there.
- **Tools & MCPs: a list that can't be read** isn't also said to be empty.
- **Tools & MCPs: a sign-in** shows as "Checking…" from the press on. Today it does once
  the browser was opened.
- **Tools & MCPs: the system's dialog for a bundle** shows every file. Today it shows
  bundles only.
- **Tools & MCPs: a server that was changed** keeps what the app found out about its
  sign-in for as long as its address stays, and loses it with the address. Today a new
  address is signed in to at the old server's page. Arguments that nobody touched stay as
  they are, also one with a line break in it. Today that one is cut in two.
- **Tools & MCPs and Remote: a server's menu** opens over its button where the window has
  no room under it. Today its end is cut off.
- **The dialog that saves the logs** has no title of its own: GPUI's takes none.

### Settings that nothing reads

Today's app saves these and never looks at them, and so does this one, so that both
show the same: "Launch on system startup", "Restore last session", the notification
switches and "Completion sound".

### Checked

As for the sidebar. The devices came from a sample list, because nobody is signed in
there.

- **Both themes:** General, Account with its devices, Theme, Rules, Diagnostics,
  the warning before Bypass permissions, and Providers: its two lists, an open agent,
  an open provider, Ollama with its models, and the picker. Routers: the list, and the
  form of a service that is connected. Voice: a provider with its key, and the models
  for this computer. Remote: the list, a server that refused, its menu, and the form.
  Tools & MCPs: the list, a server's menu, and the form of one that runs here.
- **Dark only:** Plugins, a device's menu, renaming a device, the question before one
  is signed out, the editor of `FLEET.md`, a small window; of Providers a saved key,
  one that is refused, replacing one, the search in a long list of models, Cloudflare's
  form, an Ollama that is missing or wants a key, a pull and one that fails, an
  account that is added, fails to sign in and is deleted, and an agent turned off; of
  Routers the forms before a service is connected, and a missing key; of Voice a
  download, one that hangs and is cancelled, and one that fails; of Remote the page
  without a server, one that is connecting, connected and looked at again, ssh's
  questions about a key and a password, a test that works, fails and is cancelled, what
  the form refuses, and the question before a server is removed; of Tools & MCPs the
  page without a server, a refresh that goes on, the form of a server with an address,
  a bundle's settings, and the questions before a server is deleted or signed out of.
- **What they do:** the switches save, and the run panel follows them; the theme
  changes at once; `FLEET.md` is written and read; the diagnostics are copied.
  Keys went to a keychain of their own, and Ollama's side was a stand-in. A router was
  connected to a stand-in that refuses its key and then accepts another one, put to
  use, given another model and left. For Voice a key was saved, replaced and removed, and the
  engine, the language and the vocabulary were kept. For Remote an `ssh` that answers
  from a script stood in for real servers: some were added, changed, tested, connected,
  disconnected and removed, and one that sessions use was kept. For Tools & MCPs servers
  made for it, here and behind an address, were added, tried, signed in to, signed out of
  and deleted, a name that is taken was refused, and a bundle was installed.
- **The keyboard:** Tab, the arrow keys in a menu, renaming, the warning's buttons,
  Escape.

What is left is at most two pixels, and a line of the `FLEET.md` editor is 19 px high
instead of 19.4.

**Not checked:** a real account's devices, the sound, the system's dialogs for a
folder and for saving the logs, and opening the log folder. Of Providers: installing
an agent or Ollama, a sign-in that succeeds in the browser, a key that is accepted,
and Cloudflare's connection. Of Routers: a real service. Of Voice: a model that is
downloaded to the end, and TinyASR with a real model. Of Remote: a real server, and one that is lost and tried again.
Of Tools & MCPs: a real service, and a client of the user's own.

## Settings on macOS

| Where | What |
|---|---|
| `apps/macos/Fleetify/Settings/SettingsPage.swift`, `SettingsParts.swift` | The page over the whole window with its own sidebar, and the cards, rows, switches and buttons that the pages are made of |
| `apps/macos/Fleetify/Settings/GeneralTab.swift` | General. The warning before Bypass permissions is a dialog of the window's (`UI/DialogView.swift`) |
| `apps/macos/Fleetify/Settings/AccountTab.swift` | Account, with the computers and browsers that are signed in, and their menu |
| `apps/macos/Fleetify/Settings/ThemeTab.swift`, `OtherTabs.swift` | Theme; Plugins, Rules and Diagnostics |
| `apps/macos/Fleetify/Settings/Providers/` | Providers: the page (`ProvidersPage.swift`), what new sessions start with and its picker (`ModelPicker.swift`), the agents (`AgentCards.swift`, `SignIn.swift`), the providers with a key and Cloudflare (`ProviderCards.swift`), Ollama (`OllamaCards.swift`), the accounts of all (`AccountRows.swift`), and what the cards are made of (`CardParts.swift`, `Fields.swift`) |
| `apps/macos/Fleetify/Model/Providers/` | What those cards show, what is typed in them, and what they wait for |
| `apps/macos/Fleetify/Settings/Routers/`, `Model/RoutersModel.swift` | Routers: the page with smart routing, what routes and what carries the calls (`RoutersPage.swift`), a service with its form (`RouterCardView.swift`), and the choices in a row (`PickRow.swift`) |
| `apps/macos/Fleetify/Settings/Voice/`, `Model/VoiceModel.swift` | Voice: the page with what writes down speech (`VoicePage.swift`), the keys for it (`VoiceKeyView.swift`), and the models of Whisper and TinyASR with their downloads (`WhisperModelsView.swift`) |
| `apps/macos/Fleetify/Settings/Remote/`, `Model/RemoteModel.swift` | Remote: the list of servers (`RemotePage.swift`), a server with its menu (`ServerCard.swift`), the form that adds or changes one (`ServerFormView.swift`, `Model/ServerFormModel.swift`), and what they are made of (`ServerParts.swift`) |
| `apps/macos/Fleetify/Model/ServersModel.swift` | The servers as the whole app knows them, and ssh's questions, which come over any screen (`UI/DialogView.swift` draws them) |
| `apps/macos/Fleetify/Settings/Tools/`, `Model/ToolsModel.swift` | Tools & MCPs: the list of servers and the buttons over it (`ToolsPage.swift`), a server with its menu (`ToolCard.swift`), the form that adds or changes one (`ToolFormView.swift`), what a bundle asks for before it is installed (`ToolBundleView.swift`), both with `Model/ToolFormModel.swift`, and what they are made of (`ToolParts.swift`) |
| `apps/macos/Fleetify/UI/CodeArea.swift` | The field for `FLEET.md`, the one for the vocabulary and the one for a server's arguments, an AppKit text view, so that macOS doesn't change the quotes and dashes in it |
| `apps/macos/Fleetify/UI/HeightCorner.swift` | The corner that makes a field of several lines higher or lower |
| `apps/macos/Fleetify/Model/SettingsModel.swift`, `GeneralModel.swift`, `AccountModel.swift` | What the pages show, and what is still being saved |
| `crates/fleetify-ffi/src/settings/` | What Swift sees of it: reading and saving each setting, the devices, the logs |

The settings open from the account menu, with ⌘, and from a locked permission mode in
the run panel, which points at the switch that unlocks it. The back button and Escape
leave them. The chat stays under them as it is, unseen, and hears of neither the
keyboard nor the pointer meanwhile. A change shows at once and is saved after those
before it, also when the page is closed meanwhile. One that can't be saved is taken
back, and the row says why.

### What it leaves out

- **Remote:** the hosts of a much older version, as in
  [the GPUI app](#what-they-leave-out).

The app has General's Window section, which [the GPUI app](#what-they-leave-out) doesn't.

### What differs on purpose

What differs in [the GPUI app](#settings) in General, Account, Theme, Providers,
Routers, Voice, Remote, Tools & MCPs, Rules and Diagnostics does here too: the
keyboard's ring, the scroll bar, what "Copy diagnostic info" has, the drawn dots, a
`FLEET.md` that can't be read, what is typed while it is being saved, and all that is
said there of Providers, Routers, Voice, Remote and Tools & MCPs. Only the system's
dialog for a bundle shows bundles alone here, as today's does.
Arrows and "⋯" are Geist's here too. The dialog that saves the logs has the system's
title.

A device's menu stays in the window, and closes when the page is scrolled. So do a
server's, the picker of the model and the lists of sizes, of model providers, of
languages and of hosts.

The field for a key, and the one for a password that ssh asks for, is the system's own.
macOS keeps other programs from reading what is typed into it, and doesn't let it be
copied.

### Checked

The Swift code against stand-ins, and the models over the real core without a window
and without a network. There: every page opens, and ⌘, does nothing before the core is
up; six switches and the folder turned at once are all kept after the page is left at
once; product analytics, the sound, the sessions in other apps with one agent and what
Fleet sees of them, off and on; `FLEET.md` written, cancelled while it is being saved,
typed on meanwhile, and unreadable; the logs saved, to a folder that isn't there, after
their page was left, and when the backend didn't start; the account, a list of
devices and a sign-out that can't be reached; and leaving for Plugins.

Of Providers, the same way, with stand-ins for two agents: the model for new sessions
picked, its effort, and both cleared; the agents, one turned off, on and made the
default, a sign-in that fails and is cancelled, an account that is added, made the main
one after the question, and deleted; the look for agents after a while in another app;
the Python that the Antigravity SDK needs, also once it comes or goes; a provider's
models ticked one after the other; keys that can't be tried or saved, of a provider, an
account, Cloudflare and Ollama, which stay in their fields; and a pull that fails. With
a stand-in for Ollama: its models found, offered and not, one pulled while the card was
closed, one cancelled, one deleted after that had failed once, a closed card that stays
closed when the providers are asked again, and an Ollama that starts to want a key.

Of Routers, the same way, with a keychain of its own and a stand-in for LiteLLM: smart
routing turned three times at once; a form without a key and without an address; a key
that is refused, kept, and replaced by one that is accepted, which puts the service to
use; the saved key's preview; a new model alone, and one with a new address, which asks
for the key; what carries the calls; a page left while a service connects; another
service picked, or that one left, while its key is tested; and "Disconnect", also of
the service that is in use.

Of Voice, the same way, with a keychain of its own and a stand-in for the models: each
engine picked, a language, the vocabulary, a provider and its models, and all of it
kept; a key saved, replaced, given up and removed; a model that comes, one that fails
twice, one that hangs and is cancelled, and one that comes after the settings were
closed, upon which the composer offers to dictate.

Of Remote, the same way, with a stand-in for `ssh` and a made-up ssh config: a server
of the config added, and one with its details; the name that follows the picked host
until one is typed; a form without a name, without a host and with a port that is none;
a server tried out with a password, cancelled at the question, tried out and then
changed, and left while ssh asks; a host key refused and trusted; a server connected,
looked at, renamed and removed; one that can't be reached and one that refuses the
password, with what ssh wrote; and a question that comes over the chat and over another
dialog. The password that was typed is in no log.

Of Tools & MCPs, the same way, with servers made for it, here and behind an address: a
server added after its name and its command were refused, tried, changed with one of its
tools let run without asking, turned off and deleted; a name that is taken; a client of
the user's own without its ID; the list read again; a server's menu by its keys; a
sign-in through to the server's tools, one that the server refuses, one whose page was
left, and a sign-out; the raw JSON opened; and a bundle that is none, one left, and one
installed after a setting that was missing and a number that was none. What was typed as
a secret and the address of the sign-in are in no log.

**Not checked:** all that needs a Mac and CI's pictures don't show: the pointer and the
keyboard on the page, the way to the switch from the run panel, the system's windows
for a folder and for the logs, the sound, and the keyboard's way back into the
composer. A real account's devices, their menu, renaming one and signing one out. A
setting that can't be saved: only by reading. Of Providers: a key that is saved, and
with it replacing one and "Disconnect"; installing an agent or Ollama; a sign-in that
succeeds, or that asks for a code; the form for a model provider's key; and how the
lists of sizes and of model providers lie over the page. Of Routers: a real service, and
macOS's own keychain. Of Voice: a real model, macOS's own keychain, and a key that can't
be saved. Of Remote: a real server, one that is lost and tried again, how a card with a
server, its menu and ssh's questions look, and the way through the form with Tab and the
arrow keys. Of Tools & MCPs: a real service, a client of the user's own, the system's
window for a bundle, and how a card with a server, its menu, the form of a server with an
address and a bundle's settings look.

## The workspace

`workspace/panes/tabs.tsx`, `workspace/panel-views.tsx` and
`workspace/panes/agent-pane.tsx`: what is open beside a chat, in tabs. The button at the
right of the chat's head shows it, as Ctrl+Shift+. or ⇧⌘. do, and its arrow has the views.

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/workspace.rs` | Which views are open and which is in front, one for all sessions; whose run shows, and a word for how it stands |
| `crates/fleetify-viewmodel/src/chat/` (`Subagent::transcript`, `ChatTranscriptVm::run_of`) | What an agent did, as a chat of its own |
| `apps/gpui/src/workspace/` | The GPUI app's: the tabs (`mod.rs`), the list of an empty one (`launch.rs`), the menu (`menu.rs`) and an agent's run (`agent.rs`) |
| `apps/macos/Fleetify/Workspace/`, `Model/WorkspaceModel.swift` | The macOS app's, likewise |
| `crates/fleetify-ffi/src/workspace.rs` | What Swift sees of it |

- **Its place** is that of Fleet's panel, and it is as wide. "Full size" hides the sidebar
  and gives it half of the window, as today.
- **The terminals** (`workspace/panes/terminal-view.tsx`) work where the session's agent
  does: in its folder, or on its server. There can be several, each with a name; the menu in
  the tabs' row opens, renames, clears, restarts and closes them and has the letters' size,
  which is kept. A shell that ended can be started again. Each session has its own, and
  they go on while another session or none of the workspace shows, where today they end as
  soon as another session opens. They end with their view, with the session, and with the
  app. In code they are `workspace/shells.rs` and `Terminal` as in
  [a terminal](#a-terminal).
- **The side chat** (`workspace/panes/side-chat-view.tsx`) asks about the session beside
  its chat. The session's own agent answers each question once, and nothing goes into the
  chat. Each session has its own for as long as the user is signed in, also while another
  one shows (`crates/fleetify-host/src/side_chat.rs`). The answer is read as it is
  written, over a transport that streams what a request is answered with
  (`Transport::open_answer`).
- **The tasks** (`workspace/panes/tasks-pane.tsx`) are the agents that the session's agent
  gave work to, the commands it left running and the dev servers it started, running and
  finished. A card opens to what the command writes, what the agent came to, or where the
  server answers. The list is `workspace/tasks.rs`, and `session_tasks.rs` in
  `fleetify-host` follows it only while somebody looks: it asks every four seconds whether
  the servers still answer, and an open card reads the output of a command that runs every
  one and a half. A command's output shows while its turn still runs, where today it only
  does once the turn is a message. The dev servers that the user started in a terminal are
  among them. "Open in Browser" opens the workspace's, or in the GPUI app the user's own.
- **The memories** (`workspace/panes/memories-view.tsx`) are the notes that Fleetify keeps
  for the project, the agent's own notes, and the CLAUDE.md and AGENTS.md that it reads. A
  card opens to be read, or to be written in place; the bin asks once whether it is meant.
  What shows is `workspace/memories.rs`, and `session_memories.rs` in `fleetify-host` reads,
  saves and deletes. It keeps what stands before the text of an agent's note, and takes a
  deleted note's line out of its MEMORY.md, one after another.
- **The changes** (`workspace/panes/diff-view.tsx`) are the git diff of the session's
  folder, here or on its server: what isn't committed, or what the branch changed. A file
  folds, and is marked as viewed for as long as the user is signed in; the lines that
  stayed as they were open from the whole file; a search leaves the files that have what is
  looked for. They are read when the view opens, after each of the agent's turns, and on
  "Refresh". `workspace/changes.rs` reads the diff and says which lines show, with their
  colours from the core, and `session_changes.rs` in `fleetify-host` asks for it. Both apps
  draw only the lines near those in sight, so a long diff costs no more than a short one,
  and copy selected lines from the diff, not from what is drawn.
- **The files** (`workspace/panes/files-view.tsx`) are the tree of the session's folder,
  here or on its server, with what git says of each, and the file that shows. A file
  opens from the tree, from the chat, from a change and from a step, at its line where
  one is named. The field over the tree finds files by name, and after "?" lines in
  them. Files and folders are made, renamed and deleted with a right click. A Markdown
  file opens as its page. `workspace/files.rs` lays the rows out, and `session_files.rs`
  in `fleetify-host` reads the open folders, what git says and the file again every few
  seconds, but only while the view shows. The text has the colours of today's editor,
  which are others than those of code in the chat
  (`crates/fleetify-content/src/code/editor.rs`). The GPUI app shows it in gpui-base's
  code editor, the macOS app in an `NSTextView`.
- **Writing in a file:** it is saved 0.7 s after the last letter, or with Ctrl+S or ⌘S where
  "Auto save" is off. A save that fails says why, and is tried again; what was written is kept
  until it is saved, also while another file shows. Where the file on the disk was changed
  meanwhile, as by an agent, the user picks which one stays; today's app overwrites it.
  `session_files.rs` does all that for both apps. Ctrl+F or ⌘F finds and replaces, in the
  macOS app in the system's own bar. The "+" beside a line names it in the message that is
  being written, or all lines that are selected around it.
- **Another than today:** a file that is renamed or deleted in the tree is followed, or
  closed; and every language that has colours in the chat has them here.
- **The browser** (`workspace/views/browser-view.tsx`) has one page for all sessions, for as
  long as its view is open. In the address field an address opens and anything else is
  searched for, with visited pages under it; there are bookmarks, the pages of this run,
  the dev servers, and widths for the page. `workspace/browser.rs` says what an address
  means and keeps all that; `browser.rs` in `fleetify-host` asks the backend's policy
  whether an address may be opened. A terminal of this computer's tells which dev server
  was started in its folder (`Terminal::tells`), and that shows beside the browser's name
  in the lists too.
- **Its page in the macOS app** is a `WKWebView` with a store of its own
  (`Model/BrowserModel.swift`, `Workspace/BrowserPane.swift`). A page has no way to the app's
  code. Where it goes, also in its frames, is asked of the core
  first. An agent that reads or opens a page gets the one that shows (`OpenPage`), and
  the page that an agent opened where nobody sees it is shown here. The menus lie over the
  live page, where today a picture of it takes its place.
- **In the GPUI app a page opens in the user's own browser**, the way out that
  [ADR-0008](adr/0008-webview-strategy.md) names for Linux: on Wayland nothing can put a web
  page into the window. Windows could have it, and doesn't yet. What needs the page is left
  out there: the way back and forward, the widths, its picture, WebKit's tools and clearing
  what pages keep, picking an element and marking the page up. Agents use the browser that
  nobody sees.
- **An agent's run** opens with a press on its step, and by itself when an agent begins to
  work. An agent that is a session of its own shows that session's chat.
- **Another than today:** a view's key brings it to the front and leaves the others open,
  where today it closes them, which ends what runs in them. A view that is open already
  comes to the front.
- **The tab in front** is brought in sight where there is no room for all of them.
- **Inside an agent on Fleet's map** ([going in](#fleets-chat-and-going-into-an-agent))
  the workspace is beside its page, in the place of Fleet's panel. It comes once the way in
  is over and goes as the way out begins. Each agent has views of its own, which begin with
  those that are open beside the chats, or with the files. `I`, a press on what the agent is
  doing and the button at the top show or hide it, and that is remembered for the next one.
  The rest works as beside a chat, but for "Full size". `Workspaces` in
  `workspace/mod.rs` says which of them shows, for both apps.
- **Another than today, there:** the terminals and the browser beside the chats go on while the
  user is inside an agent without those views.
- **Another than today, in the browser:** a page that doesn't load says why; a link that
  asks for a window of its own opens in the same page, where today nothing happens; the
  developer tools open in a release too; and a page that the user opened isn't loaded a
  second time for the agents, who are given it anyway.
- **Picking an element** of the page, in the macOS app: a press on one asks what the user wants
  to say about it, or copies its selector, its XPath, its component, its HTML or its text. The
  script that does so in the page is today's (`crates/fleetify-host/src/browser/picker.js`), and
  it can only say what was picked by going to an address that never loads. That counts only while
  the user picks, and only from the page itself, not from a frame in it (`browser::step`). The
  element waits in the composer, up to eight of them, and goes out as a quote before the message
  (`chat/element.rs`). Nothing is sent by itself.
- **Marking the page up** takes a picture of it, and the user draws on that with a pen, boxes or
  text (`Workspace/PageMarks.swift`). It is saved, or goes with the message.

**Left out:** folding code, and the arrows that do that beside the lines; how many lines the
branch changed and how many agents work beside a view's name; and in the chat's head the
session's details.

**Checked on Linux:** the GPUI app beside today's, dark: the empty list, the tabs and the
menu. Without today's: an agent's run while it works, failed, with sample text in it, and
"Full size"; and terminals: two of them, one that ends and starts again, one renamed,
larger letters, another session and back, and one on a server that a stand-in for `ssh` is.
The side chat beside today's, in both themes: empty, an answer, a failure; and one that is
stopped, a long one that is followed, and two lines in the field. The tasks beside today's,
dark: running and finished ones and a server's card; and a command whose output is
followed, selecting in it, and clearing the finished ones. The memories beside today's,
dark: all three groups and opened cards; and a note that is added, one of the agent's that
is changed and one that is deleted, with their files looked at.
The changes beside today's, in both themes: files of every kind, the menus, the
list and the search; and gaps that open, scrolling sideways, marking files as viewed, and
copying lines that are out of sight. The files beside today's, dark: the tree, a file and a
Markdown page; and both searches, the menus, a line that is gone to, and making and renaming
a file; writing, saving by itself and by hand, a save that fails and works later, finding,
replacing and undoing, and lines that are named in the chat. The browser without today's:
an address, a search, what is suggested, bookmarks and their bar, the menus, a server that
is added and one that a terminal told of. Inside an agent, also without today's: files,
changes and a terminal, hiding and showing them, going out, and the chat's own afterwards.
The macOS app's models without a window, the browser's with a stand-in for WebKit. The picker
in Chrome, and what it said there with the macOS app's composer.

**Not checked:** changes on a server; an agent's run, a side chat and tasks with a real
agent, one that is a session of its own; an agent that reads or opens the browser's page;
and the macOS app beyond CI's pictures.

## Sharing a session

`ShareMenu` in `chat/session-details.tsx`, a button in the chat's head: who can see the
session, and a copy of it as Markdown in the clipboard, or as a file. In the GPUI app it is
`chat/share.rs`, in the macOS app `Chat/ShareDialog.swift`; both read the whole session, as
its menu's Export does (`crates/fleetify-host/src/chat_export.rs`), where today's app
copies the messages that are loaded.

**Checked on Linux:** the GPUI app beside today's, dark, and copying. The macOS app's model
without a window. **Not checked:** the light theme, and saving a file from here.

## A session on a server

`remote/run-indicator.tsx` and `remote/remote-refusal-card.tsx`: the server at the right
of the chat's head with its menu, and the card of a turn that didn't start there, with a
button for each thing that can fix it.

| Where | What |
|---|---|
| `crates/fleetify-viewmodel/src/remote/session.rs` | What the chip and its menu say, the fixes of a card, and whether what was found on the server fixes it |
| `crates/fleetify-host/src/remote_servers.rs` (`is_fixed`) | Looking at the server again |
| `apps/gpui/src/chat/server_chip.rs`, `refusal.rs` | The GPUI app's |
| `apps/macos/Fleetify/Chat/ServerChipView.swift`, `RefusalCardView.swift` | The macOS app's |
| `crates/fleetify-ffi/src/chat/server.rs` | What Swift sees of it |

An agent's sign-in or install opens in [a terminal](#a-terminal), and the server is looked
at again once that ended well.

"Pick another folder", for a session whose folder is gone, brings the row back that a new
session is set up with, with the servers open in it. Once a place was picked, the app asks
whether the session is to run there: its agent starts a new conversation, and the chat's
messages stay. The row goes with its menu. A repository is cloned after the user agreed,
not before, and a container is told to the backend with its folder; when a move fails, a
notice says why, where today only the log does.

**Checked on Linux** with a stand-in for `ssh` that only says what it would run in a
terminal. The GPUI app beside today's: the chip, its menu, and the card of an agent that
isn't installed. Without today's: "Check again" before and after, the install that ends
well, a server that can't be reached and one that allows no port forwarding. The macOS
app's model over the same, without a window; and in CI's pictures the chip, its menu and a
turn that a server which can't be reached refused.

**Not checked:** a real server, an agent's real sign-in or install there.

## A terminal

`workspace/xterm-shell.tsx` and `remote/remote-terminal-dialog.tsx`. A server's menu in
Settings → Remote opens one on it.

| Where | What |
|---|---|
| `crates/fleetify-content/src/terminal/` | The screen, on `alacritty_terminal`: what a program writes becomes lines of letters with their colours (`mod.rs`, `frame.rs`), a key or the mouse becomes what the program reads (`keys.rs`, `mouse.rs`), and the colours and the cursor's blinking (`theme.rs`) |
| `crates/fleetify-host/src/terminal.rs` | A terminal with its program: what it is opened for, how it ends, and its size, which the program hears of once it stays for 80 ms |
| `apps/gpui/src/terminal/` | The GPUI app's: the pointer, the scrollbar and the clipboard (`mod.rs`), the keyboard and input methods (`input.rs`), the drawing (`paint.rs`), and the dialog (`dialog.rs`) |
| `apps/macos/Fleetify/UI/TerminalPane.swift`, `Model/TerminalModel.swift` | The macOS app's, an AppKit view that draws with Core Text; the dialog is `Settings/Remote/ServerTerminalView.swift` |
| `crates/fleetify-ffi/src/terminal.rs` | What Swift sees of it |

- **The keyboard** is the terminal's, Escape and Tab among it, so only Close closes the
  dialog, which ends the program. In the GPUI app Ctrl+Shift+C and Ctrl+Shift+V copy and
  paste, also Ctrl+Insert and Shift+Insert, and on Linux what is selected goes to the
  middle button. On macOS ⌘C, ⌘V, ⌘A and ⌘K are the terminal's, and Option is the
  program's Meta key.
- **The mouse** selects letters, words with a second click and lines with a third, and
  opens a web address with one. A program that asks for the mouse gets it, unless Shift
  is held, or Option on macOS.
- **A program can't reach the clipboard** by itself, as today.

**Checked on Linux** with a stand-in for `ssh`, dark and beside today's dialog with the
same output in it: colours, bold, underlined and turned letters, wide ones, a long line
that wraps, the wheel, selecting, copying and pasting, `less` with the wheel, a program
that ends with a code, and one that is ended by Close. The macOS app's model with the
same stand-in, without a window.

**Not checked:** a real server, input methods, Windows, and on macOS all that CI's
picture doesn't show: the keyboard, the pointer and the scrollbar.
