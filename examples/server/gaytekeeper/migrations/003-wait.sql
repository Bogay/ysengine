-- What an approved pull request waits for before its turn: a release ('0.8.0')
-- or another pull request ('#12'), NULL for nothing or once it is there. `done`
-- keeps it for `retry`.
ALTER TABLE queue ADD COLUMN wait_for TEXT;
ALTER TABLE done ADD COLUMN wait_for TEXT;
