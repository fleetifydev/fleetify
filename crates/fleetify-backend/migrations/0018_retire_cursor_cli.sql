-- Retire the Cursor CLI agent (`cursor-cli`). On 2026-11-30 Cursor's CLI was
-- folded into xAI's Grok Build (the `grok` command), and Fleetify dropped its
-- Cursor bridge for the existing `grok-build` agent. Like the provider-id
-- renames before it (0007, 0009, 0012), this is the single mechanism that
-- moves persisted rows forward: no code path runs `cursor-cli` any more.
--
-- Unlike those renames, this one changes the agent, not just its id, so what
-- only Cursor understood is cleared rather than carried over:
--   * the model (Cursor's `name[k=v]` ids mean nothing to Grok): NULL is
--     "no model chosen", so Grok's default applies on the next turn;
--   * the agent's own resume id (`claude_session_id` holds the Cursor ACP
--     session id, which `grok` can't `session/load`) and the effort;
--   * the account: a Cursor login isn't an xAI key, so the session falls
--     back to the System account, and Cursor's account rows go;
--   * the consent to copy the agent's sign-in into a container
--     (`container_mount_credentials`): it was given for Cursor's files, so
--     copying Grok's login needs a new opt-in.
-- The tool overrides stay: both bridges check them the same way, by the
-- request's ACP tool kind and before the mode's own approval, so a tool the
-- user denied on Cursor stays denied on Grok, in `agent` sessions too.
-- Messages, cost events, session_turns and the metrics stay as they are: they
-- record what Cursor did, as they do when a user switches a session's agent.
-- Files Fleetify wrote for Cursor (`~/.cursor/...`, a project's `.cursor/`)
-- stay where they are and nothing new is written there; the app skips records
-- that name `cursor-cli`, except that deleting a Library item still takes the
-- hook entries Fleetify merged out of a `.cursor/hooks.json`.

-- Sessions pinned to Cursor: clear the pin (agent and model) so routing
-- re-resolves. A session without a pin runs on its own tool and model.
UPDATE sessions
   SET pinned_agent = NULL,
       pinned_model = NULL
 WHERE pinned_agent = 'cursor-cli';

-- Cursor sessions stay listed and their next message runs on Grok Build.
-- Cursor's modes map onto Grok's by what they did: `agent` allowed every
-- tool its overrides didn't deny (Grok's `bypassPermissions`), `ask` asked
-- before acting (Grok's `default`), `plan` stays `plan`; the shared ids are
-- kept as they are.
UPDATE sessions
   SET tool              = 'grok-build',
       model_name        = NULL,
       claude_session_id = NULL,
       effort            = NULL,
       account_id        = NULL,
       container_mount_credentials = 0,
       permission_mode   = CASE permission_mode
                             WHEN 'agent' THEN 'bypassPermissions'
                             WHEN 'ask'   THEN 'default'
                             ELSE permission_mode
                           END
 WHERE tool = 'cursor-cli';

-- Accounts: a Cursor login can't sign in Grok Build. Clear what points at
-- one first (sessions.account_id has had no foreign key since 0006, but a
-- dangling id would resolve to nothing), then delete the rows. Their fake
-- HOME folders under the Fleetify home are not touched here.
UPDATE sessions
   SET account_id = NULL
 WHERE account_id IN (SELECT id FROM accounts WHERE provider_id = 'cursor-cli');
DELETE FROM provider_default_account WHERE provider_id = 'cursor-cli';
DELETE FROM accounts                 WHERE provider_id = 'cursor-cli';

-- routing_decisions.agent: Cursor was manual-only and never auto-routed, so
-- this is defensive, as in 0012. The row is an audit log: its model stays.
UPDATE routing_decisions SET agent = 'grok-build' WHERE agent = 'cursor-cli';
