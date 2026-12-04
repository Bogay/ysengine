-- Accounts are their tokens: an account exists while it has one. Tokens and
-- link codes are kept as their SHA-256.
CREATE TABLE tokens (
  hash TEXT PRIMARY KEY,
  account TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX tokens_account ON tokens (account);

-- One row per slot. data is the slot as JSON, NULL once deleted (the row and
-- its version stay, so other devices see the delete).
CREATE TABLE saves (
  account TEXT NOT NULL,
  game TEXT NOT NULL,
  slot TEXT NOT NULL,
  version INTEGER NOT NULL,
  at INTEGER NOT NULL,
  data TEXT,
  PRIMARY KEY (account, game, slot)
);

-- Codes that link another device, for ten minutes, once.
CREATE TABLE codes (
  hash TEXT PRIMARY KEY,
  account TEXT NOT NULL,
  expires INTEGER NOT NULL
);

-- New accounts and code tries per address this minute.
CREATE TABLE tries (
  ip TEXT PRIMARY KEY,
  start INTEGER NOT NULL,
  n INTEGER NOT NULL
);
