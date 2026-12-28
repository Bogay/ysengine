-- The accounts that may upload where the shelf's option 'authors' is on.
-- `stopped` is when the operator stopped one; its games stay.
CREATE TABLE shelf_authors (
  account INTEGER PRIMARY KEY REFERENCES accounts (id) ON DELETE CASCADE,
  created INTEGER NOT NULL,
  stopped INTEGER
);

-- The uploads again with AUTOINCREMENT, so a number is never given twice: the
-- file under a number is cached for good, also after the upload was deleted.
CREATE TABLE shelf_carts_numbered (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  account INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  title TEXT NOT NULL,
  author TEXT,
  description TEXT,
  scene TEXT NOT NULL,
  size INTEGER NOT NULL,
  hash TEXT NOT NULL,
  blob TEXT NOT NULL,
  code TEXT,
  created INTEGER NOT NULL,
  kind TEXT NOT NULL DEFAULT 'assets',
  category TEXT,
  game_id TEXT,
  version TEXT,
  engine TEXT,
  requires TEXT,
  signer TEXT
);
INSERT INTO shelf_carts_numbered (id, account, name, title, author, description, scene, size, hash, blob, code, created, kind, category, game_id, version, engine, requires, signer)
  SELECT id, account, name, title, author, description, scene, size, hash, blob, code, created, kind, category, game_id, version, engine, requires, signer FROM shelf_carts ORDER BY id;
DROP TABLE shelf_carts;
ALTER TABLE shelf_carts_numbered RENAME TO shelf_carts;
CREATE INDEX shelf_carts_code ON shelf_carts (code);
CREATE INDEX shelf_carts_account ON shelf_carts (account);
CREATE INDEX shelf_carts_blob ON shelf_carts (blob);
