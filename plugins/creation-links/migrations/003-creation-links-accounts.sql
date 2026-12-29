-- The account that a work belongs to, in an app with accounts (the auth plugin's
-- ids; no foreign key, as this plugin works without auth). Then its delete
-- key alone no longer deletes it.
ALTER TABLE creation_links ADD COLUMN account INTEGER;
CREATE INDEX creation_links_account ON creation_links (account);
CREATE INDEX creation_links_key ON creation_links (key_hash);
