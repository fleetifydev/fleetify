# What to look at on a Mac

What in the [macOS app](README.md#the-macos-app) rests on how AppKit or SwiftUI behaves, and
so can be off although everything compiles and CI's pictures look right. After a change, look
at what it can touch; before a release, go through all of it, in this order, since the first
steps need the one before. "0.4.0's" is the design's reference
([ADR-0009](adr/0009-design-and-motion-tokens.md#the-same-design)).

1. `npm run dev` builds.
2. The window opens in the middle of the main display, with the sidebar at its left
   and "Agents you start show up here, grouped by project." in it. A session made in
   this home appears by itself. Another terminal makes one, here in slot 0:

   ```bash
   curl -s http://127.0.0.1:8865/api/sessions -H 'Content-Type: application/json' \
       -d '{"title":"Hello","project_path":"/tmp","tool":"claude-code","use_worktree":false}'
   ```

3. `ls apps/macos/build/xcode/Build/Products/Debug/Fleetify.app/Contents/MacOS`
   lists the four `fleet-*-mcp` programs next to `Fleetify`.
4. ⌘Q ends the app within a moment, and the next start doesn't log "previous session
   ended without a clean shutdown". The red button closes the window only: the app
   stays in the Dock, whose icon opens the window again where it was.
5. The window next to 0.4.0's, in light and dark, at the same size. Most
   likely to be off, as each rests on how AppKit or SwiftUI behaves:
   - the window's three buttons in the sidebar's top row, also after resizing, after
     full screen, and when another app is in front;
   - the see-through sidebar and account menu, whose corners have to be round;
   - moving the window by the sidebar's top row and the page's top, and a double
     click there;
   - text: Geist rather than the system's font, and on the same line as 0.4.0's;
   - a menu opened by a right click or a click with Control held, and closed by a press
     beside it, Escape and its letters;
   - dragging a session onto another, and onto "Drop here to pin", while a plain
     click still opens it;
   - folding a group and a session's nested ones, and the card beside a row;
   - Tab, Space and Return in a dialog, with Keyboard navigation on and off in the
     system's settings.
6. A chat. An agent that is installed fills it; without one,
   `scripts/native/macos-pictures/pictures.sh` puts sample messages into the home of a
   running app (and then takes over the mouse, for its pictures). Most likely to be off:
   - selecting text from one paragraph into the next, by letters, words (a double
     click) and whole texts (a third), also past the page's edge, and ⌘C;
   - the pointer over text, links and code: an I-beam, a hand, and back;
   - the wheel over a wide table or a long line of code, which has to move the page
     up and down and only its own content sideways;
   - the page following an answer as it grows, staying where it is once scrolled up,
     and the button that leads back down;
   - "Show earlier messages", which must not move what is being read;
   - a very long answer, which may be higher than what a layer can draw;
   - the name in the head: a click changes it, Return keeps it, Escape doesn't.
7. The composer under it. Most likely to be off:
   - the keyboard is in the field when a chat opens, also after a click in the sidebar;
   - the field's lines: as far apart as 0.4.0's, the letters in the middle of them, the
     words of the empty field at the same place, growing up to 220 points and then
     scrolling;
   - Return, ⇧Return, Tab and ⇧Tab, the arrows in the lists and for earlier messages,
     ⌘Z, and an input method for Chinese or Japanese, whose Return only ends the word;
   - pasting a screenshot, a file copied in Finder and text, and dropping files on the
     field and beside it;
   - the menus over the two buttons at the end and the run panel over the line below:
     they lie over the messages, close with a press beside them, and none is cut off;
   - the wheel over the model and effort, which changes the effort by one step a time;
   - a permission and a question (ask the agent to run a command, or to ask you
     something): how the panels open, and their keys.
   - dictation, with the button at the end of an empty field: macOS asks for the
     microphone once, the button's bars move while the app listens, and a second press
     puts what was said into the field. The arrow beside it lists the microphones, a
     headset that was just plugged in too. After "Don't Allow" it says that it can't
     listen, until the app gets the permission in the system's settings.
8. A new session, with ⌘N. Most likely to be off:
   - the composer in the middle of the page under "What are we working on?", and how it
     moves down with the first message, its field in one piece all the way, and up
     again with the next ⌘N from a chat;
   - the row over it, which wraps in a narrow window, and the card with the last folder
     over "Pick folder";
   - "Pick folder", "Browse local folder" and "+", which open the system's window to
     pick a folder;
   - the menus over the row: none is cut off, each closes with a press beside it and
     with Escape, a long list scrolls in itself, and the branches' field has the
     keyboard as it opens.
9. The settings, with ⌘,. Most likely to be off:
   - the page over a chat: nothing of the chat shows, its I-beam doesn't come through,
     and after Escape the keyboard is back in the composer and the chat where it was;
   - "Bypass" in the run panel while it is locked: General opens, scrolls to its switch
     and lights it up;
   - switches: the thumb's way, and the ring around one with Keyboard navigation on;
   - General → "Default workspace folder", and Diagnostics → "Export logs", which open
     the system's windows;
   - Rules → "Edit": the field has the keyboard, its lines are as far apart as the
     text's before, quotes stay straight, and a long text scrolls in it;
   - Account: a device's menu at the end of the list stays in the window;
   - Providers: the picker under "Sessions Default" ends where the card does, its search
     field has the keyboard as it opens, and pressing a row doesn't take it away;
   - Providers: a key's field keeps the keyboard and what is typed when the eye shows it
     and hides it again, and the buttons beside a field are as high as it is;
   - Providers: the list of sizes under "Download a model", also at the window's bottom,
     where it opens upwards, and its arrow keys and Return;
   - Providers: a sign-in, an installation and a pull that goes on while its card is
     closed;
   - Remote: in the form Tab stays inside it, the arrow keys move "Server", "New
     sessions" and "Commands", Return saves, and Escape leaves it, or only the list of
     hosts while that is open;
   - Remote: a server whose key ssh doesn't know yet. "Cancel" has the keyboard, so that
     Return doesn't trust it. With a password, the field has it.
   - Tools & MCPs: "Install an MCP bundle" opens the system's window, which offers only
     `.mcpb` and `.dxt` files;
   - Tools & MCPs: in the form Tab goes from field to field and out of the arguments, the
     two fields of a variable share their row one to two, and a long form scrolls in
     itself;
   - Tools & MCPs: "Authenticate" opens the browser, the server says "Checking…" until the
     sign-in is over, and its tools are counted then.
10. Fleet's map, with `FLEETIFY_FLEET_PREVIEW=1` and a few sessions in two or three
    folders. Most likely to be off:
    - how it moves: a drag, a flick, two fingers, a mouse's wheel, a pinch and ⌘ with the
      wheel, all as smooth as the display allows, and nothing drawn while it rests
      (Activity Monitor shows the app at 0 %);
    - the pointer: an open hand on the page, a closed one while dragging, a pointing one
      over a card, a name and the hub, and an arrow over what lies on the map;
    - the hint of a card, of its line and of its servers, after the pointer rests;
    - the text on the cards, which keeps its size while the map zooms, on the same lines as
      0.4.0's, and the lines between a card and the hub, which don't show through each
      other;
    - the hub's name, which is wiped in, and its light while the hub is selected;
    - the keys: digits, arrows, Tab, `J`, `K`, `N`, `H`, `Z`, `0`, `+`, `-`, Return and Escape,
      also right after coming back from a chat, and Tab and Return with Keyboard navigation
      on;
    - an open card: how it unfolds and the others make room, that its text keeps its place
      while the map zooms, a click on a step and on a file, the wheel over a long command
      and over the rest, and the menu under a right click;
    - what an agent asks in one: the buttons, `A` and `D`, the digits, Tab into the field
      for an answer of one's own, typing there without the map hearing it, Return to send
      it and Escape to leave it;
    - the island at the top: how its rings grow and its mark breathes while an agent works,
      how one fact makes way for the next, its buttons under the pointer, the window
      dragged beside it but not by it, and the wheel over the activity, which doesn't
      reach the map;
    - the control centre: how it grows out of the island and shrinks again, that it opens
      while the pointer rests there but not over a button or while the map is dragged, that
      the search has the keyboard after a press in it or ⌘K, that a list which scrolls under
      a resting pointer picks nothing, the lists of its tiles, the budget with Return, Tab
      and Escape, and the editor of the rules, which fills the room and scrolls in itself;
    - the composer under it: that the map keeps clear of it as it grows, its shadow on the
      line at its end, a press in it and Escape back to the map, the map's keys while it is
      written in, the last exchange under a resting pointer, at a press and with the wheel
      over it, the wheel over the model, the menu over `…`, and the facts of a session with a
      long branch in a narrow window;
    - the page before there is an agent (a new `FLEETIFY_HOME`): its lines, which end at each
      item and meet in the middle, also as the window gets smaller;
    - going into an agent (Return on its card) and out again (Escape): that the map comes
      closer around the card and its page out of it without a jump or a stutter, that a
      card's texts stay sharp once the map is back, that the wheel, a press and a pinch on
      the page don't reach the map behind it, text that is selected there, and the keys:
      right after coming in, after a press on the page, and after Escape out of its field;
    - the header there: its buttons and the menu behind `…`, a new name with Return and
      Escape, and what is cut off with a long branch in a narrow window;
    - Fleet's chat, by the switch in the sidebar: how the map and the chat take each other's
      place while the composer glides, that its field has the keyboard then, and the greeting
      with its ways to start (a new `FLEETIFY_HOME`), whose composer goes down with the first
      message;
    - Fleet's panel, by the button at the top right: that the page beside it makes room without
      a stutter as it opens and closes, its edge under the pointer and while it is dragged, the
      page beside it at the panel's widest, the ring of a session that works and the bars of
      one that waits, a session's page and the way back to where the list was, its menu, the
      fields for a question and for what Fleet knows with Return and Escape, and how it comes
      in when Fleet's page is opened again;
    - "Co-pilot" and "Auto" under the composer's field: the note over the composer, and the box
      for a goal, that the map makes room for it, that a long plan scrolls and the map behind it
      doesn't, and that a double click on a task's `×` leaves out only one. Without a planner,
      as in the preview, the box offers a folder for a new agent.
11. The Library, from the sidebar. Most likely to be off:
    - the settings over it, by ⌘, and "Manage in Settings", and Escape back to where it was;
    - an item's menu, also in the last row of a long list, and its first three rows: Finder
      with the file selected, the editor, and the path in another app;
    - a form in a low window: that it scrolls and that Tab brings the next field in sight, the
      wheel over the text in it, and the corner that makes the text higher;
    - the list of agents: under its field as that grows by a line, over it near the window's
      bottom, and the arrow keys, Space and Escape in it;
    - "Import from file", "Choose folder…" and "Choose file…", and that a press beside the form
      closes it only while nothing was changed.
12. The plugins, from the sidebar. Most likely to be off:
    - a press on a card and on the button in it, which do different things, also with the
      keyboard, and the card's colours under the pointer;
    - the cards of a row, which are as high as the highest, and the row of picks with a wheel, a
      trackpad and its bar;
    - the dialogs, which darken the page but not the sidebar, and which a press on the sidebar
      doesn't close;
    - installing one that wants a secret: Tab, Return, and what is typed shown as dots;
    - the page of a plugin with a long README: its tables and its code, which scroll to the side,
      a picture, one that waits for a press, and links;
    - "Connect" of a server that isn't GitHub's: the browser, the way back to the app, and how
      the page goes on once the sign-in went through.
13. Connecting GitHub, from the page of GitHub's plugin: the browser and the way back, the
    question of the Keychain, an account with organizations, "Use GitHub CLI" with its code, and
    that closing the dialog doesn't stop a sign-in.
14. The routines: a card with its menu, running one now, the page of a run while its agent
    works, "Needs you" when it asks, and a scheduled one with every window closed. In the form:
    typing in the time with Tab and the arrows, and the folders under their field.
15. The command palette with ⌘K: the pointer and the arrows in its list, a task for an agent,
    and the same over the settings. Feedback from the account's menu, with a picture.
16. The first launch's tour, which comes again without `tourComplete` in
    `app-data/fleet.config.json`: the card's way from one part to the next, and its tip.
17. Signing in without `FLEETIFY_NOAUTH`: the launch's motion, the browser and the way back, the
    question of the Keychain, the window that grows, and "Log out".
18. The first set-up, in a home without `onboardingComplete`: signing in to an agent, a key, GitHub,
    and the way onto the map as the window grows.
19. [The effects](README.md#the-effects-in-swiftui).
