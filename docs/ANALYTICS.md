# Fleetify analytics — what we send, what we don't

Fleetify has two independent telemetry channels. Dashboard sync is on by
default, and you can turn it off at any time; product analytics is off
until you turn it on. Both are switched in **Settings → General →
Privacy**.

| Channel | Destination | Default | Settings |
|---|---|---|---|
| `Dashboard sync` | Fleetify cloud (`fleetify.dev`) | **ON** | Privacy → Dashboard sync |
| `Product analytics` | PostHog Cloud (EU, Frankfurt) | **OFF** | Privacy → Product analytics |

PostHog derives an approximate location, such as the country and city,
from the IP address each event comes from; Fleetify's PostHog project
then discards the address.

Onboarding ends with one step for each. The first tells you what
dashboard sync sends and that it is on, with two buttons: **Keep it on**
and **Turn it off**. The second asks about product analytics, and **Not
now** leaves it off. Dashboard sync starts once you answer the dashboard
step; after that it is on unless you turn it off. If you leave
onboarding before answering, both channels stay off. If you go through
onboarding again after turning dashboard sync off, that step says it is
off, with **Keep it off** and **Turn it on**. If you finished onboarding
before it had the dashboard step, Fleetify asks you that question one
time, once you're signed in, and sends nothing to the dashboard until you
answer.

---

## Dashboard sync

Shows your sessions on your fleetify.dev dashboard. It is linked to your
Fleetify account: while it is on, the app asks `fleetify.dev` for a ticket
with your sign-in token and this install's device id (a random UUID kept in
`~/.fleetify/device.json`), then keeps one WebSocket open to it.

### On by default, with a switch

Dashboard sync starts only once you answer. On a new
installation, that is when you answer the dashboard step during
onboarding; after that it is on unless you turn it off. That step tells
you what it sends, and either of its buttons saves your choice. An
installation that finished onboarding before that step existed has no
saved choice, so Fleetify asks it the same question, with the same two
buttons, one time, once you're signed in. Nothing is sent to the dashboard
until you answer. If your answer can't be saved, it holds until Fleetify
restarts, and the next launch asks again.
**Settings → General → Privacy → Dashboard sync** turns it off, or back
on, at any time. If you turned off the **Anonymous usage analytics**
switch in an earlier version, sync stays off, and you aren't asked.

A settings file (`fleet.config.json`) that exists but can't be read or
parsed keeps sync off until you turn it on again: sync stays off for that
launch, and Fleetify saves it as off. A file that couldn't be parsed is
first copied next to it as `fleet.config.json.corrupt-<hash>`; one that
couldn't be read is moved aside, whole, as
`fleet.config.json.unreadable-<timestamp>`.

### What dashboard sync sends

Six event kinds, built in
`crates/fleetify-backend/src/services/telemetry/emitters/`. Before an
event is queued, and again just before it is sent, `cloud_view` deletes
its `activity_summary` and cuts its `project_path` down to the folder
name (`~` for your home folder itself). What is left is everything that
leaves the machine:

| Event (`kind`) | When | Fields |
|---|---|---|
| `session_start` | A session is created, or Fleetify sends its first message to a session from a terminal or from Claude's background | `local_session_id`, `tool`, `model`, `status`, `session_title`, `project_path`, `occurred_at` |
| `session_stop` | A session is deleted | `local_session_id`, `tool`, `status` (always `stopped`), `occurred_at` |
| `cost` | An agent turn reports its usage | `local_session_id`, `model`, `input_tokens`, `output_tokens`, `cache_read`, `cache_write`, `cost_usd`, `occurred_at`, and `routing_decision_id` when Fleet routed the turn |
| `status_change` | A session changes state | `local_session_id`, `status` (`running`, `idle`, `error` or `stopped`), `occurred_at` |
| `activity` | An agent finishes a tool call | `local_session_id`, `activity_kind`, `occurred_at` |
| `device_heartbeat` | Every 60 seconds | `occurred_at`, `app_version`, `platform`, `catalog_commit`, `catalog_tag`, `catalog_bucket`, `open_sessions` |

Each event also carries its `kind`, and goes out as
`{ "v": 1, "type": "event", "id": "<random UUID>", "payload": { … } }`.

What the fields hold:

- **`session_title`**: the session's title when it is created, at most
  200 characters: the project folder's name, a name you typed (such as a
  routine's name), or a fixed label such as "Staff Agent" for the Fleet
  hub's own session. A session from a terminal or from Claude's
  background is sent with its folder's name, not the title Fleetify shows
  for it, which comes from the conversation. Renaming a session later, by
  hand or automatically, sends nothing. For a session in your home folder,
  a title equal to that folder's name is sent as `~`.
- **`project_path`**: the folder name only, such as `fleetify` for
  `/home/you/code/fleetify`, never the full path. Your home folder itself
  is sent as `~` (also when you reach it through a symlink), so the Fleet
  hub's own session, which runs there, does not send your OS user name.
  For a session that runs on a server, it is left out.
- **`activity_kind`**: one of `file_edit`, `file_read`, `command`,
  `web_fetch`, `plan`, `todo`, `tool` or `error`. Activity summaries (the
  command, file path, URL, search query, prompt or to-do text behind an
  action) are never sent.
- **`tool`** and **`model`**: the agent or provider (`claude-code`,
  `openai`, …) and the model id.
- **`open_sessions`**: the sessions open in Fleetify right now (not
  archived), up to 500, most recently used first, each as its
  `local_session_id` and `status` and nothing else. The dashboard keeps
  this device's session list to exactly these, so an archived session
  leaves it within a minute. A session a crash cut off stays on it, with
  the status Fleetify sets at its next start (`idle`). Terminal sessions
  you haven't brought into Fleetify are left out, as they are from every
  other event.
- **Token and cost fields**: the counts the provider reported, and the
  cost in US dollars as a string with six decimals.
- **`local_session_id`**, **`routing_decision_id`**: random ids Fleetify
  generates, so the dashboard can group events.
- **`catalog_commit`**, **`catalog_tag`**, **`catalog_bucket`**: the
  version of the model catalog this install runs, and its rollout slice
  (0–99, derived from the device id).
- **`app_version`**, **`platform`**: the version of Fleetify you run and
  your operating system (`darwin` for macOS, `win32` or `linux`), shown in
  the device list on your dashboard. Never your computer's name.

### Usage statistics on fleetify.dev

From 5 December 2026, `fleetify.dev` counts how many people use
Fleetify, as totals that identify no one: accounts, accounts active in a
day, a week or a month, and similar. It counts from what it already keeps
for your account and for dashboard sync. Per country, the first time in a
month that you sign in, or that dashboard sync connects, it adds one to
that month's total for the country Cloudflare works out from your IP
address; it keeps the per-country totals and the month your account was
last counted, never your country or your address. Fleetify may share these
totals with investors and partners, never anything that identifies you.
The [Privacy Policy](https://fleetify.dev/legal/privacy#usage-statistics)
has the details.

### Never sent

- Code and file contents
- Shell commands that agents run, or their output
- Full paths
- Prompts or replies beyond the session title
- API keys (they stay in your OS keychain)

### Turning sync off

Switching **Dashboard sync** off closes the connection to `fleetify.dev`
at once and deletes everything still queued in
`~/.fleetify/telemetry-outbox.sqlite`, so nothing recorded earlier goes
out later. While sync is off, nothing is queued and no connection is
opened. Turning it off does not delete what was already sent.

If your choice can't be saved, the switch says so under the row; the
change still applies until Fleetify restarts.

---

## Product analytics (PostHog)

### What PostHog receives

Fleetify doesn't load posthog-js, the PostHog library in the renderer,
until you opt in. While product analytics is off, the renderer sends
PostHog nothing at all. At each launch while it is off, the renderer
also deletes `ph_<project key>_posthog`, the local-storage entry where
older versions kept posthog-js's state, including the name and email
they identified you with. posthog-js's consent flag,
`__ph_opt_in_out_<project key>`, stays: it records only whether you
opted in or out. Once product analytics is on, posthog-js never fetches
remote config or feature flags from PostHog and loads no scripts from
it. Turning it off again stops every further request, including events
posthog-js had queued or was retrying.

Every event carries a stable per-machine `distinct_id`: the same UUID
v4 persisted in `~/.fleetify/device.json`. When you sign in, and at each
launch while you're signed in, Fleetify calls `posthog.identify(user_id)`
with the id only, so PostHog links this device's events, earlier ones
included, to your Fleetify account (via `$anon_distinct_id`). While
product analytics is off that sends nothing; if you turn it on later, it
happens then. From then on the app's own events use your `user_id` as
their `distinct_id`; backend events keep the device id, which PostHog
has linked to you. Product analytics is linked to your account, not
anonymous.

When you sign out, Fleetify makes posthog-js forget your account: the
app's events carry a new random `distinct_id` until you sign in again or
Fleetify restarts. That random id is then the previous anonymous id: if
you sign in again before a restart, to this account or another, PostHog
links it, and the events sent with it, to the account that signed in.
Backend events still carry the device id, and so do the app's events
after a restart until you sign in; PostHog may keep that id linked to an
account that signed in on this device before.

The product analytics and dashboard sync choices and the device id belong
to your OS user profile, not to your Fleetify account: every account that
signs in to Fleetify as the same OS user shares them.

On its own, posthog-js would also attach person properties to some
events: `$set_once` with the first address and referrer it saw, such as
`$initial_current_url` and `$initial_referrer`. Fleetify removes `$set`
and `$set_once` from every event before posthog-js queues it, so the app
sends no name, email or other person property.

### Backend events (Rust)

These flow from `crates/fleetify-backend/src/services/telemetry/emitters/`
through the `enqueue_payload` fan-out, get translated by
`posthog/mapper.rs` and queued in `~/.fleetify/posthog-outbox.sqlite`.
The worker sends each event as soon as it is queued: it wakes and POSTs
what is queued to PostHog's `/batch/` endpoint, oldest first, up to 100
events at a time. Events whose send fails stay queued and go again
later. When PostHog answers with a server error (5xx) or rate limiting
(429), the batch goes again the next time the worker wakes (when another
event is queued, or when its 10-second timer fires), and an event is
dropped after 10 such tries. When PostHog can't be reached at all
(offline, DNS, a timeout), nothing is counted against the events: the
worker waits 10 seconds, doubling each time up to 10 minutes, before it
tries again. A batch that PostHog refuses with any other client error
(4xx) is dropped at once.

| Event | Trigger | Properties (kept) | What is **dropped** |
|---|---|---|---|
| `session_started` | New chat session created, or Fleetify sends its first message to a session from a terminal or from Claude's background | `provider` (tool id), `model`, `status`, `project_id_hash` (SHA-256, 16 chars), `session_id_hash` | `session_title`, raw `project_path` |
| `session_ended` | Session closed | `provider`, `status`, `session_id_hash` | — |
| `tokens_used` | Cost event from a bridge | `model`, `input_tokens`, `output_tokens`, `cache_read`, `cache_write`, `cost_usd`, `session_id_hash` | `routing_decision_id` (internal) |
| `session_status_changed` | Bridge status transition | `status`, `session_id_hash` | — |
| `agent_activity` | Tool call observed | `activity_kind`, `session_id_hash` | `activity_summary` (may carry user content) |
| `provider_connected` | API key saved in Settings | `provider` | — |
| `provider_disconnected` | Provider tile "Disconnect" clicked | `provider` | — |
| `provider_tested` | "Test Connection" button result | `provider`, `ok`, `code`, `latency_ms` | — |
| `agent_detected` | `/api/agents/scan` observation | `agent`, `installed`, `authenticated` | — |
| `app_started` | Backend boot | `version`, `platform` (darwin/win32/linux) | — |
| `fleet_task_dispatched` | Fleet, a session or an agent gives an agent a task | `mission_id` (random, one per request), `origin` (`fleet`, `session`, `hub_batch` or `agent`: where the request came from), `task_number` (1, 2, … within the request), `provider`, `model` (of the agent that gets it) | the request, the task |
| `fleet_task_finished` | A dispatched task ends | `mission_id`, `origin`, `success`, `duration_ms`, `provider`, `model` | the result card, the report |
| `fleet_reports_returned` | A request's reports go back to its caller as a turn of its own | `mission_id`, `origin`, `reports`, `succeeded` (how many tasks succeeded), `round` (1–4) | the reports |
| `fleet_mission_stopped` | The user stops the turn that gave the tasks out, or a request hits its limit of report rounds | `mission_id`, `origin`, `reason` (`interrupted` or `round_limit`), `running_tasks` | — |

The four `fleet_*` events go to PostHog only, never to dashboard sync.

Backend events never carry:
- Prompt content
- Assistant replies
- API keys (live in OS keychain, never read by telemetry code)
- Raw file paths or file contents
- Session titles
- Activity summaries
- WebSocket frame bodies

`device_heartbeat` (60 s cadence) is **explicitly dropped** by the PostHog
mapper — dashboard sync sends it (when it is on); PostHog does not (would
chew through the free-tier quota for no analytical gain).

### Frontend events (TypeScript)

These fire from `ui/src/lib/posthog.ts` callers in the renderer.

| Event | Trigger | Properties |
|---|---|---|
| `$pageview` | Screen transition (splash → welcome → setup → onboarding-chat → main), and in the main screen each move to another place | `$current_url` (`/<screen>`, or in the main screen `/main/fleet`, `/main/session`, `/main/new-session`, `/main/workflows`, `/main/marketplace` or `/main/studio`), `title` (the screen or place) |
| `onboarding_started` | OnboardingChat first mount | — |
| `onboarding_completed` | Onboarding's last question answered | `telemetry_opt_in` |
| `message_sent` | A prompt you write and send, in a session or to Fleet in any Fleet mode (a goal Fleet plans included). Not a prompt Fleet sends on its own (its follow-up turns, a session's auto-continue), a routine's run (on schedule or "Run now"), nor the resend after a sign-in | `session_id_short` (first 8 chars), `text_length`, `has_attachments`, `attachment_count`, `surface` (`fleet`, `session` or `composer`), `provider`, `model`, `fleet_mode` (the Fleet co-pilot mode: `manual`, `refine-only`, `copilot` or `auto`), and for a broadcast from Fleet `broadcast_to` (how many agents it reached) |
| `session_opened` | A session is opened (sidebar, Fleet card, command palette, split pane) | `surface`, `provider`, `model`, `origin` (`fleetify`, or the CLI run the session mirrors, such as `claude-bg`), `open_elsewhere` (`terminal`, `background` or none) |
| `model_selected` | A model, or Auto, picked in the composer's model menu | `surface`, `provider`, `model`, `previous_provider`, `previous_model`, `changed_provider` |
| `turn_stopped` | The stop button | `surface`, `provider`, `model` |
| `permission_answered` | An approval card is answered, in the chat, the queue or a Fleet card | `surface`, `provider`, `tool` (a built-in tool's name from a fixed list, such as `Bash` or `Edit`; `mcp` for any MCP tool; `other` for any other name), `decision` (`allow`, `allow_always` or `deny`), `wait_ms` (how long the agent waited for the answer). Never the command or path it asked about |
| `fleet_mode_changed` | The Fleet co-pilot mode chip | `mode`, `previous_mode`, `scope` (`fleet` or `session`) |
| `fleet_agent_mode_changed` | Fleet's "Agents Fleet starts" pick | `mode` (`ask` or `full`), `previous_mode` |
| `message_error` | Send failed (network / auth) | `session_id_short`, `error_type` (the error's class, never its message) |
| `session_default_set` | Settings → Providers → Sessions Default picker | `provider_id` |
| `frontend_error` | `window.onerror`, `unhandledrejection`, or a render error that brings up the recovery screen | `source` (`uncaught`, `unhandled-rejection` or `render`), `error_type` (the error's class, such as `TypeError`, or its JS type; never its message or stack) |
| `$identify` | At sign-in, at each launch while signed in, or at opt-in | `distinct_id` = your `user_id`, `$anon_distinct_id` = the previous anonymous id: the device id, or after a sign-out in the same session, the random id the sign-out gave the app's events |

A session shown read-only from another session backend sends none of the
session events above: no `$pageview` or `session_opened` when you open it,
and no `message_sent`, `message_error`, `model_selected`,
`permission_answered` or `turn_stopped`. Opened from another place, such as
Workflows, the move to the Fleet screen still sends its `$pageview`
(`/main/fleet`). A `frontend_error` raised while one is shown is still sent,
with only its `source` and `error_type`.

posthog-js adds its standard properties to every event, such as `$os`,
`$os_version`, `$browser`, `$browser_version`, `$device_type`,
`$raw_user_agent` (the WebView's user agent), `$screen_height`,
`$screen_width`, `$viewport_height`, `$viewport_width`, `$timezone`,
`$timezone_offset`, `$browser_language`, `$current_url`, `$host` and
`$pathname` (the app window's local address, such as
`http://127.0.0.1:8765/`; `$pageview` sets its own `$current_url`),
`$referrer` and `$referring_domain` (`$direct` in the app), the same
address for the session's first screen (`$session_entry_url`,
`$session_entry_host`, …), `$device_id` (the device id above),
`$user_id` once you're identified, `$session_id`, `$window_id`, `$lib`
and `$lib_version` (posthog-js and its version), `$insert_id`, `$time`
and `token` (the project key). Fleetify adds `platform` (`win32`,
`darwin` or `linux`). PostHog's servers may copy some of these, such as
`$browser`, `$os` and `$current_url`, onto your person profile.

**Autocapture is off.** The renderer sends only the events in the table
above: no clicks, element text or attributes, no exception or dead-click
capture, and no Session Replay (no keystroke / DOM recording).

### Hashed vs raw IDs

Backend events hash `session_id` and `project_path` with SHA-256,
truncated to 16 hex chars, before they leave the machine. The renderer's
`message_sent` and `message_error` events send `session_id_short`, the
first 8 characters of the raw session id (a random UUID).

---

## How to opt out of product analytics

- **At onboarding:** the product analytics question, the last one before
  "Enter Fleet", is opt-IN. Clicking "Not now" keeps it off, and nothing
  is sent to PostHog.
- **Later:** **Settings → General → Privacy → Product analytics**.
  Flipping it off:
  1. Opts posthog-js out in the renderer and drops every request it
     would still make, including events it had queued or was retrying.
  2. Invokes the `telemetry_set_posthog_enabled(false)` Tauri command,
     which (a) persists the flag in `fleet.config.json`, and (b) closes
     the backend's runtime gate so no new `session_started` /
     `tokens_used` / etc. events get queued. If the flag can't be saved,
     the switch shows why, and the change lasts until Fleetify restarts.
- **The project key:** CI release builds, the ones Fleetify publishes,
  carry its PostHog project key, a public, write-only `phc_` key
  compiled in when they are built; product analytics still stays off
  until you turn it on. A build you compile yourself has a key only if
  you set one while building. Without one, the entire backend module is
  a no-op unless `POSTHOG_API_KEY` is set in its environment, and the
  frontend wrapper stubs out when the build had no `VITE_POSTHOG_KEY`.

Once disabled, queued events in `~/.fleetify/posthog-outbox.sqlite` stop
draining (the worker re-checks the gate each tick). You can also wipe
the file directly — the next launch will recreate an empty one.

---

## How to verify product analytics (for ops + curious users)

While the app is running with the gate open:

```bash
# Backend queue depth:
sqlite3 ~/.fleetify/posthog-outbox.sqlite \
  'SELECT count(*), MAX(attempt_count) FROM posthog_events'

# What the worker last sent (filter the renderer logs):
grep -F fleetify.posthog ~/.local/state/fleetify/logs/fleetify.log.*
```

PostHog Cloud's **Live events** tab is the simplest end-to-end check —
events show up there within ~5 seconds of leaving the machine.

---

## Update checks

Separately from both channels, a release build of Fleetify asks whether
there is a newer version: about 10 seconds after it starts and then every
6 hours, while **Settings → General → Updates → Automatic updates** is
on, and whenever you click **Check now** there. Debug builds, such as
`npm run dev:tauri`, never ask.

Each check is one request to `fleetify.dev`, whose address carries:

- the operating system (`linux`, `darwin` for macOS, or `windows`);
- the processor architecture (`x86_64` or `aarch64`);
- the version of Fleetify you run;
- the package type (`appimage`, `deb`, `rpm`, `app` for macOS, or `nsis`
  for the Windows installer).

If `fleetify.dev` can't be reached or returns an error, the check asks
GitHub instead, for the update file of the newest Fleetify release; that
request carries none of the above. Neither request is signed in or
carries your device id, and like any connection, each shows the server
your IP address.

A newer version downloads in the background, from the address in the
answer, and installs only when you choose **Restart to update**.

To stop the checks, turn **Automatic updates** off. Fleetify then checks
only when you click **Check now**.

## Devices and sign-ins

Separately from both channels, a signed-in app tells your account it is
signed in, so that you can see it in **Settings → Account → Devices and
sign-ins** (and on the Devices page of your dashboard) and sign it out
from another device. It does this whether or not dashboard sync is on:
it is part of keeping the account secure, not telemetry. The app sends it
right after you sign in, when it starts, after each token refresh and
every 15 minutes. The shell code is in
`crates/fleetify-desktop/src/account_devices.rs`.

Each report is one request to `fleetify.dev`, made with your sign-in, and
carries:

- the random device id the app keeps in `device.json`;
- the operating system (`darwin` for macOS, `win32` or `linux`);
- the version of Fleetify you run;
- the SHA-256 of the app's refresh token, the value the sign-in server
  already stores for it (not the token), so it can tell which sign-in to
  end when you sign this device out;
- whether the report follows a sign-in you just made.

It never sends your hostname. From the request's IP address, the cloud
works out an approximate city, region and country and keeps only the
latest one for the device, not the address. When a new device or
browser signs in, the account's owner gets an email about it.

When you sign a device out from elsewhere, the cloud ends that device's
sign-in. The device notices through its next report, its next token
refresh or, while dashboard sync is on, at once through the sync
connection, and goes to the sign-in screen.

Under each of your other signed-in desktops, that card and the
sidebar's **On other devices** section list the sessions open there, with
each one's title (or project folder), agent and status. They come from
dashboard sync, so a device with sync off lists none, and they are
read-only: a session runs on the machine that started it, and you open it
there to continue. Its prompts and replies stay on that machine.
