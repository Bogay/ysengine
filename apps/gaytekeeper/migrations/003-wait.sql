-- The release ('0.8.0') an approved pull request waits for before its turn, NULL
-- for none or once it is out.
ALTER TABLE queue ADD COLUMN wait_for TEXT;
