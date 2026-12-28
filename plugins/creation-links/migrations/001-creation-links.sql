-- A work under each code. key_hash is the sha256 of its uploader's delete key;
-- data is what its page says of it, as JSON; the file is the blob
-- creations/<code>.gay.
CREATE TABLE creation_links (
  code TEXT PRIMARY KEY,
  key_hash TEXT NOT NULL,
  content TEXT NOT NULL,
  game TEXT NOT NULL,
  size INTEGER NOT NULL,
  created INTEGER NOT NULL,
  data TEXT NOT NULL
);

-- Contents the operator hid: no link gives them, and none can be uploaded.
CREATE TABLE creation_links_hidden (
  content TEXT PRIMARY KEY,
  created INTEGER NOT NULL
);

-- What visitors reported, until the operator hides or keeps the work.
CREATE TABLE creation_links_reports (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  code TEXT NOT NULL,
  content TEXT NOT NULL,
  reason TEXT NOT NULL,
  words TEXT NOT NULL,
  created INTEGER NOT NULL
);

-- How much all files take, so an upload doesn't add them up.
CREATE TABLE creation_links_total (bytes INTEGER NOT NULL);
INSERT INTO creation_links_total (bytes) VALUES (0);
