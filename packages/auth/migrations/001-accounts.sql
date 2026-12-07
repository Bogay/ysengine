-- The auth package's tables (docs/packages/auth.md). An account has a
-- password, identities at providers, or both.
CREATE TABLE accounts (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  created INTEGER NOT NULL
);

CREATE TABLE passwords (
  account INTEGER PRIMARY KEY REFERENCES accounts (id) ON DELETE CASCADE,
  hash TEXT NOT NULL,
  changed INTEGER NOT NULL
);

-- A provider's user (subject: its numeric id, never the login, which can change hands).
CREATE TABLE identities (
  provider TEXT NOT NULL,
  subject TEXT NOT NULL,
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  login TEXT,
  created INTEGER NOT NULL,
  PRIMARY KEY (provider, subject)
);
CREATE INDEX identities_account ON identities (account);

-- API tokens (games, scripts), kept as their SHA-256.
CREATE TABLE api_tokens (
  hash TEXT PRIMARY KEY,
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  label TEXT NOT NULL,
  created INTEGER NOT NULL,
  used INTEGER
);
CREATE INDEX api_tokens_account ON api_tokens (account);
