CREATE TABLE session_meta (
  session_id      TEXT PRIMARY KEY NOT NULL,
  epoch           INTEGER NOT NULL,
  next_seq        INTEGER NOT NULL,
  floor_seq       INTEGER NOT NULL,
  floor_hash      TEXT NOT NULL,
  head_hash       TEXT NOT NULL,
  owner_epoch     INTEGER NOT NULL DEFAULT 0,
  state           TEXT NOT NULL,
  turn_start_seq  INTEGER,
  remembered      TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE records (
  session_id TEXT NOT NULL,
  epoch      INTEGER NOT NULL,
  seq        INTEGER NOT NULL,
  kind       TEXT NOT NULL,
  payload    TEXT NOT NULL,
  at_ms      INTEGER NOT NULL,
  hash       TEXT NOT NULL,
  PRIMARY KEY (session_id, epoch, seq)
) WITHOUT ROWID;
CREATE TABLE commands (
  session_id    TEXT NOT NULL,
  command_id    TEXT NOT NULL,
  expires_at_ms INTEGER NOT NULL,
  epoch         INTEGER NOT NULL,
  seq           INTEGER NOT NULL,
  PRIMARY KEY (session_id, command_id)
) WITHOUT ROWID;
