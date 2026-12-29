-- What the page shows, kept by the runs so that a visit asks GitHub nothing:
-- the pull request's title, the address of its CI run (of the failed check
-- once one failed) and when its test began.
ALTER TABLE queue ADD COLUMN title TEXT;
ALTER TABLE queue ADD COLUMN ci TEXT;
ALTER TABLE done ADD COLUMN title TEXT;
ALTER TABLE done ADD COLUMN ci TEXT;
ALTER TABLE done ADD COLUMN started INTEGER;
