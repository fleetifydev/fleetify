-- Performance metrics (services/metrics): one row per agent turn, a turn being one prompt and
-- everything the agent did for it. Every metric is computed from these rows when it is asked for.
--
-- `live` rows are measured while the turn runs in Fleetify; `derived` rows are rebuilt from a
-- session's messages, for turns Fleetify did not run itself (a session in a terminal, turns from
-- before this table), and hold only what the messages do: the rest is NULL, not guessed.
-- Times are milliseconds and RFC 3339 UTC with milliseconds; `input_tokens` is input not read from
-- the cache, whatever convention the agent reports in.
CREATE TABLE IF NOT EXISTS session_turns (
  id TEXT PRIMARY KEY NOT NULL,          -- the assistant message the turn wrote
  session_id TEXT NOT NULL,
  source TEXT NOT NULL,                  -- 'live' | 'derived'
  agent TEXT NOT NULL,                   -- sessions.tool
  model TEXT,
  started_at TEXT NOT NULL,
  ended_at TEXT NOT NULL,
  duration_ms INTEGER,                   -- wall time, from the request to the agent to its end
  wait_ms INTEGER,                       -- of it, waiting on the user: permission prompts, questions
  ttft_ms INTEGER,                       -- to the first text, thinking or tool call
  api_ms INTEGER,                        -- in model requests, as the agent reports it
  tool_ms INTEGER,                       -- with at least one tool call running
  model_calls INTEGER,
  tool_calls INTEGER NOT NULL DEFAULT 0,
  tool_errors INTEGER NOT NULL DEFAULT 0,
  denied INTEGER NOT NULL DEFAULT 0,     -- tool calls the permission mode refused
  retries INTEGER NOT NULL DEFAULT 0,    -- API requests the agent had to retry
  input_tokens INTEGER,
  output_tokens INTEGER,
  cache_read INTEGER,
  cache_write INTEGER,
  cost_usd REAL,
  context_used INTEGER,                  -- how full the context window was at the end
  context_window INTEGER,
  outcome TEXT,                          -- 'ok' | 'error' | 'stopped' | 'timeout'; NULL: not known
  stop_reason TEXT,
  error TEXT
);
CREATE INDEX IF NOT EXISTS ix_session_turns_session ON session_turns(session_id, started_at);
CREATE INDEX IF NOT EXISTS ix_session_turns_started ON session_turns(started_at);

-- What a session's derived rows were last rebuilt from, so a session whose messages have not
-- changed is not read again.
CREATE TABLE IF NOT EXISTS session_turns_sync (
  session_id TEXT PRIMARY KEY NOT NULL,
  fingerprint TEXT NOT NULL,
  synced_at TEXT NOT NULL
);
