-- The pull requests in the queue, in order of id. `head` is the commit that was
-- labelled: any other is never merged. While its state is 'testing', `base` is
-- the commit of the base branch it is tested on and `test_sha` the commit CI runs on.
CREATE TABLE queue (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pr INTEGER NOT NULL UNIQUE,
  head TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'waiting',
  base TEXT,
  test_sha TEXT,
  started INTEGER,
  tries INTEGER NOT NULL DEFAULT 0,
  note TEXT,
  added INTEGER NOT NULL
);

-- What became of the ones that left it.
CREATE TABLE done (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  pr INTEGER NOT NULL,
  head TEXT NOT NULL,
  result TEXT NOT NULL,
  reason TEXT,
  at INTEGER NOT NULL
);

-- One run of the queue at a time: whoever moves `until` past now has it.
CREATE TABLE lock (id INTEGER PRIMARY KEY CHECK (id = 1), until INTEGER NOT NULL);
INSERT INTO lock (id, until) VALUES (1, 0);
