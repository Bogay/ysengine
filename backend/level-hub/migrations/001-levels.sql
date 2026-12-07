-- Levels, each owned by an account (the auth package's accounts table).
CREATE TABLE levels (
  id INTEGER PRIMARY KEY,
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  width INTEGER NOT NULL,
  height INTEGER NOT NULL,
  body TEXT NOT NULL,
  created INTEGER NOT NULL
);
CREATE INDEX levels_account ON levels (account);
CREATE INDEX levels_created ON levels (created);
