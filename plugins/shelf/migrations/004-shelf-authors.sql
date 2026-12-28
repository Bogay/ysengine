-- The accounts that may upload where the shelf's option 'authors' is on.
-- `stopped` is when the operator stopped one; its games stay.
CREATE TABLE shelf_authors (
  account INTEGER PRIMARY KEY REFERENCES accounts (id) ON DELETE CASCADE,
  created INTEGER NOT NULL,
  stopped INTEGER
);
