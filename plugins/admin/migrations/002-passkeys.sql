-- The operator's passkeys. A passkey is for one host name, and works on no other.
CREATE TABLE admin_passkeys (
  id TEXT PRIMARY KEY,
  key TEXT NOT NULL,
  host TEXT NOT NULL,
  name TEXT NOT NULL,
  can_sync INTEGER NOT NULL,
  synced INTEGER NOT NULL,
  made_at INTEGER NOT NULL,
  used_at INTEGER
);

-- Sessions from before `at` are over (one row: "sign out everywhere").
CREATE TABLE admin_since (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  at INTEGER NOT NULL
);

-- How the operator who did it had signed in.
ALTER TABLE admin_log ADD COLUMN who TEXT NOT NULL DEFAULT '';
