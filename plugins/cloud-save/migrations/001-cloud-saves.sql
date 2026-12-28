-- The save slots of players (docs/plugins/cloud-save.md, "A server for your game").
-- `version` counts the writes; data is the game's JSON (NULL: deleted, the row
-- stays so that other devices hear of it); save_version is what the game says
-- of the data's form; `was` is the size before the last write.
CREATE TABLE cloud_saves (
  id INTEGER PRIMARY KEY,
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  game TEXT NOT NULL,
  slot TEXT NOT NULL,
  version INTEGER NOT NULL,
  save_version INTEGER NOT NULL,
  at INTEGER NOT NULL,
  size INTEGER NOT NULL,
  was INTEGER NOT NULL,
  data TEXT,
  UNIQUE (account, game, slot)
);
CREATE INDEX cloud_saves_at ON cloud_saves (at);

-- How much all saves take, so a write doesn't add them up.
CREATE TABLE cloud_saves_total (bytes INTEGER NOT NULL);
INSERT INTO cloud_saves_total (bytes) VALUES (0);
