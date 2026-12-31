-- Several repositories, each with a queue of its own. `repo` is 'owner/name' as
-- GITHUB_REPO spells it; '' is a row from before, which the next run gives to the first
-- repository of that setting. SQLite can't change a UNIQUE, so the queue is a new table.
CREATE TABLE queue_of_repos (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  repo TEXT NOT NULL,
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
  title TEXT,
  ci TEXT,
  wait_for TEXT,
  UNIQUE (repo, pr, kind)
);
INSERT INTO queue_of_repos (id, repo, pr, kind, head, who, priority, state, base, test_sha, started, looked, tries, note, added, title, ci, wait_for)
  SELECT id, '', pr, kind, head, who, priority, state, base, test_sha, started, looked, tries, note, added, title, ci, wait_for FROM queue;
DROP TABLE queue;
ALTER TABLE queue_of_repos RENAME TO queue;

ALTER TABLE done ADD COLUMN repo TEXT NOT NULL DEFAULT '';
DROP INDEX done_pr;
CREATE INDEX done_repo_pr ON done (repo, pr, id);
