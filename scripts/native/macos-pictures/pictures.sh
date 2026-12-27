#!/usr/bin/env bash
# Takes pictures of the running macOS app: most who change it have no Mac. CI
# runs this (.github/workflows/macos-app.yml).
#
#   FLEETIFY_HOME=… FLEETIFY_BACKEND_PORT=… pictures.sh dark|light|map|empty|setup|welcome <folder for the pictures>
#
# `dark` fills the app's home with sample sessions, so give it a throwaway one;
# `light` takes a few of the same pictures of a later start in the light theme;
# `map` those of Fleet's map, of one with FLEETIFY_FLEET_PREVIEW=1, and `empty`
# some of the same page in a home without any session, whose user wasn't asked
# about the dashboard sync yet. `setup` goes through the first set-up, in a home
# without one, and turns off all that it asks about. `welcome` takes one of the
# sign-in screen, of a start without FLEETIFY_NOAUTH.
# The places it presses are those in a window on a display of 1024 × 768 points.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
theme=$1
out=$2
mkdir -p "$out"
swiftc -O -o "$out/hand" "$here/hand.swift"
hand() { "$out/hand" "$@"; }

picture() {
  sleep "${2:-1}"
  screencapture -x "$out/$1.png" || echo "::warning::No picture of $1."
}

if [ "$theme" = welcome ]; then
  hand window Fleetify || echo "::warning::The app has no window ($theme)."
  picture welcome 6
  rm "$out/hand"
  exit
fi

# An app that a shell starts isn't in front, and keys go to the one that is. The
# press is on an empty part of the sidebar. One that comes while the app still
# starts is lost.
if ! hand window Fleetify; then
  echo "::error::The app has no window ($theme)."
  exit 1
fi
# The set-up's window is smaller, and moves by its top.
if [ "$theme" = setup ]; then empty=(330 60); else empty=(120 580); fi
for _ in 1 2 3 4 5 6 7 8 9 10; do
  hand click "${empty[@]}"
  sleep 1
  if hand front Fleetify; then break; fi
done
hand front Fleetify || echo "::warning::The app isn't in front ($theme)."

sessions="http://127.0.0.1:$FLEETIFY_BACKEND_PORT/api/sessions"
# A session with this title that works in this folder.
session() {
  curl -fsS "$sessions" -H "Content-Type: application/json" \
    -d "{\"title\":\"$1\",\"project_path\":\"$2\",\"tool\":\"claude-code\",\"use_worktree\":false}" > /dev/null
}

# Puts sample messages into the chat of the session with this title: those of the
# file that follows, or chat.json's.
messages() {
  sqlite3 -cmd ".timeout 5000" "$FLEETIFY_HOME/fleet.db" "
    INSERT INTO messages (id, session_id, role, content, model, timestamp)
    SELECT
      session.id || '-' || key,
      session.id,
      value ->> 'role',
      value -> 'content',
      CASE value ->> 'role' WHEN 'assistant' THEN 'claude-sonnet-5-6' END,
      strftime('%Y-%m-%dT%H:%M:', 'now') || printf('%02d', key) || '.000000000+00:00'
    FROM json_each(readfile('$here/${2:-chat}.json')), (SELECT id FROM sessions WHERE title = '$1') AS session;"
}

if [ "$theme" = setup ]; then
  # A right click has what is being written there at once.
  goes_on() {
    for _ in 1 2 3 4 5 6; do
      sleep 0.7
      hand right 512 60
    done
  }
  goes_on
  picture setup 3
  # Two of them, then "Continue".
  hand click 480 300
  hand click 480 340
  sleep 1
  hand click 752 573
  goes_on
  picture setup-check 15
  # The chat is still shorter than the window.
  hand click 748 482
  goes_on
  picture setup-github 2
  hand click 287 572
  goes_on
  picture setup-look
  hand click 754 580
  goes_on
  picture setup-sync
  # "Turn it off", and "Not now".
  hand click 378 574
  goes_on
  hand click 390 574
  goes_on
  picture setup-done
  hand click 512 658
  picture way-in 1.6
  picture way-in-end 5
  rm "$out/hand"
  exit
fi

if [ "$theme" = empty ]; then
  hand over 985 640
  picture sync-notice 5
  # "Turn it off".
  hand click 455 476
  picture empty 6
  rm "$out/hand"
  exit
fi

if [ "$theme" = map ]; then
  session "Speed up the search" /usr/local
  session "Tidy up the icons" /usr/local
  session "Rename the settings" /opt
  # Off the sidebar, whose rows open a card under the pointer.
  hand over 985 640
  picture map 6
  hand over 393 302
  picture map-card 3
  hand over 564 295
  picture map-station
  hand key 1
  picture map-selected 2
  # A press opens a card.
  hand click 340 262
  picture map-open 3
  hand right 340 262
  picture map-menu
  hand key escape
  # Space closes it again.
  hand key 49
  sleep 2
  # "H" leads to the hub.
  hand key h
  picture map-hub 2
  # The island's button for the activity. Elsewhere the island opens.
  hand over 820 60
  picture map-island
  hand over 985 640
  hand key 37
  picture map-activity
  hand key 37
  hand key 44 shift
  picture map-keys
  hand key escape
  # ⌘K opens the island, ⌘ with a digit goes to a section, and down to a row.
  hand key 40 cmd
  picture map-control 2
  hand key 2 cmd
  picture map-control-agents
  hand key 124
  picture map-control-actions
  hand key 22 cmd
  picture map-control-mode
  hand key 125
  hand key 125
  picture map-control-rules
  hand type "zoom"
  picture map-control-search
  hand key escape
  hand key escape
  picture map-control-closed 2
  # The composer: what Fleet said last, its menus, and whom to mention.
  hand click 640 529
  picture map-said 2
  hand key escape
  hand click 390 634
  picture map-modes
  hand key escape
  hand click 500 634
  picture map-run
  hand key escape
  hand click 338 634
  picture map-attach
  hand key escape
  hand click 600 596
  hand type "@"
  picture map-mention
  hand key escape
  hand key 51
  # Into the first agent: on the way, there with its workspace, without that and
  # with its menu, and out again.
  hand key escape
  hand key 1
  hand key 36
  picture map-dive 0
  picture map-inside 4
  hand key 34
  sleep 1
  hand click 937 53
  picture map-inside-menu
  hand key escape
  hand key escape
  picture map-out 2
  # Fleet's chat as a page of its own, by the switch in the sidebar.
  hand click 230 53
  picture fleet-chat 3
  # Fleet's panel beside the map, with what Fleet offers once it isn't off: a
  # session's page, its menu, what Fleet knows of the user and a question.
  hand click 206 53
  sleep 2
  hand key h
  sleep 2
  hand click 390 634
  hand click 410 267
  hand click 993 53
  picture map-panel 3
  hand click 800 475
  picture map-panel-page 2
  hand click 655 105
  hand right 800 475
  picture map-panel-menu
  hand key escape
  hand click 800 384
  hand click 690 160
  picture map-panel-ask 2
  # A mode in which Fleet plans. There is no planner here, which its box says.
  hand click 992 61
  sleep 1
  hand click 390 634
  hand click 410 310
  picture map-plans-next
  hand click 600 596
  hand type "Get rid of the old API"
  hand key 36
  picture map-plan 3
  rm "$out/hand"
  exit
fi

if [ "$theme" = light ]; then
  picture light-window 8
  hand key 1 cmd
  picture light-chat 3
  hand scroll 640 400 -500
  picture light-chat-up
  hand click 300 673
  picture light-run-panel
  hand key escape
  hand key 3 cmd
  picture light-formulas 3
  hand key 1 cmd
  sleep 1
  hand key , cmd
  picture light-settings 2
  hand key escape
  # The routines. Nothing here runs one.
  hand click 64 191
  hand over 985 640
  picture routines 3
  hand click 460 138
  picture routine-templates 2
  hand click 529 138
  picture routine-logs
  hand click 500 185
  picture routine-run 2
  hand click 380 93
  picture routine 2
  hand click 928 152
  picture routine-delete
  hand key escape
  # The form. Nothing here is saved.
  hand click 340 93
  sleep 1
  hand click 940 93
  picture routine-form 2
  hand click 935 418
  picture routine-modes
  hand key escape
  hand click 600 644
  picture routine-models 2
  hand key escape
  hand scroll 640 400 2000
  picture routine-form-end
  rm "$out/hand"
  exit
fi

# The first one made is the first in the list, and the one with the messages.
for title in "Fix the flaky test" "Write the upgrade guide" "Review the new sidebar"; do
  session "$title" /tmp
done
messages "Fix the flaky test"

# The first launch's tour lies over the window until it was seen or skipped.
picture tour 8
hand key 36
picture tour-next
hand key 36
picture tour-last
hand key escape
picture window 2
hand key 1 cmd
picture chat 3
hand scroll 640 400 -500
picture chat-up
# On a line of the list.
hand double 400 390
picture selected
hand right 400 390
picture selection-menu
hand key escape
hand click 330 53
picture renaming
hand key escape
# Where a session is exported to: its menu, "Export", "Markdown".
hand right 100 329
sleep 1
hand click 140 479
sleep 1
hand click 140 390
picture export 3
hand key escape
# What the agent does, from the mark before the field.
hand click 301 631
picture presence-card 2
hand key escape
# How the chat reads: "⋯", then Reading and Focused, and Clean again for the rest.
hand scroll 640 400 2000
hand click 942 631
sleep 1
picture chat-menu
hand click 713 590
hand key escape
picture chat-reading 2
hand click 924 631
sleep 1
hand click 880 590
hand key escape
picture chat-focused 2
hand click 942 631
sleep 1
hand click 805 590
hand key escape

# The outline: the list of what the user said, and the page at the first of it.
hand over 286 100
picture outline 2
hand click 380 128
hand over 640 500
picture outline-first 2
hand scroll 640 400 8000

# The composer, whose field is at the end of the page.
hand click 600 633
hand type "Look at the outbox once more, and at what closes it"
picture typed
hand key a cmd
hand key 51
hand type "/"
picture commands
hand key escape
hand key 51
hand click 300 673
picture run-panel
hand key escape
hand click 925 632
picture attach-menu
hand key escape
hand click 955 632
picture more-menu
hand key escape
# The arrow comes beside the microphone, which isn't pressed itself: macOS would
# ask whether the app may listen.
hand over 977 632
picture microphone
hand click 984 632
picture microphones
hand key escape

# Who can see the session.
hand click 920 53
picture share
hand key escape

# What is open beside the chat: the list of views, two of them, and the menu.
hand key . cmd shift
picture workspace 2
hand key d cmd shift
hand key f cmd shift
picture workspace-tabs
hand click 836 53
picture workspace-menu
# A shell in the session's folder, and one more.
hand click 736 180
picture workspace-terminal 3
hand click 930 53
picture workspace-terminal-menu
hand click 850 91
picture workspace-terminals 3
# Questions beside the chat.
hand key ';' cmd
picture side-chat 2
hand key . cmd shift
sleep 1
# What goes on beside it, from the menu of the views.
hand click 1001 53
hand click 804 214
picture tasks 2
hand key . cmd shift
sleep 1
# What its agent remembers.
hand click 1001 53
hand click 804 244
picture memories 2
hand key . cmd shift
sleep 1
# What its folder has changed: a sample repository, for as long as that shows.
sample() { git -C /tmp -c user.name=Sample -c user.email=sample@example.com "$@"; }
sample init -q -b main
echo '*' > /tmp/.git/info/exclude
cp "$here/pictures.sh" "$here/hand.swift" /tmp/
sample add -f pictures.sh hand.swift
sample commit -qm "Sample files"
perl -pi -e 's/^# (.*)$/# $1 Once more./ if $. < 12; $_ .= "# A new line\n" if $. == 60' /tmp/pictures.sh
perl -ni -e 'print unless $. > 4 && $. < 8' /tmp/hand.swift
printf '# The shop\n\nRun `npm test` before each commit.\n' > /tmp/SHOP.md
sample add -fN SHOP.md
hand key d cmd shift
picture changes 4
# The list of the files, and the search.
hand click 962 97
hand click 928 97
sleep 1
hand type window
picture changes-find 2
hand key escape
# Its files: the tree, a file as text, and a Markdown file as its page.
hand key f cmd shift
picture files 4
hand key p cmd
sleep 1
hand type pictures.sh
sleep 2
hand key down
hand key return
picture files-text 4
hand key f cmd
sleep 1
picture files-find
hand key escape
# The bar takes its time to go, and the keyboard with it.
sleep 1
hand key p cmd
sleep 1
hand type SHOP
sleep 2
hand key down
hand key return
picture files-page 3
# The branches under the composer: one with a commit of its own, whose base is a
# commit behind a remote in a folder.
hand key . cmd shift
remote=$(mktemp -d)
sample switch -qc fix/the-queue
sample commit -qam "Keep the order"
git init -q --bare "$remote"
sample remote add origin "$remote"
ahead=$(sample commit-tree -p main -m "News" "main^{tree}")
sample push -q origin "$ahead:refs/heads/main" "main:refs/heads/release-1"
sample fetch -q origin
sleep 6
hand click 480 673
picture branch-menu 2
hand key escape
hand click 557 673
sleep 1
hand click 560 637
sleep 1
hand type release-2
picture branch-base
hand key escape
hand key escape
hand click 600 673
picture branch-changes 3
hand key . cmd shift
# Its pull request, once the user is signed in to GitHub's CLI and comes back.
touch /tmp/gh-signed-in
hand front Finder
sleep 1
hand front Fleetify
sleep 12
picture pull
hand click 470 673
picture pull-list
hand key escape
hand click 959 673
picture pull-checks
hand key escape
hand click 983 673
picture pull-merge
hand key escape
# One is made for a branch that has none: the question, and the dialog to write it.
sample switch -qc fix/the-prices
echo "Two kinds of bread." >> /tmp/SHOP.md
sample commit -qam "Name the kinds of bread"
sleep 12
hand click 956 673
picture pull-create
hand key escape
hand click 980 673
sleep 1
hand click 900 612
picture pull-dialog 2
hand key escape
# There is no agent here to review the changes, which the dialog says.
hand click 922 673
picture pull-review 4
hand key escape
# What the app answers to its own commands.
order() {
  hand click 600 633
  hand type "$1 "
  hand key 36
}
echo "Rye bread, on Fridays." >> /tmp/SHOP.md
order /diff
picture order-diff 3
# The details of the session: a column, and a card beside its changes.
hand click 952 53
picture details 3
hand click 770 353
picture details-context 2
hand click 770 353
sleep 1
# Its end: the menu of the changes, and a command under its program.
hand scroll 860 500 3000
sleep 1
hand click 994 653
picture details-menu 2
hand key escape
hand click 760 344
sleep 1
hand click 780 380
sleep 1
hand click 800 407
picture details-tools 2
hand click 760 344
hand scroll 860 500 -3000
sleep 1
hand key . cmd shift
picture details-floating 3
hand key . cmd shift
sleep 1
hand click 952 53
sleep 1
# Another session at the chat's right edge: where it goes, and the two chats.
hand hold 120 377 950 400
picture split-drop 1
hand let 950 400
picture split 3
hand key d cmd shift
picture split-changes 3
hand key . cmd shift
sleep 1
hand click 994 53
sleep 1
hand click 120 328
sleep 1
# That one had no messages, so it introduced itself, and its folder named it. Its
# own name is looked for further down.
named_id=$(sqlite3 -cmd ".timeout 5000" "$FLEETIFY_HOME/fleet.db" "SELECT id FROM sessions WHERE title = 'tmp';")
[ -z "$named_id" ] || curl -fsS -X PATCH "$sessions/$named_id" -H "Content-Type: application/json" \
  -d '{"title":"Write the upgrade guide"}' > /dev/null
mkdir -p /tmp/.claude/skills/changelog /tmp/.claude/skills/flaky-tests
printf -- '---\nname: changelog\ndescription: Writes the changelog of the week.\n---\n' \
  > /tmp/.claude/skills/changelog/SKILL.md
printf -- '---\nname: flaky-tests\ndescription: Finds the tests that fail only now and then.\n---\n' \
  > /tmp/.claude/skills/flaky-tests/SKILL.md
printf '# The shop\n\n- Prices are in whole pounds.\n- Ask before a new supplier.\n' > /tmp/CLAUDE.md
order /skills
picture order-skills 3
order /memory
picture order-memory 3
order /mcp
picture order-mcp 3
order /help
picture help 2
hand click 560 137
picture help-commands 2
hand key escape
# Two of the user's own prompts.
for prompt in "Weekly changelog" "Review my branch"; do
  slug=$(tr 'A-Z ' 'a-z-' <<< "$prompt")
  mkdir -p "$FLEETIFY_HOME/library/items/$slug" "$FLEETIFY_HOME/prompts"
  cat > "$FLEETIFY_HOME/library/items/$slug/meta.json" <<JSON
{"id": "$slug", "kind": "prompt", "name": "$prompt", "slug": "$slug", "description": "A sample to send",
 "created_at": "2026-12-01T10:00:00Z", "updated_at": "2026-12-01T10:00:00Z"}
JSON
  echo "Say hello." > "$FLEETIFY_HOME/prompts/$slug.md"
done
order /prompts
picture prompts 3
hand type "week"
picture prompts-found 2
hand key escape
rm -rf "$FLEETIFY_HOME"/library/items/{weekly-changelog,review-my-branch}
rm -f "$FLEETIFY_HOME"/prompts/{weekly-changelog,review-my-branch}.md
rm -rf "$remote" /tmp/.git /tmp/gh-signed-in /tmp/.claude /tmp/CLAUDE.md
# The browser, with a page of this Mac's, and its menu.
site=$(mktemp -d)
cat > "$site/index.html" <<'HTML'
<!doctype html><title>The shop</title>
<body style="font: 16px -apple-system; margin: 48px; background: #fffaf2; color: #222">
<h1>The shop</h1><p>Bread, tea and a bicycle bell.</p><button>Add to basket</button>
HTML
python3 -m http.server 5173 --bind 127.0.0.1 --directory "$site" > /dev/null 2>&1 &
server=$!
hand key b cmd shift
picture browser-empty 3
hand click 780 97
sleep 1
hand type localhost:5173
hand key return
picture browser 6
hand click 1004 97
picture browser-menu 2
hand key escape
# An element of it is picked for the chat, and the page is marked up.
hand click 928 90
sleep 1
hand click 724 264
sleep 1
hand type "Make it green"
picture browser-pick
hand key return
picture browser-picked 2
hand click 928 90
sleep 1
hand click 683 674
sleep 2
hand drag 680 160 900 200
picture browser-marked
hand click 928 90
kill $server
rm -rf "$site"
hand key . cmd shift
sleep 1

# A new session, whose composer is in the middle of the page.
hand key n cmd
picture new-session
hand click 345 365
picture source-menu
hand click 418 266
picture remote-tab 2
# What a tab holds has a height of its own, and the menu grows upwards.
hand click 480 190
picture container-tab 2
hand click 375 251
picture git-tab 2
hand click 341 117
hand key escape
# The folder of the sessions above.
hand click 447 320
picture folder 3
hand click 490 365
picture branches
hand key escape
# Without a folder it doesn't start, but its composer docks.
hand key n cmd
hand click 600 405
hand type "Hello"
hand key 36
picture no-folder 3

# The settings open on General. Their pages' names are 32 points apart.
hand key , cmd
picture settings-general 2
hand scroll 640 400 700
picture settings-general-middle
hand scroll 640 400 2000
picture settings-general-end
hand click 120 134
picture settings-account 3
hand click 120 198
picture settings-theme
# Providers opens on those with a key. Nothing here installs or signs in.
hand click 120 230
picture settings-providers 3
hand click 500 341
picture settings-provider 2
hand click 332 246
picture settings-agents 5
hand click 500 341
picture settings-agent 2
hand click 800 177
picture settings-models
hand key escape
hand click 120 262
picture settings-plugins
# Nothing here is saved or connected.
hand click 120 294
picture settings-remote 2
hand click 920 159
picture settings-remote-form
hand key escape
# A server whose name leads nowhere, which ssh says in its terminal. The page
# reads the servers as the settings open.
curl -fsS "${sessions%/sessions}/remote/connections" -H "Content-Type: application/json" \
  -d '{"name":"staging","host":"staging.invalid","user":"deploy"}' > /dev/null
hand key escape
hand key , cmd
hand click 120 294
picture settings-remote-server 2
hand click 944 246
hand click 870 349
picture server-terminal 4
# Its "Close": every key is the terminal's.
hand click 895 619
# Nothing here saves a key or downloads a model.
hand click 120 326
picture settings-voice 2
hand click 500 276
picture settings-voice-key 2
hand click 500 403
picture settings-voice-languages
hand key escape
hand click 500 321
picture settings-voice-models 2
# Nothing here connects a service.
hand click 120 358
picture settings-routers 2
hand click 500 632
picture settings-router
hand scroll 640 400 2000
picture settings-routers-end
hand click 120 390
picture settings-rules 2
# "Add rules", at the end of the card's first row.
hand click 918 246
picture settings-rules-edit
# A server is added that is never started.
hand click 120 422
picture settings-tools 2
hand click 961 157
picture settings-tools-form
hand click 512 181
hand type "files"
hand click 512 314
hand type "true"
hand click 726 615
picture settings-tools-server 2
hand click 944 252
picture settings-tools-menu
hand key escape
hand click 120 454
picture settings-diagnostics
hand key escape
picture settings-left

# The library. Its lists' names are as far apart as the settings' pages. The
# prompt is written into the throwaway home, and no hook is saved.
hand click 64 255
picture library 3
hand click 943 182
hand type "Release notes"
hand click 512 500
hand type "Write the notes of this release."
picture library-form
hand click 735 619
picture library-items 3
hand click 947 280
picture library-menu
hand key escape
hand click 120 230
hand click 943 182
hand click 512 165
picture library-agents
hand click 400 211
picture library-hook
hand key escape
hand click 120 262
hand click 943 182
picture library-rule
hand key escape
hand click 120 358
picture library-mcp
hand key escape

# The plugins. Nothing here installs one or adds a source. "Sources" leads back to
# what there is to discover the second time.
hand click 64 223
picture plugins 6
hand click 862 93
picture plugins-installed 2
hand click 958 93
picture plugins-sources 2
hand click 927 158
picture plugins-source-form
hand key escape
hand click 958 93
sleep 1
# The page of one that isn't installed, and of the one for GitHub, which is.
hand click 430 460
picture plugin-page 4
hand click 400 276
picture plugin-components
hand click 617 276
picture plugin-changelog
hand click 330 93
sleep 1
hand click 430 327
picture plugin-github 4
# Nobody signs in here.
hand click 932 155
picture github 3
hand key escape
hand click 542 276
picture plugin-settings 2
hand click 330 93
sleep 1
hand scroll 640 400 700
picture plugins-middle
hand scroll 640 400 4000
picture plugins-end

# The palette, and feedback that isn't sent.
hand click 64 127
picture palette 2
hand type "upgrade"
picture palette-found
# The arrow down, then Return.
hand key 125
hand key 36
hand type "Add the new settings"
picture palette-task
hand key escape
hand key escape
hand key , cmd
sleep 1
hand click 88 647
sleep 1
hand type "The sidebar is quick."
picture feedback
hand key escape
hand key escape

# A session on the server that can't be reached. The list reads anew only once in
# a while. The session goes again, so that the light pictures' list is as it was.
server=$(curl -fsS "${sessions%/sessions}/remote/connections" | sed 's/.*"id":"\([^"]*\)".*/\1/')
moved=$(curl -fsS "$sessions" -H "Content-Type: application/json" -d "{\"title\":\"Move the shop\",
  \"tool\":\"claude-code\",\"exec_mode\":\"ssh\",\"remote_connection_id\":\"$server\",
  \"remote_workdir\":\"/srv/shop\",\"use_worktree\":false}" | sed 's/^{"id":"\([^"]*\)".*/\1/')
sleep 12
# From the list: on the page of the plugins ⌘K looks for one of those.
hand click 88 511
sleep 2
hand click 600 633
hand type "Hello"
hand key 36
picture server-refusal 8
hand click 860 53
picture server-chip
hand key escape
curl -fsS -X DELETE "$sessions/$moved" > /dev/null

# An agent that waits while another chat shows, and the card beside a row. The list
# reads anew only once in a while.
waits() { sqlite3 -cmd ".timeout 5000" "$FLEETIFY_HOME/fleet.db" "UPDATE sessions SET status = '$1' WHERE title = 'Write the upgrade guide';"; }
waits waiting
hand click 120 328
sleep 12
picture waiting
hand over 120 328
picture session-card 2
waits idle

# Formulas, in a chat that nothing else shows.
messages "Review the new sidebar" formulas
hand key 3 cmd
# Away from the list, whose card would lie over them.
hand over 640 560
picture formulas 3
hand scroll 640 400 -500
picture formulas-up

# A session that has no folder yet, with the row to pick one over its composer. The
# list reads anew only once in a while.
session "No folder yet" /tmp
unset_id=$(sqlite3 -cmd ".timeout 5000" "$FLEETIFY_HOME/fleet.db" "
  UPDATE sessions SET project_path = '' WHERE title = 'No folder yet';
  SELECT id FROM sessions WHERE title = 'No folder yet';")
sleep 12
hand key 4 cmd
hand over 640 400
picture unset-folder 3
curl -fsS -X DELETE "$sessions/$unset_id" > /dev/null

# What Fleet said last, for the pictures of its map.
session "Staff Agent" ""
messages "Staff Agent"
rm "$out/hand"
