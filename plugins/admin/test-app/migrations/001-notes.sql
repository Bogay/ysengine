CREATE TABLE notes (id INTEGER PRIMARY KEY, words TEXT NOT NULL, at INTEGER NOT NULL);
INSERT INTO notes (id, words, at) VALUES (1, '<b>one</b> 100%', 0), (2, 'two', 86400000);
WITH RECURSIVE n(i) AS (SELECT 3 UNION ALL SELECT i + 1 FROM n WHERE i < 60)
INSERT INTO notes (id, words, at) SELECT i, 'note ' || i, 0 FROM n;
