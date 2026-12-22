-- Release statements (gay-release/1, docs/release-statements.md) the shelf
-- passes on: the newest one per account and game id, as it was sent. The
-- shelf checks no signature, so one account's statement never replaces
-- another's. `seq` is the statement's own: an older one never replaces a
-- newer one.
CREATE TABLE shelf_releases (
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  game_id TEXT NOT NULL,
  doc TEXT NOT NULL,
  seq INTEGER NOT NULL,
  created INTEGER NOT NULL,
  PRIMARY KEY (account, game_id)
);
