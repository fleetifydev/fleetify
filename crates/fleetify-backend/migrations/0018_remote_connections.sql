-- Saved remote connections (servers). See docs: remote connections design §6.
CREATE TABLE remote_connections (
  id               TEXT PRIMARY KEY,
  user_id          TEXT,
  name             TEXT NOT NULL,
  kind             TEXT NOT NULL DEFAULT 'ssh',
  ssh_alias        TEXT,
  host             TEXT,
  user             TEXT,
  port             INTEGER,
  identity_file    TEXT,
  default_path     TEXT,
  default_mode     TEXT NOT NULL DEFAULT 'run',
  policy           TEXT NOT NULL DEFAULT 'ask',
  forward_api_keys INTEGER NOT NULL DEFAULT 0,
  created_at       TEXT NOT NULL,
  updated_at       TEXT NOT NULL
);
CREATE UNIQUE INDEX ux_remote_connections_user_name
  ON remote_connections (COALESCE(user_id, ''), name COLLATE NOCASE);

-- "Run on server" sessions (phase 3 reads these).
ALTER TABLE sessions ADD COLUMN remote_connection_id TEXT;
ALTER TABLE sessions ADD COLUMN remote_workdir TEXT;

-- "Attach" sessions (phase 2 reads this).
CREATE TABLE session_remote_attachments (
  session_id    TEXT NOT NULL,
  connection_id TEXT NOT NULL,
  workdir       TEXT,
  PRIMARY KEY (session_id, connection_id)
);
CREATE INDEX ix_session_remote_attachments_conn ON session_remote_attachments (connection_id);
