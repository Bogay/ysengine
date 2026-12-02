-- Every board's scores, and how many scores each address sent this minute.
-- AUTOINCREMENT: an id is never reused, so "the earlier score" stays true
-- after the worst rows are trimmed.
CREATE TABLE scores (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  board TEXT NOT NULL,
  player TEXT NOT NULL,
  name TEXT NOT NULL,
  score INTEGER NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX scores_rank ON scores (board, score, id);
CREATE INDEX scores_player ON scores (board, player, id);

CREATE TABLE sent (
  board TEXT NOT NULL,
  ip TEXT NOT NULL,
  start INTEGER NOT NULL,
  n INTEGER NOT NULL,
  PRIMARY KEY (board, ip)
);
