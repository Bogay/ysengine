-- The pull requests to test. kind 'merge' waits its turn to be merged, 'try'
-- is only tested; a pull request may have one of each. `head` is the commit that
-- was approved: any other is never merged.
--
-- state: 'waiting', then 'testing', then 'merging' while GitHub is asked to
-- merge it; 'left' when it was taken back and a run has its branch to delete.
-- While it is tested, `base` is the commit of the base branch it is tested on
-- and `test_sha` the commit CI runs on.
CREATE TABLE queue (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pr INTEGER NOT NULL,
  kind TEXT NOT NULL,
  head TEXT NOT NULL,
  who TEXT NOT NULL,
  priority INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'waiting',
  base TEXT,
  test_sha TEXT,
  started INTEGER,
  looked INTEGER NOT NULL DEFAULT 0,
  tries INTEGER NOT NULL DEFAULT 0,
  note TEXT,
  added INTEGER NOT NULL,
  UNIQUE (pr, kind)
);

-- What became of the ones that left it. `retry` reads its last row.
CREATE TABLE done (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pr INTEGER NOT NULL,
  kind TEXT NOT NULL,
  head TEXT NOT NULL,
  who TEXT NOT NULL,
  priority INTEGER NOT NULL,
  result TEXT NOT NULL,
  reason TEXT,
  at INTEGER NOT NULL
);
CREATE INDEX done_pr ON done (pr, id);

-- One run of the queue at a time: whoever moves `until` past now has it.
CREATE TABLE lock (id INTEGER PRIMARY KEY CHECK (id = 1), until INTEGER NOT NULL);
INSERT INTO lock (id, until) VALUES (1, 0);
