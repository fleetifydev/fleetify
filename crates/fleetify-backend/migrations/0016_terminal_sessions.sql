-- Terminal sessions: docs/superpowers/specs/2026-11-27-terminal-sessions-design.md
ALTER TABLE sessions ADD COLUMN external_where TEXT;       -- 'terminal' | 'background' | NULL
ALTER TABLE sessions ADD COLUMN external_state TEXT;       -- 'working' | 'idle' | 'needs_you' | NULL
ALTER TABLE sessions ADD COLUMN external_pid INTEGER;
ALTER TABLE sessions ADD COLUMN external_short_id TEXT;
ALTER TABLE sessions ADD COLUMN external_seen_at TEXT;     -- last tick seen open elsewhere; never cleared
ALTER TABLE sessions ADD COLUMN external_closed_at TEXT;
ALTER TABLE sessions ADD COLUMN adopted_at TEXT;
ALTER TABLE sessions ADD COLUMN viewed_at TEXT;
ALTER TABLE sessions ADD COLUMN archived_by TEXT;          -- 'auto' | 'user' | NULL (legacy)
ALTER TABLE sessions ADD COLUMN transcript_path TEXT;
ALTER TABLE sessions ADD COLUMN transcript_offset INTEGER;
ALTER TABLE sessions ADD COLUMN transcript_leaf TEXT;
ALTER TABLE messages ADD COLUMN upstream_uuid TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS ux_messages_session_upstream
  ON messages(session_id, upstream_uuid) WHERE upstream_uuid IS NOT NULL;
CREATE TABLE IF NOT EXISTS app_flags (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
