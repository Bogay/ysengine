-- Players of games as accounts (docs/plugins/auth.md, "Players of a game"):
-- such an account has no password; its devices are rows of api_tokens, each the
-- sha256 of the key that a game made there. `disabled` is when the operator
-- stopped it.
ALTER TABLE accounts ADD COLUMN player INTEGER NOT NULL DEFAULT 0;
ALTER TABLE accounts ADD COLUMN disabled INTEGER;
