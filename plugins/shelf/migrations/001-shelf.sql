-- The shelf package's cartridges (docs/plugins/shelf.md). Each .gay is a
-- blob by its sha256 (`blob`); `code` is the private shelf it is on (NULL:
-- the public one).
CREATE TABLE shelf_carts (
  id INTEGER PRIMARY KEY,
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
  created INTEGER NOT NULL
);
CREATE INDEX shelf_carts_code ON shelf_carts (code);
CREATE INDEX shelf_carts_account ON shelf_carts (account);
