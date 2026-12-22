-- Release statements (gay-release/1, docs/release-statements.md) the shelf
-- passes on: the newest one per game id, as its owner signed it. `seq` is
-- the statement's own, so an older one never replaces a newer one.
CREATE TABLE shelf_releases (
  game_id TEXT PRIMARY KEY,
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  doc TEXT NOT NULL,
  seq INTEGER NOT NULL,
  created INTEGER NOT NULL
);
